//! Contrôleur : analyse des sources et tâches en ligne (illustrations, métadonnées).
//! Découpé de `controller.rs` en 2.0.

use crate::controller::{post, Controller, LIBRETRO_PER_RUN, METADATA_PER_RUN, RETRY_SECS, SGDB_PER_RUN, STORE_PER_RUN};
use crate::ctl_news::steam_tag_names;
use crate::AppUi;
use halcyon_core::util;
use halcyon_core::{Game, GameId, GameScanner, GameSource, ScanContext};
use halcyon_integrations::artwork::{url_candidates, Downloader, FetchError};
use halcyon_integrations::{epic, roms, standalone, steam, steam_web};
use halcyon_storage::{now_unix, AppPaths, ArtworkKind, MergeStats};
use slint::{ComponentHandle, Model};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl Controller {
    // ------------------------------------------------------------------ analyse des sources

    /// Détecte (sans analyser) les sources disponibles, pour la page Paramètres.
    pub(crate) fn detect_sources(&self) {
        let s = self.settings.borrow();
        let steam = steam::SteamScanner::new(s.steam_path.clone()).root();
        let epic = epic::EpicScanner::new(s.epic_manifests_path.clone()).location();
        let mut found = self.found.borrow_mut();
        found.insert(GameSource::Steam, (steam.is_some(), steam.map(|p| p.display().to_string()).unwrap_or_default()));
        found.insert(GameSource::Epic, (epic.is_some(), epic.map(|p| p.display().to_string()).unwrap_or_default()));
        let gog = halcyon_integrations::gog::GogScanner::new(s.gog_heroic_path.clone()).location();
        found.insert(GameSource::Gog, (gog.is_some(), gog.map(|p| p.display().to_string()).unwrap_or_default()));
        for l in GameSource::LAUNCHERS {
            let at = halcyon_integrations::launchers::LauncherScanner::location(l);
            found.insert(l, (at.is_some(), at.unwrap_or_default()));
        }
    }

    pub(crate) fn start_scan(&self) {
        if self.scanning.replace(true) {
            return;
        }
        if let Some(app) = self.app() {
            let ui = app.global::<AppUi>();
            ui.set_scanning(true);
            ui.set_scan_status(tr!("Préparation…").into());
        }
        self.task_start("scan", tr!("Analyse des sources"));
        let settings = self.settings.borrow().clone();
        let steam_web = if self.net_allowed() { self.steam_web() } else { None };
        let tags_cache = self.paths.cache_dir.join(format!("steam-tags-{}.json", steam_web::steam_language()));
        let tags_online = self.net_allowed() && settings.online_metadata;
        let rom_folders: Vec<_> = {
            let reg = self.registry.borrow();
            settings
                .rom_folders
                .iter()
                .filter_map(|f| reg.platform(&f.platform).map(|p| (p.clone(), f.path.clone())))
                .collect()
        };
        let db = self.db.clone();
        let mc_layout = self.mc_layout();
        let started = std::time::Instant::now();
        std::thread::Builder::new()
            .name("halcyon-scan".into())
            .spawn(move || {
                let progress: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(|msg: &str| {
                    let msg = msg.to_string();
                    post(move |c| c.set_scan_status(&msg));
                });
                let ctx = ScanContext::new(Arc::new(AtomicBool::new(false)), progress);
                let mut scanners: Vec<Box<dyn GameScanner>> = Vec::new();
                if settings.steam_enabled {
                    let tags = Arc::new(steam_tag_names(&tags_cache, tags_online));
                    scanners.push(Box::new(steam::SteamScanner::new(settings.steam_path.clone()).with_web(steam_web).with_tag_names(tags)));
                }
                if settings.epic_enabled {
                    scanners.push(Box::new(epic::EpicScanner::new(settings.epic_manifests_path.clone())));
                }
                if settings.gog_enabled {
                    scanners.push(Box::new(halcyon_integrations::gog::GogScanner::new(settings.gog_heroic_path.clone())));
                }
                for l in GameSource::LAUNCHERS {
                    use halcyon_integrations::launchers::LauncherScanner;
                    if LauncherScanner::supported(l) && !settings.disabled_launchers.iter().any(|d| d == l.as_str()) {
                        scanners.push(Box::new(LauncherScanner::new(l)));
                    }
                }
                // Toujours exécutés : retirer un dossier rend ses jeux « non installés ».
                scanners.push(Box::new(standalone::StandaloneScanner::new(settings.scan_folders.clone())));
                scanners.push(Box::new(roms::RomScanner::new(rom_folders)));
                scanners.push(Box::new(crate::ctl_minecraft::McScanner { layout: mc_layout }));

                let mut results: Vec<(GameSource, Result<MergeStats, String>)> = Vec::new();
                for scanner in scanners {
                    let source = scanner.source();
                    let outcome = match scanner.scan(&ctx) {
                        Ok(report) => {
                            for w in &report.warnings {
                                log::warn!("{} : {w}", source.label());
                            }
                            db.lock().unwrap_or_else(|e| e.into_inner()).merge_scan(source, &report).map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e.to_string()),
                    };
                    match &outcome {
                        Ok(s) => log::info!("{} : +{} / ~{} / désinstallés {}", source.label(), s.added, s.updated, s.uninstalled),
                        Err(e) => log::info!("{} ignoré : {e}", source.label()),
                    }
                    results.push((source, outcome));
                }
                let games = db.lock().unwrap_or_else(|e| e.into_inner()).load_games();
                let elapsed = started.elapsed();
                post(move |c| c.on_scan_finished(games, results, elapsed));
            })
            .expect("création du thread d'analyse");
    }

    pub(crate) fn set_scan_status(&self, msg: &str) {
        let scan = self.tasks.borrow().find_kind("scan");
        if let Some(id) = scan {
            self.tasks.borrow_mut().update(id, None, Some(msg));
        }
        self.publish_tasks();
        if let Some(app) = self.app() {
            app.global::<AppUi>().set_scan_status(msg.into());
        }
    }

    /// Remplace la bibliothèque en mémoire par celle de la base.
    pub(crate) fn reload_games(&self, games: Vec<Game>) {
        {
            let lib = self.lib.borrow();
            for g in &games {
                if lib.get(g.id).is_some_and(|old| old.artwork != g.artwork) {
                    self.images.invalidate(g.id);
                    self.gl3d_forget(g.id);
                }
            }
        }
        self.lib.borrow_mut().set_games(games);
    }

    pub(crate) fn on_scan_finished(
        self: &Rc<Self>,
        games: halcyon_storage::Result<Vec<Game>>,
        results: Vec<(GameSource, Result<MergeStats, String>)>,
        elapsed: std::time::Duration,
    ) {
        self.scanning.set(false);
        let games = match games {
            Ok(g) => g,
            Err(e) => {
                log::error!("relecture de la bibliothèque impossible : {e}");
                self.task_finish_kind("scan", false, tr!("Erreur de base de données : {e}", e = e));
                self.toast(tr!("Erreur de base de données : {e}", e = e), true);
                if let Some(app) = self.app() {
                    app.global::<AppUi>().set_scanning(false);
                }
                return;
            }
        };
        self.reload_games(games);
        self.detect_sources();
        self.sync_steam_collections();
        self.reload_collections();
        self.refresh_all();
        self.refresh_emulators_ui();
        if self.bp.borrow().active {
            self.rebuild_bp_rows();
        }

        let new_updates: Vec<(GameId, String)> =
            results.iter().filter_map(|(_, r)| r.as_ref().ok()).flat_map(|s| s.new_updates.iter().cloned()).collect();
        self.notify_new_updates(&new_updates);
        self.refresh_updates();
        self.refresh_smart_ui();
        let added: usize = results.iter().filter_map(|(_, r)| r.as_ref().ok()).map(|s| s.added).sum();
        let total = self.lib.borrow().games.iter().filter(|g| !g.hidden).count();
        let status = trn!(total, "Terminée en {secs} s · {n} jeu", "Terminée en {secs} s · {n} jeux", secs = halcyon_i18n::decimal(elapsed.as_secs_f64(), 1));
        // Nouveaux jeux installés (pas au tout premier inventaire).
        if added > 0 && total > added {
            self.sound(halcyon_audio::Cue::Install);
        }
        let scan = self.tasks.borrow().find_kind("scan");
        if let Some(id) = scan {
            let detail = if added > 0 { trn!(added, "{status} · {n} nouveau", "{status} · {n} nouveaux", status = status) } else { status.clone() };
            self.tasks.borrow_mut().finish(id, true, detail, crate::tasks::Action::OpenPage("library"), now_unix());
        }
        self.publish_tasks();
        if let Some(app) = self.app() {
            let ui = app.global::<AppUi>();
            ui.set_scanning(false);
            ui.set_scan_status(status.into());
        }
        let local_errors: Vec<&String> = results
            .iter()
            .filter(|(s, r)| r.is_err() && !matches!(s, GameSource::Steam | GameSource::Epic))
            .filter_map(|(_, r)| r.as_ref().err())
            .collect();
        if let Some(e) = local_errors.first() {
            self.toast(tr!("Analyse incomplète : {e}", e = e), true);
        } else if added > 0 {
            self.toast(trn!(added, "{n} nouveau jeu ajouté", "{n} nouveaux jeux ajoutés"), false);
        }
        self.ensure_update_polling();
        self.start_online_jobs();
        if self.settings.borrow().sync_achievements_on_startup {
            self.start_ach_sync(None, false);
        }
    }

    // ------------------------------------------------------------------ visuels et métadonnées en ligne

    pub(crate) fn start_online_jobs(&self) {
        // Mode Performance : téléchargements reportés à la fin de la partie.
        if !self.net_allowed() || self.performance_active() {
            return;
        }
        // Temps de jeu de Fortnite (statistiques du compte, au plus toutes les 10 min).
        self.fortnite_sync(false);
        let s = self.settings.borrow().clone();
        if !(s.online_artwork || s.online_metadata) || self.downloading.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut failures = load_failures(&self.paths);
        let now = now_unix();
        failures.retain(|_, t| now - *t < RETRY_SECS);
        let mut art_jobs: Vec<(GameId, ArtworkKind, Vec<String>, PathBuf, String)> = Vec::new();
        let mut meta_jobs: Vec<(GameId, u64, String)> = Vec::new();
        // Sans clé : boutique Steam (jeux standalone et ajoutés à la main) et libretro-thumbnails
        // (jeux émulés). SteamGridDB, avec une clé, ne complète que ce qui manque encore.
        #[allow(clippy::type_complexity)]
        let mut store_jobs: Vec<(GameId, String, [bool; 3], PathBuf, String)> = Vec::new();
        #[allow(clippy::type_complexity)]
        let mut libretro_jobs: Vec<(GameId, String, Vec<String>, [bool; 2], PathBuf, String)> = Vec::new();
        // SteamGridDB : jeux standalone et ajoutés à la main sans visuel ni adresse connue.
        let sgdb_key = s.steamgriddb_api_key.trim().to_string();
        #[allow(clippy::type_complexity)]
        let mut sgdb_jobs: Vec<(GameId, String, [bool; 3], PathBuf, String)> = Vec::new();
        {
            let lib = self.lib.borrow();
            let dir = self.paths.artwork_dir();
            let mut games: Vec<&Game> = lib.games.iter().filter(|g| !g.hidden).collect();
            games.sort_by(|a, b| b.installed.cmp(&a.installed).then_with(|| a.sort_key.cmp(&b.sort_key)));
            for g in games {
                let stem = format!("{}-{}", g.source.as_str(), sanitize(&g.source_key));
                if s.online_artwork {
                    let a = &g.artwork;
                    for (kind, local, url, suffix) in [
                        (ArtworkKind::Cover, &a.cover, &a.cover_url, "cover"),
                        (ArtworkKind::Banner, &a.banner, &a.banner_url, "banner"),
                        (ArtworkKind::Logo, &a.logo, &a.logo_url, "logo"),
                    ] {
                        let missing = local.as_ref().is_none_or(|p| !p.is_file());
                        if let (true, Some(url)) = (missing, url) {
                            let key = format!("{stem}-{suffix}");
                            if !failures.contains_key(&key) {
                                art_jobs.push((g.id, kind, url_candidates(url), dir.join(&key), key));
                            }
                        }
                    }
                }
                // Visuel à chercher : absent du disque, sans adresse connue ou adresse en échec.
                let need = |local: &Option<PathBuf>, url: &Option<String>, suffix: &str| {
                    local.as_ref().is_none_or(|p| !p.is_file()) && (url.is_none() || failures.contains_key(&format!("{stem}-{suffix}")))
                };
                // Jeux sans visuels fournis par leur plateforme : autonomes, ajoutés à la main et
                // autres launchers (Ubisoft, EA, Xbox…), cherchés par leur nom.
                let by_name = matches!(g.source, GameSource::Standalone | GameSource::Manual) || GameSource::LAUNCHERS.contains(&g.source);
                if s.online_artwork && by_name && store_jobs.len() < STORE_PER_RUN {
                    let a = &g.artwork;
                    let want = [need(&a.cover, &a.cover_url, "cover"), need(&a.banner, &a.banner_url, "banner"), need(&a.logo, &a.logo_url, "logo")];
                    let key = format!("steamstore-{stem}");
                    if want.iter().any(|w| *w) && !failures.contains_key(&key) {
                        store_jobs.push((g.id, g.name.clone(), want, dir.join(&stem), key));
                    }
                }
                if s.online_artwork && g.source == GameSource::Emulated && libretro_jobs.len() < LIBRETRO_PER_RUN {
                    let system = g.platform.as_deref().and_then(|p| self.registry.borrow().platform(p).and_then(|d| d.libretro.clone()));
                    let a = &g.artwork;
                    let want = [need(&a.cover, &a.cover_url, "cover"), need(&a.banner, &a.banner_url, "banner")];
                    let key = format!("libretro-{stem}");
                    if let (Some(system), true, false) = (system, want.iter().any(|w| *w), failures.contains_key(&key)) {
                        let titles = halcyon_integrations::libretro::titles(g.executable.as_deref(), &g.name);
                        libretro_jobs.push((g.id, system, titles, want, dir.join(&stem), key));
                    }
                }
                if s.online_artwork
                    && !sgdb_key.is_empty()
                    && (by_name || g.source == GameSource::Minecraft)
                    && sgdb_jobs.len() < SGDB_PER_RUN
                {
                    let a = &g.artwork;
                    let want = [need(&a.cover, &a.cover_url, "cover"), need(&a.banner, &a.banner_url, "banner"), need(&a.logo, &a.logo_url, "logo")];
                    let key = format!("sgdb-{stem}");
                    if want.iter().any(|w| *w) && !failures.contains_key(&key) {
                        sgdb_jobs.push((g.id, g.name.clone(), want, dir.join(&stem), key));
                    }
                }
                if s.online_metadata
                    && g.source == GameSource::Steam
                    && g.description.is_none()
                    && meta_jobs.len() < METADATA_PER_RUN
                {
                    let key = format!("meta-{}", g.source_key);
                    if let (false, Ok(appid)) = (failures.contains_key(&key), g.source_key.parse::<u64>()) {
                        meta_jobs.push((g.id, appid, key));
                    }
                }
            }
        }
        if art_jobs.is_empty() && meta_jobs.is_empty() && sgdb_jobs.is_empty() && store_jobs.is_empty() && libretro_jobs.is_empty() {
            self.downloading.store(false, Ordering::SeqCst);
            return;
        }
        log::info!(
            "en ligne : {} visuels, {} jeux dans la boutique Steam, {} sur libretro-thumbnails, {} sur SteamGridDB, {} fiches à récupérer",
            art_jobs.len(),
            store_jobs.len(),
            libretro_jobs.len(),
            sgdb_jobs.len(),
            meta_jobs.len()
        );
        let task = self.task_start("online", tr!("Visuels et fiches en ligne"));
        self.task_update(
            task,
            None,
            Some(&tr!(
                "Visuels à récupérer : {sgdb_jobs} · fiches : {plugin_jobs}",
                sgdb_jobs = art_jobs.len() + store_jobs.len() + libretro_jobs.len() + sgdb_jobs.len(),
                plugin_jobs = meta_jobs.len()
            )),
        );
        let db = self.db.clone();
        let flag = self.downloading.clone();
        let paths = self.paths.clone();
        std::thread::Builder::new()
            .name("halcyon-online".into())
            .spawn(move || {
                let dl = Downloader::new();
                let mut network_errors = 0;
                let mut ok = 0;
                for (id, kind, urls, stem, fail_key) in art_jobs {
                    match dl.fetch_first(&urls, &stem) {
                        Ok(path) => {
                            network_errors = 0;
                            ok += 1;
                            if let Err(e) = db.lock().unwrap_or_else(|e| e.into_inner()).set_artwork(id, kind, Some(&path), false) {
                                log::error!("{e}");
                                continue;
                            }
                            post(move |c| c.on_artwork_downloaded(id, kind, path));
                        }
                        Err(FetchError::Network(e)) => {
                            network_errors += 1;
                            if network_errors >= 3 {
                                log::warn!("réseau indisponible : téléchargements interrompus ({e})");
                                break;
                            }
                        }
                        Err(FetchError::Unavailable(_)) => {
                            failures.insert(fail_key, now_unix());
                        }
                    }
                }
                // Visuels obtenus sans clé, par jeu (cover, bannière, logo) : SteamGridDB ne
                // cherche ensuite que ce qui manque encore.
                let mut got: HashMap<GameId, [bool; 3]> = HashMap::new();
                // Télécharge la première adresse qui répond et l'enregistre comme visuel du jeu.
                let save = |id: GameId, kind: ArtworkKind, urls: &[String], dest: &Path| -> Result<bool, FetchError> {
                    match dl.fetch_first(urls, dest) {
                        Ok(path) => {
                            if db.lock().unwrap_or_else(|e| e.into_inner()).set_artwork(id, kind, Some(&path), false).is_ok() {
                                post(move |c| c.on_artwork_downloaded(id, kind, path));
                            }
                            Ok(true)
                        }
                        Err(FetchError::Unavailable(_)) => Ok(false),
                        Err(e) => Err(e),
                    }
                };
                let named = |stem: &Path, suffix: &str| stem.with_file_name(format!("{}-{suffix}", stem.file_name().and_then(|n| n.to_str()).unwrap_or("jeu")));
                if network_errors < 3 {
                    'store: for (id, name, want, stem, key) in store_jobs {
                        std::thread::sleep(std::time::Duration::from_millis(1600));
                        match steam_web::store_search(&dl, &name) {
                            Ok(Some(appid)) => {
                                let urls = steam::cdn_artwork(appid);
                                let mut found = [false; 3];
                                for (i, (kind, suffix)) in [(ArtworkKind::Cover, "cover"), (ArtworkKind::Banner, "banner"), (ArtworkKind::Logo, "logo")].into_iter().enumerate() {
                                    if !want[i] {
                                        continue;
                                    }
                                    match save(id, kind, &url_candidates(&urls[i]), &named(&stem, suffix)) {
                                        Ok(true) => {
                                            found[i] = true;
                                            ok += 1;
                                        }
                                        Ok(false) => {}
                                        Err(e) => {
                                            log::warn!("boutique Steam interrompue : {e}");
                                            network_errors = 3;
                                            break 'store;
                                        }
                                    }
                                }
                                log::info!("boutique Steam : « {name} » → {appid}");
                                got.insert(id, found);
                                // Visuel absent de la boutique (souvent le logo) : nouvel essai
                                // après le délai habituel, pas à chaque démarrage.
                                if want.iter().zip(&found).any(|(w, f)| *w && !f) {
                                    failures.insert(key, now_unix());
                                }
                            }
                            Ok(None) | Err(FetchError::Unavailable(_)) => {
                                failures.insert(key, now_unix());
                            }
                            Err(FetchError::Network(e)) => {
                                log::warn!("boutique Steam interrompue : {e}");
                                network_errors = 3;
                                break;
                            }
                        }
                    }
                }
                if network_errors < 3 {
                    'libretro: for (id, system, titles, want, stem, key) in libretro_jobs {
                        use halcyon_integrations::libretro::{candidates, Thumb};
                        // Dépôts GitHub publics : rythme modéré.
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        let mut missing = false;
                        for (i, (kind, thumb, suffix)) in [(ArtworkKind::Cover, Thumb::Boxart, "cover"), (ArtworkKind::Banner, Thumb::Snap, "banner")].into_iter().enumerate() {
                            if !want[i] {
                                continue;
                            }
                            match save(id, kind, &candidates(&system, thumb, &titles), &named(&stem, suffix)) {
                                Ok(true) => ok += 1,
                                Ok(false) => missing = true,
                                Err(e) => {
                                    log::warn!("libretro-thumbnails interrompu : {e}");
                                    network_errors = 3;
                                    break 'libretro;
                                }
                            }
                        }
                        if missing {
                            failures.insert(key, now_unix());
                        }
                    }
                }
                if network_errors < 3 {
                    for (id, name, mut want, stem, key) in sgdb_jobs {
                        if let Some(done) = got.get(&id) {
                            for (w, d) in want.iter_mut().zip(done) {
                                *w &= !d;
                            }
                            if !want.iter().any(|w| *w) {
                                continue;
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        match halcyon_integrations::steamgriddb::find_art(&dl, &sgdb_key, &name, want) {
                            Ok(Some(art)) => {
                                let mut got = 0;
                                for (kind, url, suffix) in [
                                    (ArtworkKind::Cover, &art.cover, "cover"),
                                    (ArtworkKind::Banner, &art.banner, "banner"),
                                    (ArtworkKind::Logo, &art.logo, "logo"),
                                ] {
                                    let Some(url) = url else { continue };
                                    let dest = stem.with_file_name(format!("{}-{suffix}", stem.file_name().and_then(|n| n.to_str()).unwrap_or("jeu")));
                                    match dl.fetch_first(&url_candidates(url), &dest) {
                                        Ok(path) => {
                                            got += 1;
                                            ok += 1;
                                            if db.lock().unwrap_or_else(|e| e.into_inner()).set_artwork(id, kind, Some(&path), false).is_ok() {
                                                post(move |c| c.on_artwork_downloaded(id, kind, path));
                                            }
                                        }
                                        Err(e) => log::warn!("SteamGridDB, « {name} » : {e}"),
                                    }
                                }
                                log::info!("SteamGridDB : « {name} » (jeu {}) : {got} visuel(s)", art.game_id);
                                if got == 0 {
                                    failures.insert(key, now_unix());
                                }
                            }
                            Ok(None) => {
                                log::info!("SteamGridDB : « {name} » introuvable");
                                failures.insert(key, now_unix());
                            }
                            Err(FetchError::Unavailable(e)) if *e == tr!("accès refusé (clé d'API invalide ou profil privé)") => {
                                log::warn!("SteamGridDB : clé d'API refusée ({e})");
                                post(|c| c.toast(tr!("SteamGridDB a refusé la clé d'API : vérifiez-la dans Paramètres › Comptes"), true));
                                break;
                            }
                            Err(FetchError::Unavailable(e)) => {
                                log::warn!("SteamGridDB, « {name} » : {e}");
                                failures.insert(key, now_unix());
                            }
                            Err(FetchError::Network(e)) => {
                                log::warn!("SteamGridDB interrompu : {e}");
                                network_errors = 3;
                                break;
                            }
                        }
                    }
                }
                if network_errors < 3 {
                    for (id, appid, key) in meta_jobs {
                        // La boutique Steam limite à ~200 requêtes / 5 min.
                        std::thread::sleep(std::time::Duration::from_millis(1600));
                        match steam_web::store_metadata(&dl, appid) {
                            Ok(Some(meta)) => {
                                let _ = db.lock().unwrap_or_else(|e| e.into_inner()).apply_online_metadata(id, &meta);
                                post(move |c| c.on_metadata_updated(id));
                            }
                            Ok(None) | Err(FetchError::Unavailable(_)) => {
                                failures.insert(key, now_unix());
                            }
                            Err(FetchError::Network(e)) => {
                                log::warn!("métadonnées interrompues : {e}");
                                break;
                            }
                        }
                    }
                }
                save_failures(&paths, &failures);
                log::info!("{ok} visuels téléchargés");
                flag.store(false, Ordering::SeqCst);
                let interrupted = network_errors >= 3;
                post(move |c| {
                    let detail = if interrupted {
                        trn!(ok, "{n} visuel récupéré · réseau indisponible, reprise plus tard", "{n} visuels récupérés · réseau indisponible, reprise plus tard")
                    } else {
                        trn!(ok, "{n} visuel récupéré", "{n} visuels récupérés")
                    };
                    c.task_finish(task, !interrupted, detail, crate::tasks::Action::None);
                });
            })
            .ok();
    }

    pub(crate) fn on_artwork_downloaded(&self, id: GameId, kind: ArtworkKind, path: PathBuf) {
        if let Some(g) = self.lib.borrow_mut().get_mut(id) {
            match kind {
                ArtworkKind::Cover => g.artwork.cover = Some(path),
                ArtworkKind::Banner => g.artwork.banner = Some(path),
                ArtworkKind::Logo => g.artwork.logo = Some(path),
            }
        }
        self.images.invalidate(id);
        self.gl3d_forget(id);
        self.game_changed(id);
    }

    pub(crate) fn on_metadata_updated(&self, id: GameId) {
        let game = self.db().get_game(id);
        if let Ok(g) = game {
            self.lib.borrow_mut().upsert(g);
            if self.detail_id.get() == Some(id) {
                self.refresh_detail();
            }
            self.refresh_filters();
        }
    }
}

fn sanitize(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if cleaned.len() > 80 { format!("{:016x}", util::stable_hash(s)) } else { cleaned }
}

fn failures_path(paths: &AppPaths) -> PathBuf {
    paths.cache_dir.join("online-failures.json")
}

fn load_failures(paths: &AppPaths) -> HashMap<String, i64> {
    std::fs::read(failures_path(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_failures(paths: &AppPaths, failures: &HashMap<String, i64>) {
    if let Ok(data) = serde_json::to_vec(failures) {
        let _ = std::fs::write(failures_path(paths), data);
    }
}
