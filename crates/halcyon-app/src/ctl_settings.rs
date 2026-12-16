//! Contrôleur : page Paramètres (sources, dossiers, options) et état de la fenêtre.
//! Découpé de `controller.rs` en 2.0.

use crate::controller::Controller;
use crate::images;
use crate::{AppUi, SettingsUi, SourceInfo};
use halcyon_core::util;
use halcyon_core::{GameScanner, GameSource};
use halcyon_integrations::steam;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::path::PathBuf;

impl Controller {
    // ------------------------------------------------------------------ paramètres

    /// Sauvegardes et mods de la fiche ouverte (analyse plus coûteuse : pas à chaque rafraîchissement).
    pub(crate) fn refresh_game_tools(&self) {
        let Some(id) = self.detail_id.get() else { return };
        let g = self.lib.borrow().get(id).cloned();
        if let Some(g) = g {
            self.refresh_saves_tab(&g);
            if g.source != GameSource::Emulated {
                self.refresh_mods_tab(&g);
            }
        }
    }

    pub(crate) fn save_settings(&self) {
        if self.no_save.get() {
            return;
        }
        if let Err(e) = self.settings.borrow().save(&self.paths.settings_path()) {
            log::error!("enregistrement des paramètres impossible : {e}");
            self.toast(tr!("Paramètres non enregistrés : {e}", e = e), true);
        }
    }

    pub(crate) fn refresh_settings_ui(&self) {
        let Some(app) = self.app() else { return };
        let s = self.settings.borrow();
        let found = self.found.borrow();
        let lib = self.lib.borrow();
        let info = |source: GameSource, name: &str, enabled: bool, over: &Option<PathBuf>| {
            let (ok, path) = found.get(&source).cloned().unwrap_or_default();
            SourceInfo {
                key: source.as_str().into(),
                name: name.into(),
                enabled,
                found: ok,
                detected: path.into(),
                path_override: over.as_ref().map(|p| p.display().to_string()).unwrap_or_default().into(),
                count: lib.games.iter().filter(|g| g.source == source && g.installed).count() as i32,
            }
        };
        let sui = app.global::<SettingsUi>();
        sui.set_steam(info(GameSource::Steam, "Steam", s.steam_enabled, &s.steam_path));
        sui.set_epic(info(GameSource::Epic, &tr!("Epic Games (launcher Epic, Heroic ou Legendary)"), s.epic_enabled, &s.epic_manifests_path));
        sui.set_gog(info(GameSource::Gog, &tr!("GOG (Heroic ou GOG Galaxy)"), s.gog_enabled, &s.gog_heroic_path));
        let launchers: Vec<SourceInfo> = GameSource::LAUNCHERS
            .into_iter()
            .filter(|l| halcyon_integrations::launchers::LauncherScanner::supported(*l))
            .map(|l| info(l, &l.label(), !s.disabled_launchers.iter().any(|d| d == l.as_str()), &None))
            .collect();
        sui.set_launchers(ModelRc::new(VecModel::from(launchers)));
        let folders: Vec<SharedString> = s.scan_folders.iter().map(|p| p.display().to_string().into()).collect();
        sui.set_folders(ModelRc::new(VecModel::from(folders)));
        sui.set_online_artwork(s.online_artwork);
        sui.set_console_3d(s.console_3d);
        drop(s);
        self.lb_publish();
        let s = self.settings.borrow();
        sui.set_scan_on_startup(s.scan_on_startup);
        sui.set_minimize_on_launch(s.minimize_on_launch);
        sui.set_launch_screen(s.launch_screen);
        sui.set_break_reminder(s.break_reminder_hours.min(3) as i32);
        sui.set_free_games(s.free_games_notifications);
        sui.set_disk_alerts(s.disk_alerts);
        sui.set_discord_presence(s.discord_presence);
        sui.set_discord_client_id(s.discord_client_id.as_str().into());
        sui.set_animated_banner(s.animated_banner);
        sui.set_is_linux(cfg!(target_os = "linux"));
        sui.set_windows_runner(s.windows_runner.as_str().into());
        sui.set_steam_key(s.steam_api_key.as_str().into());
        sui.set_steam_id(s.steam_id.as_str().into());
        sui.set_steam_id_detected(self.local_steam_id().map(|i| i.to_string()).unwrap_or_default().into());
        sui.set_steam_local(self.steam_local().is_some());
        sui.set_ra_user(s.ra_user.as_str().into());
        sui.set_ra_key(s.ra_api_key.as_str().into());
        sui.set_online_metadata(s.online_metadata);
        sui.set_notifications(s.achievement_notifications);
        sui.set_polling(s.achievement_polling);
        sui.set_sync_on_startup(s.sync_achievements_on_startup);
        sui.set_check_updates(s.check_updates);
        sui.set_update_repo(s.update_repo.as_str().into());
        sui.set_start_big_picture(s.start_in_big_picture);
        sui.set_update_notifications(s.update_notifications);
        sui.set_nexus_key(s.nexus_api_key.as_str().into());
        sui.set_steamgriddb_key(s.steamgriddb_api_key.as_str().into());
        sui.set_offline_forced(s.offline_forced);
        sui.set_backups_dir(self.paths.data_dir.join("backups").to_string_lossy().into_owned().into());
        let thumbs = images::dir_size(&self.paths.thumbs_dir())
            + images::dir_size(&self.paths.artwork_dir())
            + images::dir_size(&self.paths.cache_dir.join("remote"));
        sui.set_cache_size(
            tr!("{thumbs} sur le disque · {u64} en mémoire", thumbs = util::format_size(thumbs), u64 = util::format_size(self.images.memory_usage() as u64))
                .into(),
        );
        sui.set_data_dir(self.paths.data_dir.display().to_string().into());
        sui.set_log_dir(self.paths.logs_dir.display().to_string().into());
        sui.set_version(env!("CARGO_PKG_VERSION").into());
    }

    pub(crate) fn set_source_enabled(&self, key: &str, enabled: bool) {
        {
            let mut s = self.settings.borrow_mut();
            match key {
                "steam" => s.steam_enabled = enabled,
                "epic" => s.epic_enabled = enabled,
                "gog" => s.gog_enabled = enabled,
                k if GameSource::LAUNCHERS.iter().any(|l| l.as_str() == k) => {
                    s.disabled_launchers.retain(|d| d != k);
                    if !enabled {
                        s.disabled_launchers.push(k.to_string());
                    }
                }
                _ => return,
            }
        }
        self.save_settings();
        self.refresh_settings_ui();
    }

    pub(crate) fn set_source_path(&self, key: &str, path: &str) {
        let path = Some(PathBuf::from(path.trim())).filter(|p| !p.as_os_str().is_empty());
        if let Some(p) = &path {
            if !p.is_dir() {
                self.toast(tr!("Dossier introuvable : {p}", p = p.display()), true);
                return;
            }
        }
        {
            let mut s = self.settings.borrow_mut();
            match key {
                "steam" => s.steam_path = path,
                "epic" => s.epic_manifests_path = path,
                "gog" => s.gog_heroic_path = path,
                _ => return,
            }
        }
        self.save_settings();
        self.detect_sources();
        self.refresh_settings_ui();
        let ok = self.found.borrow().get(&if key == "steam" { GameSource::Steam } else { GameSource::Epic }).is_some_and(|f| f.0);
        self.toast(
            if ok { tr!("Source trouvée — lancez une analyse pour importer les jeux") } else { tr!("Source toujours introuvable à cet emplacement") },
            !ok,
        );
    }

    pub(crate) fn add_folder(&self, path: &str) {
        let path = PathBuf::from(path.trim().trim_matches('"'));
        if path.as_os_str().is_empty() {
            return;
        }
        if !path.is_dir() {
            self.toast(tr!("Dossier introuvable : {path}", path = path.display()), true);
            return;
        }
        let key = util::path_key(&path);
        {
            let mut s = self.settings.borrow_mut();
            if s.scan_folders.iter().any(|p| util::path_key(p) == key) {
                drop(s);
                self.toast(tr!("Ce dossier est déjà surveillé"), true);
                return;
            }
            s.scan_folders.push(path);
        }
        self.save_settings();
        self.refresh_settings_ui();
        self.start_scan();
    }

    pub(crate) fn remove_folder(&self, index: usize) {
        {
            let mut s = self.settings.borrow_mut();
            if index >= s.scan_folders.len() {
                return;
            }
            s.scan_folders.remove(index);
        }
        self.save_settings();
        self.refresh_settings_ui();
        self.start_scan();
    }

    pub(crate) fn set_option(&self, name: &str, value: bool) {
        {
            let mut s = self.settings.borrow_mut();
            match name {
                "online_artwork" => s.online_artwork = value,
                "scan_on_startup" => s.scan_on_startup = value,
                "minimize_on_launch" => s.minimize_on_launch = value,
                "online_metadata" => s.online_metadata = value,
                "achievement_notifications" => s.achievement_notifications = value,
                "achievement_polling" => s.achievement_polling = value,
                "sync_achievements_on_startup" => s.sync_achievements_on_startup = value,
                "check_updates" => s.check_updates = value,
                "start_in_big_picture" => s.start_in_big_picture = value,
                "offline_forced" => s.offline_forced = value,
                "launch_screen" => s.launch_screen = value,
                "free_games_notifications" => s.free_games_notifications = value,
                "disk_alerts" => s.disk_alerts = value,
                "discord_presence" => s.discord_presence = value,
                "animated_banner" => s.animated_banner = value,
                "console_3d" => s.console_3d = value,
                _ => return,
            }
        }
        self.save_settings();
        self.refresh_settings_ui();
        if (name == "online_artwork" || name == "online_metadata") && value {
            self.start_online_jobs();
        }
        if name == "console_3d" {
            self.gl3d_redraw();
        }
        if name == "free_games_notifications" && value {
            self.check_free_games();
        }
        if name == "disk_alerts" && value {
            self.check_disks();
        }
        if name == "discord_presence" {
            self.update_presence();
        }
        if name == "animated_banner" {
            self.refresh_detail_media();
        }
        if name == "offline_forced" {
            let online = self.online.get();
            if let Some(app) = self.app() {
                app.global::<AppUi>().set_online(online && !value);
            }
            if !value && online {
                self.start_online_jobs();
            }
        }
    }

    pub(crate) fn set_text(&self, key: &str, value: &str) {
        let v = value.trim().to_string();
        {
            let mut s = self.settings.borrow_mut();
            match key {
                "steam_api_key" => s.steam_api_key = v.clone(),
                "steam_id" => {
                    if !v.is_empty() && v.parse::<u64>().is_err() {
                        drop(s);
                        self.toast(tr!("Le SteamID64 est un nombre (17 chiffres)"), true);
                        return;
                    }
                    s.steam_id = v.clone();
                }
                "ra_user" => s.ra_user = v.clone(),
                "ra_api_key" => s.ra_api_key = v.clone(),
                "windows_runner" => s.windows_runner = if v.is_empty() { "wine".into() } else { v.clone() },
                "update_repo" => s.update_repo = v.clone(),
                "nexus_api_key" => s.nexus_api_key = v.clone(),
                "steamgriddb_api_key" => s.steamgriddb_api_key = v.clone(),
                "discord_client_id" => {
                    if !v.chars().all(|c| c.is_ascii_digit()) {
                        drop(s);
                        self.toast(tr!("L'identifiant d'application Discord est un nombre"), true);
                        return;
                    }
                    s.discord_client_id = v.clone();
                }
                _ => return,
            }
        }
        self.save_settings();
        if key == "steamgriddb_api_key" {
            self.start_online_jobs();
        }
        self.refresh_settings_ui();
        self.refresh_ach_page();
        self.toast(tr!("Enregistré"), false);
    }

    pub(crate) fn clear_cache(&self) {
        let mut removed = 0u64;
        for dir in [self.paths.thumbs_dir(), self.paths.cache_dir.join("remote")] {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    if std::fs::remove_file(e.path()).is_ok() {
                        removed += len;
                    }
                }
            }
        }
        self.refresh_settings_ui();
        self.toast(tr!("{removed} libérés", removed = util::format_size(removed)), false);
    }

    pub(crate) fn save_window_state(&self) {
        if let Some(app) = self.app() {
            let w = app.window();
            if !self.bp.borrow().active {
                let scale = w.scale_factor();
                let size = w.size().to_logical(scale);
                let mut s = self.settings.borrow_mut();
                s.window_maximized = w.is_maximized();
                if !s.window_maximized && size.width > 0.0 {
                    s.window_width = size.width as u32;
                    s.window_height = size.height as u32;
                }
            }
        }
        self.save_settings();
    }

    pub(crate) fn local_steam_id(&self) -> Option<u64> {
        let root = steam::SteamScanner::new(self.settings.borrow().steam_path.clone()).root()?;
        steam::local_steam_id64(&root)
    }
}
