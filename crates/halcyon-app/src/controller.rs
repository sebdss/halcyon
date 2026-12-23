//! Contrôleur : relie l'interface Slint à la bibliothèque, la base et les tâches de fond.
//!
//! Règle d'or : le thread de l'interface ne fait que des opérations courtes.
//! Analyse des sources, décodage d'images, téléchargements, succès et suivi des
//! sessions tournent dans des threads ; leurs résultats reviennent par `post()`.
//!
//! Le contrôleur est réparti en plusieurs fichiers (`ctl_*.rs`) par domaine.

use crate::ctl_bigpicture::BigPicture;
use crate::images::{ImageCache, ImageKey, Kind, LoadResult};
use crate::models::{card_for, detail_for, GridModel, LibraryData, ListModel, Tracking};
use crate::remote::RemoteImages;
use crate::{
    dialogs, Actions, AppUi, AppWindow, BpUi, CollectionItem, DetailUi, GameCard, HomeUi, LibraryUi, Nav,
    Page, SettingsUi,
};
use halcyon_core::achievements::Progress;
use halcyon_core::util;
use halcyon_core::{
    Collection, Game, GameId, GameSource, LaunchSettingsUpdate, ManualGameInput, MetadataUpdate, SortKey, SourceFilter,
};
use halcyon_integrations::emulators::{Detected, Registry};
use halcyon_integrations::launcher::{self, LaunchOptions};
use halcyon_integrations::steam;
use halcyon_storage::{now_unix, AppPaths, ArtworkKind, Database, Settings};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

thread_local! {
    static CONTROLLER: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

/// Exécute `f` sur le thread de l'interface, avec le contrôleur.
pub fn post(f: impl FnOnce(&Rc<Controller>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let ctrl = CONTROLLER.with(|c| c.borrow().clone());
        if let Some(ctrl) = ctrl {
            f(&ctrl);
        }
    });
}

/// Nombre de jeux par étagère de l'accueil.
/// Les échecs de téléchargement ne sont pas retentés avant ce délai.
pub(crate) const RETRY_SECS: i64 = 7 * 86_400;
/// Fiches boutique Steam récupérées par analyse (limite de débit de la boutique).
pub(crate) const METADATA_PER_RUN: usize = 150;
/// Jeux interrogés sur SteamGridDB par passe (4 requêtes chacun au plus).
pub(crate) const SGDB_PER_RUN: usize = 60;
/// Recherches dans la boutique Steam par passage (elle limite à ~200 requêtes / 5 min).
pub(crate) const STORE_PER_RUN: usize = 40;
/// Jeux émulés cherchés dans libretro-thumbnails par passage.
pub(crate) const LIBRETRO_PER_RUN: usize = 80;

pub struct Controller {
    pub(crate) app: slint::Weak<AppWindow>,
    pub(crate) paths: AppPaths,
    pub(crate) db: Arc<Mutex<Database>>,
    pub(crate) settings: RefCell<Settings>,
    pub(crate) lib: Rc<RefCell<LibraryData>>,
    pub(crate) images: Rc<ImageCache>,
    pub(crate) remote: Rc<RemoteImages>,
    pub(crate) grid: Rc<GridModel>,
    pub(crate) list: Rc<ListModel>,
    pub(crate) shelves: [Rc<VecModel<GameCard>>; 3],
    pub(crate) detail_id: Cell<Option<GameId>>,
    pub(crate) hero_id: Cell<Option<GameId>>,
    /// Jeu mis à l'affiche depuis la bande de l'accueil (sinon : le dernier lancé).
    pub(crate) hero_pick: Cell<Option<GameId>>,
    /// Captures Steam affichées par le widget de l'accueil.
    pub(crate) home_captures: RefCell<Vec<steam::Screenshot>>,
    /// Jeu sélectionné dans la bibliothèque (clavier, manette).
    pub(crate) lib_selected: Cell<Option<GameId>>,
    /// Captures locales de la fiche affichée (jeu, liste).
    pub(crate) detail_captures: RefCell<(Option<GameId>, Vec<steam::Screenshot>)>,
    pub(crate) scanning: Cell<bool>,
    pub(crate) downloading: Arc<AtomicBool>,
    pub(crate) found: RefCell<HashMap<GameSource, (bool, String)>>,
    pub(crate) registry: RefCell<Registry>,
    pub(crate) detected: RefCell<HashMap<String, Detected>>,
    pub(crate) collections: RefCell<Vec<Collection>>,
    pub(crate) coll: RefCell<crate::ctl_collections::CollState>,
    pub(crate) uninstall: RefCell<crate::ctl_uninstall::UninstallState>,
    pub(crate) lb: RefCell<crate::ctl_launchbox::LbState>,
    pub(crate) view3d: RefCell<crate::ctl_gl3d::View3d>,
    pub(crate) genres: RefCell<Vec<String>>,
    /// Sources supplémentaires de l'index de la bibliothèque (autres launchers présents).
    pub(crate) extra_sources: RefCell<Vec<GameSource>>,
    pub(crate) progress: RefCell<HashMap<GameId, Progress>>,
    pub(crate) ach_syncing: Cell<bool>,
    pub(crate) poll_generation: Arc<AtomicU64>,
    pub(crate) active_session: Cell<Option<GameId>>,
    pub(crate) break_timer: RefCell<Option<slint::Timer>>,
    pub(crate) free_games: RefCell<Vec<halcyon_integrations::epic_free::FreeGame>>,
    pub(crate) presence: RefCell<halcyon_integrations::discord::Presence>,
    /// Jeu dont la configuration requise est affichée (évite de la redemander).
    pub(crate) req_shown: Cell<Option<GameId>>,
    pub(crate) bp: RefCell<BigPicture>,
    pub(crate) bp_clock: RefCell<Option<slint::Timer>>,
    pub(crate) pad_connected: Cell<bool>,
    /// Dernier appui sur la barre de titre intégrée (double-clic : agrandir).
    pub(crate) frame_last_press: Cell<Option<std::time::Instant>>,
    pub(crate) smart: RefCell<Vec<halcyon_storage::SmartCollection>>,
    pub(crate) smart_edit: RefCell<crate::ctl_tracking::SmartEdit>,
    pub(crate) smart_rules: Rc<VecModel<crate::RuleRow>>,
    pub(crate) journal_cats: RefCell<Vec<bool>>,
    pub(crate) update_timer: RefCell<Option<slint::Timer>>,
    pub(crate) edit_companions: Rc<VecModel<crate::CompanionRow>>,
    pub(crate) editing_profile: RefCell<Option<halcyon_core::profiles::LaunchProfile>>,
    pub(crate) online: Cell<bool>,
    pub(crate) save_root_ok: Cell<bool>,
    /// Ne plus écrire les paramètres (restauration en cours).
    pub(crate) no_save: Cell<bool>,
    /// Emplacements de sauvegarde fournis par les extensions (nom compact du jeu → motifs).
    pub(crate) save_candidates: RefCell<Vec<halcyon_integrations::saves::Candidate>>,
    /// Base Ludusavi des emplacements de sauvegarde (chargée en arrière-plan).
    pub(crate) ludusavi: RefCell<Option<Arc<halcyon_integrations::ludusavi::Index>>>,
    /// Titres des objets du Steam Workshop déjà demandés (identifiant → titre).
    pub(crate) workshop_titles: RefCell<HashMap<u64, String>>,
    pub(crate) save_remote: RefCell<Option<String>>,
    pub(crate) mod_profile_cache: RefCell<Option<halcyon_storage::ModProfile>>,
    /// Extensions activées et valides.
    pub(crate) pads: RefCell<Vec<crate::gamepad::PadInfo>>,
    pub(crate) mc: RefCell<crate::ctl_minecraft::McState>,
    pub(crate) perfc: RefCell<crate::ctl_perf::PerfState>,
    pub(crate) fortnite: RefCell<crate::ctl_fortnite::FortniteState>,
    pub(crate) downloads_timer: RefCell<Option<slint::Timer>>,
    pub(crate) news_cache: RefCell<HashMap<GameId, (i64, Vec<halcyon_integrations::news::NewsItem>)>>,
    pub(crate) tray: RefCell<Option<crate::tray::Tray>>,
    pub(crate) hotkey: RefCell<Option<(global_hotkey::GlobalHotKeyManager, global_hotkey::hotkey::HotKey)>>,
    pub(crate) system_timer: RefCell<Option<slint::Timer>>,
    pub(crate) mini: RefCell<Option<crate::MiniWindow>>,
    pub(crate) companion: RefCell<Option<crate::CompanionWindow>>,
    pub(crate) companion_timer: RefCell<Option<slint::Timer>>,
    pub(crate) companion_game: Cell<Option<GameId>>,
    pub(crate) hus: RefCell<crate::ctl_update::Hus>,
    pub(crate) history: RefCell<crate::nav::History<Page>>,
    pub(crate) tasks: RefCell<crate::tasks::TaskCenter>,
    /// Mode Performance automatique (partie en cours).
    pub(crate) perf_auto_active: Cell<bool>,
    /// Moteur audio (fil dédié, périphérique ouvert au premier son).
    pub(crate) audio: halcyon_audio::Audio,
    pub(crate) shell_timer: RefCell<Option<slint::Timer>>,
    #[allow(clippy::type_complexity)]
    pub(crate) pending_confirm: RefCell<Option<Box<dyn FnOnce(&Rc<Controller>)>>>,
}

impl Controller {
    pub fn install(app: &AppWindow, paths: AppPaths, db: Database, settings: Settings, games: Vec<Game>) -> Rc<Self> {
        let lib = Rc::new(RefCell::new(LibraryData { columns: 6, ..Default::default() }));
        let workers = std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(2).clamp(1, 3);
        let images = Rc::new(ImageCache::new(paths.thumbs_dir(), workers, |key, result| {
            post(move |c| c.on_image_loaded(key, result));
        }));
        let remote = Rc::new(RemoteImages::new(paths.cache_dir.join("remote"), |url, ok| {
            post(move |c| c.on_remote_ready(url, ok));
        }));
        let audio = halcyon_audio::Audio::start(crate::ctl_sound::mix_from(&settings.sound));
        let ctrl = Rc::new(Self {
            app: app.as_weak(),
            db: Arc::new(Mutex::new(db)),
            settings: RefCell::new(settings),
            grid: Rc::new(GridModel::new(lib.clone(), images.clone())),
            list: Rc::new(ListModel::new(lib.clone(), images.clone())),
            lib,
            images,
            remote,
            shelves: [Rc::new(VecModel::default()), Rc::new(VecModel::default()), Rc::new(VecModel::default())],
            detail_id: Cell::new(None),
            hero_id: Cell::new(None),
            hero_pick: Cell::new(None),
            home_captures: RefCell::new(Vec::new()),
            lib_selected: Cell::new(None),
            detail_captures: RefCell::new((None, Vec::new())),
            scanning: Cell::new(false),
            downloading: Arc::new(AtomicBool::new(false)),
            found: RefCell::new(HashMap::new()),
            registry: RefCell::new(Registry::default()),
            detected: RefCell::new(HashMap::new()),
            collections: RefCell::new(Vec::new()),
            coll: RefCell::new(Default::default()),
            uninstall: RefCell::new(Default::default()),
            lb: RefCell::new(Default::default()),
            view3d: RefCell::new(Default::default()),
            genres: RefCell::new(Vec::new()),
            extra_sources: RefCell::new(Vec::new()),
            progress: RefCell::new(HashMap::new()),
            ach_syncing: Cell::new(false),
            poll_generation: Arc::new(AtomicU64::new(0)),
            active_session: Cell::new(None),
            break_timer: RefCell::new(None),
            free_games: RefCell::new(Vec::new()),
            presence: RefCell::new(Default::default()),
            req_shown: Cell::new(None),
            bp: RefCell::new(BigPicture::default()),
            bp_clock: RefCell::new(None),
            pad_connected: Cell::new(false),
            frame_last_press: Cell::new(None),
            smart: RefCell::new(Vec::new()),
            smart_edit: RefCell::new(Default::default()),
            smart_rules: Rc::new(VecModel::default()),
            journal_cats: RefCell::new(Vec::new()),
            update_timer: RefCell::new(None),
            edit_companions: Rc::new(VecModel::default()),
            editing_profile: RefCell::new(None),
            pending_confirm: RefCell::new(None),
            online: Cell::new(true),
            save_root_ok: Cell::new(true),
            no_save: Cell::new(false),
            save_candidates: RefCell::new(Vec::new()),
            ludusavi: RefCell::new(None),
            workshop_titles: RefCell::new(HashMap::new()),
            save_remote: RefCell::new(None),
            mod_profile_cache: RefCell::new(None),
            pads: RefCell::new(Vec::new()),
            mc: RefCell::new(Default::default()),
            tray: RefCell::new(None),
            hotkey: RefCell::new(None),
            system_timer: RefCell::new(None),
            mini: RefCell::new(None),
            companion: RefCell::new(None),
            companion_timer: RefCell::new(None),
            companion_game: Cell::new(None),
            hus: RefCell::new(Default::default()),
            history: RefCell::new(crate::nav::History::new(Page::Home, 60)),
            tasks: RefCell::new(crate::tasks::TaskCenter::default()),
            perf_auto_active: Cell::new(false),
            perfc: RefCell::new(Default::default()),
            fortnite: RefCell::new(Default::default()),
            downloads_timer: RefCell::new(None),
            news_cache: RefCell::new(HashMap::new()),
            audio,
            shell_timer: RefCell::new(None),
            paths,
        });
        CONTROLLER.with(|c| *c.borrow_mut() = Some(ctrl.clone()));

        // Chronométrage du démarrage (journal détaillé : HALCYON_DEBUG=1).
        let mut sw = crate::perf::Stopwatch::new("démarrage");
        sw.lap("extensions");
        ctrl.load_registry();
        ctrl.detect_emulators();
        sw.lap("émulateurs");
        ctrl.apply_appearance();
        ctrl.apply_ui_modes();
        ctrl.apply_pad_profile();
        sw.lap("apparence");
        ctrl.restore_ui_state(app);
        ctrl.lib.borrow_mut().set_games(games);
        sw.lap("bibliothèque en mémoire");
        ctrl.wire(app);
        sw.lap("câblage");
        ctrl.detect_sources();
        sw.lap("sources");
        if let Err(e) = ctrl.db().seed_smart_collections() {
            log::warn!("collections intelligentes par défaut non créées : {e}");
        }
        ctrl.reload_smart();
        ctrl.reload_collections();
        ctrl.reload_progress();
        sw.lap("collections et succès");
        ctrl.refresh_all();
        sw.lap("vues");
        // Pages secondaires : calculées à leur ouverture, ou juste après la première image
        // pour ce qui alimente la barre latérale (badges).
        ctrl.refresh_emulators_ui();
        sw.lap("émulateurs (badge)");
        sw.finish();
        ctrl
    }

    /// Tâches de démarrage, une fois la première image affichée.
    pub fn startup(self: &Rc<Self>) {
        self.apply_download_settings();
        // Badge « Mises à jour » et compteurs des collections intelligentes : différés après
        // l'affichage de la première image.
        self.refresh_updates();
        self.refresh_smart_ui();
        self.ensure_update_polling();
        self.start_connectivity_monitor();
        self.sync_pending_saves();
        self.start_ludusavi();
        self.announce_recap();
        self.check_free_games();
        self.check_disks();
        self.ensure_tray();
        self.register_global_hotkey();
        self.start_system_timer();
        self.refresh_system_ui();
        // Le démarrage automatique enregistré par une autre version est resynchronisé.
        let auto = crate::desktop::autostart_enabled();
        if auto != self.settings.borrow().autostart {
            self.settings.borrow_mut().autostart = auto;
            self.save_settings();
        }
        let s = self.settings.borrow().clone();
        if s.start_in_big_picture {
            self.enter_big_picture();
        }
        if s.scan_on_startup {
            self.start_scan();
        } else if s.sync_achievements_on_startup {
            self.start_ach_sync(None, false);
        }
    }

    pub(crate) fn app(&self) -> Option<AppWindow> {
        self.app.upgrade()
    }

    pub(crate) fn db(&self) -> std::sync::MutexGuard<'_, Database> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn toast(&self, msg: impl Into<SharedString>, error: bool) {
        let msg: SharedString = msg.into();
        if error {
            self.sound(halcyon_audio::Cue::Error);
        }
        // Chaque bandeau est conservé dans le centre de commandes (les erreurs en particulier).
        self.task_event(if error { "error" } else { "notice" }, msg.as_str(), "", error, crate::tasks::Action::None);
        if let Some(app) = self.app() {
            let ui = app.global::<AppUi>();
            ui.set_toast(msg);
            ui.set_toast_error(error);
            ui.set_toast_visible(true);
        }
    }

    pub(crate) fn launch_options(&self) -> LaunchOptions {
        LaunchOptions { windows_runner: self.settings.borrow().windows_runner.clone() }
    }

    // ------------------------------------------------------------------ câblage

    pub(crate) fn restore_ui_state(&self, app: &AppWindow) {
        let s = self.settings.borrow();
        let lui = app.global::<LibraryUi>();
        let sort = SortKey::parse(&s.library_sort);
        lui.set_sort(SortKey::ALL.iter().position(|k| *k == sort).unwrap_or(0) as i32);
        lui.set_list_view(s.library_view == halcyon_storage::settings::LibraryView::List);
        lui.set_card_width(s.card_width as f32);
        drop(s);
        lui.set_view_mode(self.saved_view());
        let s = self.settings.borrow();
        lui.set_rows(ModelRc::from(self.grid.clone()));
        lui.set_items(ModelRc::from(self.list.clone()));
        drop(s);
        self.lib.borrow_mut().query = self.read_query(app);

        let home = app.global::<HomeUi>();
        home.set_recent(ModelRc::from(self.shelves[0].clone()));
        home.set_favorites(ModelRc::from(self.shelves[1].clone()));
        home.set_added(ModelRc::from(self.shelves[2].clone()));

        let ui = app.global::<AppUi>();
        ui.set_can_browse(dialogs::AVAILABLE);
        ui.set_scan_status(tr!("Jamais analysé pendant cette session").into());
    }

    pub(crate) fn wire(self: &Rc<Self>, app: &AppWindow) {
        self.wire_recap_with(app);
        let weak = Rc::downgrade(self);
        // Chaque callback récupère le contrôleur sans cycle de références.
        macro_rules! with {
            (|$c:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = weak.clone();
                move |$($arg),*| {
                    if let Some($c) = weak.upgrade() {
                        $body
                    }
                }
            }};
        }
        macro_rules! with_ret {
            ($default:expr, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = weak.clone();
                move |$($arg),*| weak.upgrade().map(|$c| $body).unwrap_or($default)
            }};
        }

        let actions = app.global::<Actions>();
        actions.on_open_game(with!(|c, id| c.open_game(id as GameId)));
        actions.on_play(with!(|c, id| c.play(id as GameId)));
        actions.on_toggle_favorite(with!(|c, id| c.toggle_favorite(id as GameId)));
        actions.on_toggle_hidden(with!(|c, id| c.toggle_hidden(id as GameId)));
        actions.on_open_folder(with!(|c, path| c.open_folder(&path)));
        actions.on_rescan(with!(|c| c.start_scan()));
        actions.on_open_url(with!(|c, url| c.open_url(&url)));
        actions.on_enter_big_picture(with!(|c| c.enter_big_picture()));
        actions.on_page_shown(with!(|c, page| c.on_page_shown(page)));
        actions.on_open_collections(with!(|c| c.open_collections_from_library()));

        let lui = app.global::<LibraryUi>();
        lui.on_query_changed(with!(|c| c.on_query_changed()));
        lui.on_columns_changed(with!(|c, n| c.on_columns_changed(n)));
        lui.on_view_changed(with!(|c| c.on_view_changed()));
        lui.on_move_selection(with!(|c, dx, dy| c.move_selection(dx, dy)));
        lui.on_select_index(with!(|c, i| c.select_index(i)));
        lui.on_activate_selection(with!(|c, play| c.activate_selection(play)));
        lui.on_card_size(with!(|c, px| c.set_card_size(px)));

        let dui = app.global::<DetailUi>();
        dui.on_save_launch(with!(|c, id, name, exe, args, wd| c.save_launch(id as GameId, &name, &exe, &args, &wd)));
        dui.on_save_metadata(with!(|c, id, d, dev, publ, rel, genres, tags| c.save_metadata(id as GameId, &d, &dev, &publ, &rel, &genres, &tags)));
        dui.on_set_status(with!(|c, id, s| c.set_status(id as GameId, s.max(0) as usize)));
        dui.on_save_notes(with!(|c, id, notes| c.save_notes(id as GameId, &notes)));
        dui.on_set_manual_playtime(with!(|c, id, v| c.set_manual_playtime(id as GameId, &v)));
        dui.on_play_with(with!(|c, id, p| c.play_from_detail(id as GameId, p)));
        dui.on_new_profile(with!(|c, id| c.new_profile(id as GameId)));
        dui.on_edit_profile(with!(|c, id| c.edit_profile(id as i64)));
        dui.on_save_profile(with!(|c, id, row| c.save_profile(id as GameId, row)));
        dui.on_delete_profile(with!(|c, id| c.delete_profile(id as i64)));
        dui.on_add_companion(with!(|c, path, args, close| c.add_companion(&path, &args, close)));
        dui.on_remove_companion(with!(|c, i| c.remove_companion(i.max(0) as usize)));
        dui.set_edit_companions(ModelRc::from(self.edit_companions.clone()));
        dui.on_save_add_location(with!(|c, id, p| c.add_save_location(id as GameId, &p)));
        dui.on_save_associate(with!(|c, id, i| c.associate_candidate(id as GameId, i.max(0) as usize)));
        dui.on_save_remove_location(with!(|c, id, i| c.remove_save_location(id as GameId, i.max(0) as usize)));
        dui.on_save_set_auto(with!(|c, id, b, a| c.set_save_auto(id as GameId, b, a)));
        dui.on_save_now(with!(|c, id, note| c.save_now(id as GameId, &note)));
        dui.on_save_restore(with!(|c, id, s| c.restore_snapshot(id as GameId, &s)));
        dui.on_save_compare(with!(|c, id, s| c.compare_snapshot(id as GameId, &s)));
        dui.on_save_delete(with!(|c, id, s| c.delete_snapshot(id as GameId, &s)));
        dui.on_save_keep_local(with!(|c, id| c.keep_local_saves(id as GameId)));
        dui.on_save_restore_remote(with!(|c, id| c.restore_remote(id as GameId)));
        dui.on_tools_refresh(with!(|c| c.refresh_game_tools()));
        dui.on_mod_toggle(with!(|c, id, m| c.toggle_mod(id as GameId, &m)));
        dui.on_mod_move(with!(|c, id, m, d| c.move_mod(id as GameId, &m, d)));
        dui.on_mod_import(with!(|c, id, p, n| c.import_mod(id as GameId, &p, &n)));
        dui.on_mod_delete(with!(|c, id, m| c.delete_mod(id as GameId, &m)));
        dui.on_mod_save_info(with!(|c, id, m, v, n| c.save_mod_info(id as GameId, &m, &v, &n)));
        dui.on_mod_set_adapter(with!(|c, id, i, t| c.set_mod_adapter(id as GameId, i.max(0) as usize, &t)));
        dui.on_mod_select_profile(with!(|c, id, i| c.select_mod_profile(id as GameId, i.max(0) as usize)));
        dui.on_mod_new_profile(with!(|c, id, n| c.new_mod_profile(id as GameId, &n)));
        dui.on_mod_delete_profile(with!(|c, id| c.delete_mod_profile(id as GameId)));
        dui.on_mod_deploy(with!(|c, id| c.deploy_mods(id as GameId)));
        dui.on_mod_undeploy(with!(|c, id| c.undeploy_mods(id as GameId)));
        dui.on_mod_check(with!(|c, id, d| c.check_mod_versions(id as GameId, &d)));

        let svui = app.global::<crate::SavesUi>();
        svui.on_set_root(with!(|c, p| c.set_save_root(&p)));
        svui.on_add_mirror(with!(|c, p| c.add_save_mirror(&p)));
        svui.on_remove_mirror(with!(|c, i| c.remove_save_mirror(i.max(0) as usize)));
        svui.on_set_keep(with!(|c, v| c.set_save_keep(&v)));
        svui.on_set_machine(with!(|c, v| c.set_machine_name(&v)));
        svui.on_detect_all(with!(|c| c.detect_all_saves()));
        svui.on_sync(with!(|c| c.sync_pending_saves()));

        let jui = app.global::<crate::JournalUi>();
        jui.on_toggle_category(with!(|c, i| c.toggle_journal_category(i.max(0) as usize)));
        jui.on_search_changed(with!(|c| c.refresh_journal()));
        jui.on_clear_filters(with!(|c| c.clear_journal_filters()));

        let uui = app.global::<crate::UpdatesUi>();
        uui.on_open_client(with!(|c, id| c.open_update_client(id as GameId)));
        uui.on_set_notify(with!(|c, v| c.set_update_notify(v)));
        uui.on_refresh(with!(|c| c.start_scan()));

        let smart = app.global::<crate::SmartUi>();
        smart.on_edit(with!(|c, id| c.smart_edit_existing(id as i64)));
        smart.on_create(with!(|c| c.smart_create()));
        smart.on_set_rule(with!(|c, i, k, p, n| c.smart_set_rule(i.max(0) as usize, k.max(0) as usize, &p, n)));
        smart.on_source_index(|key| GameSource::ALL.iter().position(|s| s.as_str() == key.as_str()).unwrap_or(0) as i32);
        smart.on_add_rule(with!(|c| c.smart_add_rule()));
        smart.on_remove_rule(with!(|c, i| c.smart_remove_rule(i.max(0) as usize)));
        smart.on_set_match_all(with!(|c, v| c.smart_set_match_all(v)));
        smart.on_save(with!(|c| c.smart_save()));
        smart.on_remove(with!(|c, id| c.smart_remove(id as i64)));
        smart.on_show(with!(|c, id| c.smart_show(id as i64)));
        dui.on_set_artwork(with!(|c, id, kind, path| c.set_custom_artwork(id as GameId, &kind, &path)));
        dui.on_set_emulator(with!(|c, id, index| c.set_game_emulator(id as GameId, index as usize)));
        dui.on_set_ra_id(with!(|c, id, value| c.set_ra_id(id as GameId, &value)));
        dui.on_remove(with!(|c, id| c.remove_game(id as GameId)));
        dui.on_toggle_collection(with!(|c, game, col| c.toggle_collection(game as GameId, col as i64)));
        dui.on_create_collection(with!(|c, game, name| c.create_collection(game as GameId, &name)));
        dui.on_sync_achievements(with!(|c, id| c.start_ach_sync(Some(id as GameId), true)));
        dui.on_add_custom_achievement(with!(|c, id, name, desc| c.add_custom_achievement(id as GameId, &name, &desc)));
        dui.on_toggle_custom_achievement(with!(|c, id| c.toggle_custom_achievement(id as i64)));
        dui.on_delete_custom_achievement(with!(|c, id| c.delete_custom_achievement(id as i64)));
        dui.on_browse_image(|| dialogs::pick_image().unwrap_or_default().into());

        let ach = app.global::<crate::AchUi>();
        ach.on_sync_all(with!(|c| c.start_ach_sync(None, true)));

        let emu = app.global::<crate::EmuUi>();
        emu.on_set_path(with!(|c, id, path| c.set_emulator_path(&id, &path)));
        emu.on_set_args(with!(|c, id, args| c.set_emulator_args(&id, &args)));
        emu.on_set_fullscreen(with!(|c, id, v| c.set_emulator_fullscreen(&id, v)));
        emu.on_set_default(with!(|c, platform, index| c.set_platform_default(&platform, index as usize)));
        emu.on_add_folder(with!(|c, index, path| c.add_rom_folder(index as usize, &path)));
        emu.on_remove_folder(with!(|c, platform, index| c.remove_rom_folder(&platform, index as usize)));
        emu.on_redetect(with!(|c| c.redetect_emulators()));
        emu.on_open_form(with!(|c, id| c.open_emulator_form(&id)));
        emu.on_toggle_platform(with!(|c, i, on| c.toggle_form_platform(i.max(0) as usize, on)));
        emu.on_save_form(with!(|c| c.save_emulator_form()));
        emu.on_delete_emulator(with!(|c, id| c.delete_custom_emulator(&id)));
        emu.on_add_platform(with!(|c, name, exts| c.add_custom_platform(&name, &exts)));
        emu.on_open_defs(with!(|c| c.open_folder(&c.paths.data_dir.join("emulators").to_string_lossy())));

        let bp = app.global::<BpUi>();
        bp.on_input(with!(|c, action| c.bp_input(&action)));

        let sui = app.global::<SettingsUi>();
        sui.on_set_source_enabled(with!(|c, key, v| c.set_source_enabled(&key, v)));
        sui.on_set_source_path(with!(|c, key, path| c.set_source_path(&key, &path)));
        sui.on_add_folder(with!(|c, path| c.add_folder(&path)));
        sui.on_remove_folder(with!(|c, i| c.remove_folder(i as usize)));
        sui.on_set_option(with!(|c, name, v| c.set_option(&name, v)));
        sui.on_launchbox(with!(|c, action| match action.as_str() {
            "on" => c.lb_set_enabled(true),
            "off" => c.lb_set_enabled(false),
            "build" => c.lb_build(),
            "fetch-all" => c.lb_fetch_all(),
            _ => c.lb_cancel(),
        }));
        sui.on_set_break_reminder(with!(|c, i| {
            c.settings.borrow_mut().break_reminder_hours = i.clamp(0, 3) as u32;
            c.save_settings();
            c.refresh_settings_ui();
        }));
        sui.on_set_language(with!(|c, i| c.set_ui_language(i)));
        sui.on_set_text(with!(|c, key, value| c.set_text(&key, &value)));
        sui.on_clear_cache(with!(|c| c.clear_cache()));
        sui.on_open_logs(with!(|c| c.open_folder(&c.paths.logs_dir.to_string_lossy())));
        sui.on_open_data(with!(|c| c.open_folder(&c.paths.data_dir.to_string_lossy())));
        sui.on_export_config(with!(|c, secrets, mods| c.export_config(secrets, mods)));
        sui.on_import_config(with!(|c, p| c.import_config(&p)));

        let ui = app.global::<AppUi>();
        ui.on_browse_file(|| dialogs::pick_file().unwrap_or_default().into());
        ui.on_browse_folder(|| dialogs::pick_folder().unwrap_or_default().into());
        ui.on_add_game(with_ret!(false, |c, name, exe, args, wd| c.add_manual_game(&name, &exe, &args, &wd)));
        ui.on_confirm_accepted(with!(|c| c.on_confirm_accepted()));

        let tui = app.global::<crate::ThemeUi>();
        tui.on_select_theme(with!(|c, i| c.select_theme(i.max(0) as usize)));
        tui.on_set_accent(with!(|c, v| c.set_accent(&v)));
        tui.on_set_density(with!(|c, d| c.set_density(d)));
        tui.on_set_animations(with!(|c, v| c.set_animations(v)));
        tui.on_set_background(with!(|c, p| c.set_background(&p)));
        tui.on_set_background_opacity(with!(|c, v| c.set_background_opacity(v)));
        tui.on_set_animated(with!(|c, v| c.set_animated_background(v)));
        tui.on_toggle_nav(with!(|c, k| c.toggle_nav(&k)));
        app.global::<SettingsUi>().on_search_changed(with!(|c, t| c.settings_search(&t)));
        tui.on_set_motion(with!(|c, m| c.set_motion(m)));
        tui.on_set_text_scale(with!(|c, v| c.set_text_scale(v)));
        tui.on_set_performance_auto(with!(|c, on| c.set_performance_auto(on)));
        tui.on_toggle_section(with!(|c, i| c.toggle_section(i.max(0) as usize)));
        tui.on_move_section(with!(|c, i, d| c.move_section(i.max(0) as usize, d)));
        tui.on_import_theme(with!(|c, p| c.import_theme(&p)));
        tui.on_export_theme(with!(|c| c.export_theme()));
        tui.on_reset(with!(|c| c.reset_appearance()));
        tui.on_save_profile(with!(|c, n| c.save_ui_profile(&n)));
        tui.on_apply_profile(with!(|c, i| c.apply_ui_profile(i.max(0) as usize)));
        tui.on_delete_profile(with!(|c, i| c.delete_ui_profile(i.max(0) as usize)));

        app.global::<crate::StatsUi>().on_export(with!(|c, f| c.export_stats(&f)));
        app.global::<crate::StatsUi>().on_compare_changed(with!(|c| c.refresh_stats()));

        let fnui = app.global::<crate::FortniteUi>();
        fnui.on_refresh(with!(|c, force| c.fortnite_refresh(force)));
        fnui.on_mode_changed(with!(|c| c.fortnite_publish()));
        fnui.on_save_config(with!(|c, name, key, account| c.fortnite_save_config(&name, &key, account)));

        let sess = app.global::<crate::SessionsUi>();
        sess.on_filter_changed(with!(|c| c.refresh_sessions()));
        sess.on_select(with!(|c, id| c.session_select(id as i64)));
        sess.on_step(with!(|c, d| c.session_step(d)));
        sess.on_save_notes(with!(|c, id, notes| c.session_save_notes(id as i64, &notes)));

        let dl = app.global::<crate::DownloadsUi>();
        dl.on_set_paused(with!(|c, on| c.set_downloads_paused(on)));
        dl.on_set_limit(with!(|c, k| c.set_download_limit(k)));
        dl.on_set_concurrency(with!(|c, n| c.set_download_concurrency(n)));
        dl.on_cancel_minecraft(with!(|c| c.mc.borrow().cancel.store(true, Ordering::SeqCst)));

        let perf = app.global::<crate::PerfUi>();
        perf.on_reco_action(with!(|c, a| c.perf_reco_action(&a)));
        perf.on_set_history(with!(|c, on| c.set_perf_history(on)));
        perf.on_open_frame_log(with!(|c| c.perf_open_frame_log(false)));
        perf.on_open_latest_log(with!(|c| c.perf_open_frame_log(true)));
        perf.on_set_monitoring(with!(|c, key, on| c.set_monitoring_flag(&key, on)));
        perf.on_set_interval(with!(|c, kind, idx| c.set_monitoring_interval(&kind, idx)));
        perf.on_adjust_threshold(with!(|c, kind, delta| c.adjust_alert_threshold(&kind, delta)));
        perf.on_export_report(with!(|c| c.perf_export_report()));

        let aui = app.global::<crate::AssistUi>();
        aui.on_refresh(with!(|c| c.refresh_assistant()));
        aui.on_surprise(with!(|c| c.surprise()));


        let weak3 = weak.clone();
        app.window().on_close_requested(move || match weak3.upgrade() {
            Some(c) => c.on_close_requested(),
            None => slint::CloseRequestResponse::HideWindow,
        });
        self.wire_system(app);
        self.wire_frame(app);
        self.wire_hus(app);
        self.wire_shell(app);
        self.wire_home(app);
        self.wire_sound(app);
        self.wire_minecraft(app);
        self.wire_collections(app);
        self.wire_uninstall(app);
        self.gl3d_install(app);
    }

    // ------------------------------------------------------------------ rafraîchissements

    /// Vues dépendant de la bibliothèque. Les pages non affichées sont recalculées à leur
    /// ouverture (`on_page_shown`) : rien n'est calculé pour une page invisible.
    pub(crate) fn refresh_all(&self) {
        let page = self.app().map(|a| a.global::<Nav>().get_page());
        let mut sw = crate::perf::Stopwatch::new("vues");
        self.refresh_filters();
        sw.lap("filtres");
        self.refresh_library();
        sw.lap("bibliothèque");
        if page == Some(Page::Home) {
            self.refresh_home();
            sw.lap("accueil");
        }
        if page == Some(Page::Settings) {
            self.refresh_settings_ui();
        }
        self.refresh_detail();
        sw.finish();
    }

    pub(crate) fn read_query(&self, app: &AppWindow) -> halcyon_core::LibraryQuery {
        let lui = app.global::<LibraryUi>();
        // Index : 0 = toutes, puis les collections manuelles, puis les intelligentes.
        let collection = {
            let manual = self.collections.borrow().len();
            match (lui.get_collection() as usize).checked_sub(1) {
                Some(i) if i < manual => {
                    let id = self.collections.borrow()[i].id;
                    self.db().collection_members(id).ok()
                }
                Some(i) => self.smart_members(i - manual),
                None => None,
            }
        };
        let genre = (lui.get_genre() as usize).checked_sub(1).and_then(|i| self.genres.borrow().get(i).cloned());
        halcyon_core::LibraryQuery {
            text: lui.get_search().to_string(),
            source: match lui.get_source() {
                1 => SourceFilter::Only(GameSource::Steam),
                2 => SourceFilter::Only(GameSource::Epic),
                3 => SourceFilter::Only(GameSource::Emulated),
                4 => SourceFilter::Only(GameSource::Standalone),
                5 => SourceFilter::Only(GameSource::Minecraft),
                6 => SourceFilter::Only(GameSource::Gog),
                n if n > 6 => self.extra_sources.borrow().get(n as usize - 7).map(|s| SourceFilter::Only(*s)).unwrap_or(SourceFilter::All),
                _ => SourceFilter::All,
            },
            installed_only: lui.get_installed_only(),
            favorites_only: lui.get_favorites_only(),
            include_hidden: lui.get_show_hidden(),
            sort: SortKey::ALL.get(lui.get_sort() as usize).copied().unwrap_or_default(),
            genre,
            collection,
        }
    }

    pub(crate) fn refresh_library(&self) {
        let Some(app) = self.app() else { return };
        {
            let mut lib = self.lib.borrow_mut();
            lib.ctx.progress = self.progress.borrow().clone();
            lib.ctx.platform_names = crate::models::platform_full_names();
        }
        let query = self.read_query(&app);
        let warning = {
            let q = halcyon_core::SearchQuery::parse(&query.text);
            if q.errors.is_empty() {
                String::new()
            } else {
                tr!("Filtre non reconnu : {join} (exemples : statut:terminé, temps:>10h, succès:manquants)", join = q.errors.join(", "))
            }
        };
        app.global::<LibraryUi>().set_search_warning(warning.into());
        let (count, total) = {
            let mut lib = self.lib.borrow_mut();
            lib.query = query;
            lib.apply_query();
            (lib.filtered.len(), lib.games.iter().filter(|g| !g.hidden).count())
        };
        let lui = app.global::<LibraryUi>();
        lui.set_result_count(count as i32);
        lui.set_total(total as i32);
        self.grid.reset();
        self.list.reset();
        self.sync_selection();
    }

    /// Listes des filtres « collection » et « genre ».
    pub(crate) fn refresh_filters(&self) {
        let Some(app) = self.app() else { return };
        let mut genres: Vec<String> = {
            let lib = self.lib.borrow();
            let set: HashSet<String> = lib.games.iter().flat_map(|g| g.genres.iter().cloned()).collect();
            set.into_iter().collect()
        };
        genres.sort_by_key(|g| util::sort_key(g));
        let lui = app.global::<LibraryUi>();
        let mut glabels: Vec<SharedString> = vec![tr!("Tous les genres").into()];
        glabels.extend(genres.iter().map(|g| SharedString::from(g.as_str())));
        // Conserve le genre sélectionné si possible.
        let current = (lui.get_genre() as usize).checked_sub(1).and_then(|i| self.genres.borrow().get(i).cloned());
        let new_index = current.and_then(|c| genres.iter().position(|g| *g == c)).map(|i| i + 1).unwrap_or(0);
        *self.genres.borrow_mut() = genres;
        lui.set_genre_labels(ModelRc::new(VecModel::from(glabels)));
        lui.set_genre(new_index as i32);

        // Autres launchers : affichés dans l'index seulement s'ils ont des jeux.
        let extra: Vec<GameSource> = {
            let lib = self.lib.borrow();
            GameSource::LAUNCHERS.into_iter().filter(|s| lib.games.iter().any(|g| g.source == *s)).collect()
        };
        let selected = (lui.get_source() as usize).checked_sub(7).and_then(|i| self.extra_sources.borrow().get(i).copied());
        lui.set_extra_sources(ModelRc::new(VecModel::from(extra.iter().map(|s| SharedString::from(s.label())).collect::<Vec<_>>())));
        if lui.get_source() > 6 {
            lui.set_source(selected.and_then(|s| extra.iter().position(|e| *e == s)).map(|i| i as i32 + 7).unwrap_or(0));
        }
        *self.extra_sources.borrow_mut() = extra;

        let counts = self.smart_counts();
        let cols = self.collections.borrow();
        let mut clabels: Vec<SharedString> = vec![tr!("Toutes les collections").into()];
        clabels.extend(cols.iter().map(|c| SharedString::from(format!("{} ({})", c.name, c.count))));
        clabels.extend(
            self.smart.borrow().iter().zip(counts).map(|(s, n)| SharedString::from(format!("⚡ {} ({n})", halcyon_i18n::t(&s.name)))),
        );
        let n = clabels.len();
        lui.set_collection_labels(ModelRc::new(VecModel::from(clabels)));
        if lui.get_collection() as usize >= n {
            lui.set_collection(0);
        }
    }

    /// Reprend les collections de Steam sous le nom « Steam · <nom> » : créées, tenues à jour
    /// (mêmes jeux que dans Steam) et retirées quand elles disparaissent de Steam. Les autres
    /// collections ne sont jamais touchées.
    pub(crate) fn sync_steam_collections(&self) {
        const PREFIX: &str = "Steam · ";
        if !self.settings.borrow().steam_enabled {
            return;
        }
        let Some(root) = steam::SteamScanner::new(self.settings.borrow().steam_path.clone()).root() else { return };
        let Some(account) = self.local_steam_id().map(|id| u64::from(halcyon_integrations::steam_stats::account_id(id))) else { return };
        // Fichier absent ou illisible : rien n'est créé ni retiré.
        let Some(wanted) = steam::collections(&root, account) else { return };
        if wanted.is_empty() && !self.collections.borrow().iter().any(|c| c.name.starts_with(PREFIX)) {
            return;
        }
        let by_appid: HashMap<String, GameId> =
            self.lib.borrow().games.iter().filter(|g| g.source == GameSource::Steam).map(|g| (g.source_key.clone(), g.id)).collect();
        let db = self.db();
        let existing = db.collections().unwrap_or_default();
        for (name, apps) in &wanted {
            let full = format!("{PREFIX}{name}");
            let id = match existing.iter().find(|c| c.name.eq_ignore_ascii_case(&full)) {
                Some(c) => c.id,
                None => match db.create_collection(&full) {
                    Ok(id) => id,
                    Err(e) => {
                        log::warn!("collection Steam « {name} » : {e}");
                        continue;
                    }
                },
            };
            let want: HashSet<GameId> = apps.iter().filter_map(|a| by_appid.get(&a.to_string()).copied()).collect();
            let have = db.collection_members(id).unwrap_or_default();
            for g in want.difference(&have) {
                let _ = db.set_in_collection(id, *g, true);
            }
            for g in have.difference(&want) {
                let _ = db.set_in_collection(id, *g, false);
            }
        }
        for c in existing.iter().filter(|c| c.name.starts_with(PREFIX)) {
            if !wanted.iter().any(|(n, _)| c.name.eq_ignore_ascii_case(&format!("{PREFIX}{n}"))) {
                let _ = db.delete_collection(c.id);
            }
        }
        if !wanted.is_empty() {
            log::info!("Steam : {} collections reprises", wanted.len());
        }
    }

    pub(crate) fn reload_collections(&self) {
        let cols = self.db().collections().unwrap_or_default();
        *self.collections.borrow_mut() = cols;
    }

    /// « Steam · 12 h 30 de jeu · Joué hier · 12/40 succès »
    pub(crate) fn meta_line(&self, g: &Game, now: i64) -> String {
        let mut meta = vec![g.source.label().to_string()];
        if g.effective_playtime() > 0 {
            meta.push(tr!("{effective_playtime} de jeu", effective_playtime = util::format_playtime(g.effective_playtime())));
        }
        if let Some(t) = g.last_played {
            meta.push(tr!("Joué : {t}", t = util::format_relative_inline(t, now)));
        }
        if let Some(p) = self.progress.borrow().get(&g.id) {
            meta.push(trn!(p.total, "{unlocked}/{n} succès", "{unlocked}/{n} succès", unlocked = halcyon_i18n::number(p.unlocked as u64)));
        }
        meta.join("  ·  ")
    }

    pub(crate) fn refresh_detail(&self) {
        let (Some(app), Some(id)) = (self.app(), self.detail_id.get()) else { return };
        let game = { self.lib.borrow().get(id).cloned() };
        let Some(g) = game else { return };
        // Un seul verrou à la fois : les temporaires vivent jusqu'à la fin de l'instruction.
        let sessions = self.db().session_summary(id).unwrap_or((0, 0));
        let first_session = self.db().session_bounds(id).ok().flatten().map(|b| b.0);
        let tracking = Tracking { sessions, first_session };
        let mut detail = detail_for(&g, &self.images, tracking, now_unix());
        if g.source == GameSource::Emulated {
            detail.launch_mode = match self.emulator_for(&g) {
                Some((def, _)) => tr!("Émulateur : {name}", name = def.name),
                None => tr!("Aucun émulateur détecté pour cette plateforme"),
            }
            .into();
        }
        let dui = app.global::<DetailUi>();
        dui.set_game(detail);
        self.fortnite_detail(&g);

        self.publish_detail_shots(&g);
        // Fond d'ambiance (pas de bannière) et captures locales.
        if g.artwork.banner.is_none() {
            let amb = self.images.get(ImageKey { game: g.id, kind: Kind::Ambient }, g.artwork.cover.as_deref());
            dui.set_ambient(amb.unwrap_or_default());
        }
        self.load_detail_captures(&g);

        let member = self.db().game_collections(id).unwrap_or_default();
        let items: Vec<CollectionItem> = self
            .collections
            .borrow()
            .iter()
            .map(|c| CollectionItem { id: c.id as i32, name: c.name.as_str().into(), member: member.contains(&c.id), count: c.count as i32 })
            .collect();
        dui.set_collections(ModelRc::new(VecModel::from(items)));

        let (options, index) = self.emulator_options(&g);
        dui.set_emulator_options(ModelRc::new(VecModel::from(options)));
        dui.set_emulator_index(index as i32);
        self.refresh_detail_achievements(&g);
        self.refresh_tracking_ui(&g);
        self.refresh_profiles_ui(&g);
        self.refresh_requirements(&g);
    }

    /// Visuels de la fiche (captures distantes), republiés au fil des téléchargements.
    pub(crate) fn publish_detail_shots(&self, g: &Game) {
        let Some(app) = self.app() else { return };
        let dui = app.global::<DetailUi>();
        let online = self.settings.borrow().online_metadata;
        let shots: Vec<slint::Image> = g
            .screenshots
            .iter()
            .filter_map(|url| {
                let path = self.remote.ensure(url, online && self.net_allowed())?;
                self.images.get(ImageKey::remote(url, Kind::Shot), Some(&path))
            })
            .collect();
        dui.set_screenshots(ModelRc::new(VecModel::from(shots)));
        dui.set_slides(ModelRc::new(VecModel::from(self.banner_slides(g))));
    }

    /// Une image distante est arrivée sur la fiche : seules les listes d'images sont
    /// republiées (pas de requêtes ni de recalcul du reste de la page).
    pub(crate) fn refresh_detail_media(&self) {
        let Some(id) = self.detail_id.get() else { return };
        let game = { self.lib.borrow().get(id).cloned() };
        let Some(g) = game else { return };
        self.publish_detail_shots(&g);
        self.publish_detail_captures();
        self.refresh_detail_achievements(&g);
    }

    /// Met à jour toutes les vues d'un jeu modifié.
    pub(crate) fn game_changed(&self, id: GameId) {
        self.grid.game_changed(id);
        self.list.game_changed(id);
        self.strip_game_changed(id);
        let card = {
            let lib = self.lib.borrow();
            lib.get(id).map(|g| card_for(g, &self.images, now_unix()))
        };
        if let Some(card) = card {
            for shelf in &self.shelves {
                for i in 0..shelf.row_count() {
                    if shelf.row_data(i).is_some_and(|c| c.id == card.id) {
                        shelf.set_row_data(i, card.clone());
                    }
                }
            }
        }
        if self.hero_id.get() == Some(id) {
            let g = { self.lib.borrow().get(id).cloned() };
            if let (Some(app), Some(g)) = (self.app(), g) {
                app.global::<HomeUi>().set_hero(detail_for(&g, &self.images, Tracking::default(), now_unix()));
            }
        }
        if self.detail_id.get() == Some(id) {
            self.refresh_detail();
        }
        if self.bp.borrow().active {
            self.refresh_bp();
        }
    }

    // ------------------------------------------------------------------ événements interface

    pub(crate) fn on_query_changed(&self) {
        self.refresh_library();
        let sort = self.lib.borrow().query.sort;
        let changed = {
            let mut s = self.settings.borrow_mut();
            let changed = s.library_sort != sort.as_str();
            s.library_sort = sort.as_str().to_string();
            changed
        };
        if changed {
            self.save_settings();
        }
    }

    pub(crate) fn on_columns_changed(&self, n: i32) {
        let n = n.max(1) as usize;
        if self.lib.borrow().columns != n {
            self.lib.borrow_mut().columns = n;
            self.grid.reset();
        }
    }

    pub(crate) fn on_image_loaded(&self, key: ImageKey, result: LoadResult) {
        if self.images.complete(key, result) {
            self.gl3d_redraw();
            match key.kind {
                Kind::Cover => self.game_changed(key.game),
                Kind::Banner | Kind::Logo => {
                    // Logo ou bannière d'une collection (clé dérivée du chemin).
                    if key.game >= (1 << 60) {
                        self.collection_image_loaded();
                    }
                    if self.detail_id.get() == Some(key.game) {
                        self.refresh_detail();
                    }
                    if self.hero_id.get() == Some(key.game) || self.bp.borrow().active {
                        self.game_changed(key.game);
                    }
                }
                Kind::Icon | Kind::Shot | Kind::Slide => self.refresh_remote_views(),
                Kind::CoverLarge | Kind::Spine => {
                    if self.bp.borrow().active {
                        self.refresh_bp();
                    }
                }
                Kind::Ambient => {
                    if self.bp.borrow().active {
                        self.refresh_bp();
                    }
                    self.strip_game_changed(key.game);
                    if self.detail_id.get() == Some(key.game) {
                        self.refresh_detail();
                    }
                }
            }
        }
    }

    pub(crate) fn on_page_shown(&self, page: Page) {
        // Mesures en direct : uniquement tant que le Performance Center est affiché.
        if page != Page::Performance {
            self.perf_close();
        }
        if page != Page::Downloads {
            self.downloads_close();
        }
        match page {
            Page::Downloads => self.downloads_open(),
            Page::Performance => self.perf_open(),
            Page::Achievements => self.refresh_ach_page(),
            Page::Emulators => self.refresh_emulators_ui(),
            Page::Settings => {
                self.refresh_settings_ui();
                self.refresh_system_ui();
                self.refresh_language_ui();
            }
            Page::Home => self.refresh_home(),
            Page::Stats => self.refresh_stats(),
            Page::Sessions => self.refresh_sessions(),
            Page::Journal => self.refresh_journal(),
            Page::Recap => self.refresh_recap(),
            Page::Storage => self.refresh_storage(),
            Page::Collections => self.refresh_collections_page(),
            Page::Updates => self.refresh_updates(),
            Page::Saves => self.refresh_saves_page(),
            Page::Appearance => self.refresh_appearance_ui(),
            Page::Assistant => self.refresh_assistant(),
            Page::Minecraft => self.mc_open(),
            _ => {}
        }
    }

    pub(crate) fn on_remote_ready(&self, url: String, ok: bool) {
        self.remote.finished(&url);
        if ok {
            self.refresh_remote_views();
        }
    }

    /// Vues contenant des images distantes (icônes de succès, captures).
    pub(crate) fn refresh_remote_views(&self) {
        if let Some(app) = self.app() {
            match app.global::<Nav>().get_page() {
                Page::Game => self.refresh_detail_media(),
                Page::Achievements => self.refresh_ach_page(),
                Page::Home => self.publish_captures(),
                _ => {}
            }
        }
        if self.bp.borrow().active {
            self.refresh_bp();
        }
    }

    // ------------------------------------------------------------------ actions sur les jeux

    pub(crate) fn open_game(&self, id: GameId) {
        self.sound(halcyon_audio::Cue::GameOpen);
        self.push_game_history(id);
        self.show_game(id);
    }

    /// Affiche une fiche sans toucher à l'historique (précédent / suivant).
    pub(crate) fn show_game(&self, id: GameId) {
        let Some(app) = self.app() else { return };
        self.detail_id.set(Some(id));
        app.global::<DetailUi>().set_tab(0);
        app.global::<DetailUi>().set_show_hidden_ach(false);
        app.global::<DetailUi>().set_editing_open(false);
        app.global::<DetailUi>().set_profile_notes(ModelRc::default());
        app.global::<DetailUi>().set_save_diff_title("".into());
        app.global::<DetailUi>().set_save_diff(ModelRc::default());
        self.refresh_detail();
        self.refresh_game_tools();
        self.refresh_game_news(id);
        let nav = app.global::<Nav>();
        if nav.get_page() != Page::Game {
            nav.set_page(Page::Game);
        }
    }

    pub(crate) fn mark_played(&self, id: GameId, at: i64) {
        if let Some(g) = self.lib.borrow_mut().get_mut(id) {
            g.last_played = Some(at);
            g.play_count += 1;
        }
        self.game_changed(id);
        self.refresh_home();
    }

    pub(crate) fn minimize_if_enabled(&self) {
        if self.settings.borrow().minimize_on_launch {
            if let Some(app) = self.app() {
                app.window().set_minimized(true);
            }
        }
    }

    pub(crate) fn toggle_favorite(&self, id: GameId) {
        let Some(fav) = self.lib.borrow().get(id).map(|g| !g.favorite) else { return };
        if let Err(e) = self.db().set_favorite(id, fav) {
            self.toast(tr!("Erreur : {e}", e = e), true);
            return;
        }
        if let Some(g) = self.lib.borrow_mut().get_mut(id) {
            g.favorite = fav;
        }
        self.sound(if fav { halcyon_audio::Cue::Favorite } else { halcyon_audio::Cue::Setting });
        if self.lib.borrow().query.favorites_only {
            self.refresh_library();
        } else {
            self.game_changed(id);
        }
        self.refresh_home();
    }

    pub(crate) fn toggle_hidden(&self, id: GameId) {
        let Some((hidden, name)) = self.lib.borrow().get(id).map(|g| (!g.hidden, g.name.clone())) else { return };
        if let Err(e) = self.db().set_hidden(id, hidden) {
            self.toast(tr!("Erreur : {e}", e = e), true);
            return;
        }
        if let Some(g) = self.lib.borrow_mut().get_mut(id) {
            g.hidden = hidden;
        }
        self.refresh_library();
        self.refresh_home();
        self.refresh_detail();
        self.toast(
            if hidden {
                tr!("« {name} » est masqué (filtre « Masqués » pour le retrouver)", name = name)
            } else {
                tr!("« {name} » est de nouveau visible", name = name)
            },
            false,
        );
    }

    pub(crate) fn open_folder(&self, path: &str) {
        let path = Path::new(path);
        if path.as_os_str().is_empty() {
            self.toast(tr!("Aucun dossier associé"), true);
            return;
        }
        if !path.exists() {
            if let Err(e) = std::fs::create_dir_all(path) {
                self.toast(tr!("Ce dossier n'existe pas : {e}", e = e), true);
                return;
            }
        }
        if let Err(e) = launcher::open_path(path) {
            self.toast(tr!("Ouverture impossible : {e}", e = e), true);
        }
    }

    pub(crate) fn open_url(&self, url: &str) {
        if !url.starts_with("https://") {
            return;
        }
        if let Err(e) = launcher::open_uri(url) {
            self.toast(tr!("Ouverture impossible : {e}", e = e), true);
        }
    }

    pub(crate) fn replace_game(&self, game: Game) {
        self.lib.borrow_mut().upsert(game);
        self.refresh_filters();
        self.refresh_library();
        self.refresh_home();
        self.refresh_detail();
    }

    pub(crate) fn save_launch(&self, id: GameId, name: &str, exe: &str, args: &str, wd: &str) {
        let Some(current) = self.lib.borrow().get(id).cloned() else { return };
        let opt = |s: &str| Some(PathBuf::from(s.trim())).filter(|p| !p.as_os_str().is_empty());
        // Jeux émulés : seul le nom est modifiable ici (le lancement dépend de l'émulateur).
        let update = if current.source == GameSource::Emulated {
            LaunchSettingsUpdate {
                name: name.to_string(),
                executable: current.executable.clone(),
                arguments: current.arguments.clone(),
                working_dir: current.working_dir.clone(),
            }
        } else {
            LaunchSettingsUpdate { name: name.to_string(), executable: opt(exe), arguments: args.to_string(), working_dir: opt(wd) }
        };
        if current.source != GameSource::Emulated {
            if let Some(exe) = &update.executable {
                if !exe.is_file() {
                    self.toast(tr!("Exécutable introuvable : {exe}", exe = exe.display()), true);
                    return;
                }
            }
            if let Some(wd) = &update.working_dir {
                if !wd.is_dir() {
                    self.toast(tr!("Répertoire introuvable : {wd}", wd = wd.display()), true);
                    return;
                }
            }
        }
        let result = self.db().update_launch_settings(id, &update);
        match result {
            Ok(game) => {
                self.replace_game(game);
                self.toast(tr!("Paramètres enregistrés"), false);
            }
            Err(e) => self.toast(tr!("Enregistrement impossible : {e}", e = e), true),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_metadata(
        &self,
        id: GameId,
        description: &str,
        developer: &str,
        publisher: &str,
        release: &str,
        genres: &str,
        tags: &str,
    ) {
        let list = |s: &str| -> Vec<String> { s.split([',', ';']).map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect() };
        let genres = list(genres);
        let update = MetadataUpdate {
            description: description.to_string(),
            developer: developer.to_string(),
            publisher: publisher.to_string(),
            release_date: release.to_string(),
            genres,
            tags: list(tags),
        };
        let result = self.db().update_metadata(id, &update);
        match result {
            Ok(game) => {
                self.replace_game(game);
                self.toast(tr!("Métadonnées enregistrées"), false);
            }
            Err(e) => self.toast(tr!("Enregistrement impossible : {e}", e = e), true),
        }
    }

    /// Copie une image choisie par l'utilisateur dans les données de Halcyon.
    pub(crate) fn set_custom_artwork(&self, id: GameId, kind: &str, path: &str) {
        let src = PathBuf::from(path.trim().trim_matches('"'));
        let kind = match kind {
            "cover" => ArtworkKind::Cover,
            "banner" => ArtworkKind::Banner,
            _ => return,
        };
        if image::ImageReader::open(&src).and_then(|r| r.with_guessed_format()).map(|r| r.format().is_none()).unwrap_or(true) {
            self.toast(tr!("Image illisible : {src}", src = src.display()), true);
            return;
        }
        let dir = self.paths.data_dir.join("custom-artwork");
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "img".into());
        let dest = dir.join(format!("{id}-{}-{}.{ext}", if kind == ArtworkKind::Cover { "cover" } else { "banner" }, now_unix()));
        let result = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&src, &dest));
        if let Err(e) = result {
            self.toast(tr!("Copie impossible : {e}", e = e), true);
            return;
        }
        if let Err(e) = self.db().set_artwork(id, kind, Some(&dest), true) {
            self.toast(tr!("Enregistrement impossible : {e}", e = e), true);
            return;
        }
        if let Some(g) = self.lib.borrow_mut().get_mut(id) {
            match kind {
                ArtworkKind::Cover => g.artwork.cover = Some(dest),
                _ => g.artwork.banner = Some(dest),
            }
        }
        self.images.invalidate(id);
        self.gl3d_forget(id);
        self.game_changed(id);
        self.toast(tr!("Visuel mis à jour"), false);
    }

    pub(crate) fn remove_game(&self, id: GameId) {
        let result = self.db().remove_manual_game(id);
        match result {
            Ok(()) => {
                self.lib.borrow_mut().remove(id);
                self.history.borrow_mut().forget_game(id);
                self.images.invalidate(id);
                self.detail_id.set(None);
                if let Some(app) = self.app() {
                    app.global::<Nav>().invoke_back();
                }
                self.refresh_library();
                self.refresh_home();
                self.toast(tr!("Jeu retiré de la bibliothèque"), false);
            }
            Err(e) => self.toast(e.to_string(), true),
        }
    }

    pub(crate) fn add_manual_game(&self, name: &str, exe: &str, args: &str, wd: &str) -> bool {
        let exe_path = PathBuf::from(exe.trim().trim_matches('"'));
        if !exe_path.is_file() {
            self.toast(tr!("Fichier introuvable : {exe_path}", exe_path = exe_path.display()), true);
            return false;
        }
        let wd = Some(PathBuf::from(wd.trim())).filter(|p| !p.as_os_str().is_empty());
        if let Some(wd) = &wd {
            if !wd.is_dir() {
                self.toast(tr!("Répertoire introuvable : {wd}", wd = wd.display()), true);
                return false;
            }
        }
        let input = ManualGameInput { name: name.to_string(), executable: exe_path, arguments: args.to_string(), working_dir: wd };
        let result = self.db().add_manual(&input);
        match result {
            Ok(game) => {
                let msg = tr!("« {name} » a été ajouté", name = game.name);
                self.lib.borrow_mut().upsert(game);
                self.refresh_library();
                self.refresh_home();
                self.toast(msg, false);
                true
            }
            Err(e) => {
                self.toast(e.to_string(), true);
                false
            }
        }
    }

    pub(crate) fn toggle_collection(&self, game: GameId, collection: i64) {
        let member = self.db().game_collections(game).map(|s| s.contains(&collection)).unwrap_or(false);
        if let Err(e) = self.db().set_in_collection(collection, game, !member) {
            self.toast(tr!("Erreur : {e}", e = e), true);
            return;
        }
        self.sound(if member { halcyon_audio::Cue::Setting } else { halcyon_audio::Cue::Collection });
        self.reload_collections();
        self.refresh_filters();
        self.refresh_library();
        self.refresh_detail();
    }

    pub(crate) fn create_collection(&self, game: GameId, name: &str) {
        let result = {
            let db = self.db();
            db.create_collection(name).and_then(|c| db.set_in_collection(c, game, true))
        };
        match result {
            Ok(()) => {
                self.reload_collections();
                self.refresh_filters();
                self.refresh_detail();
                self.sound(halcyon_audio::Cue::Collection);
                self.toast(tr!("Ajouté à la collection « {name} »", name = name.trim()), false);
            }
            Err(e) => self.toast(e.to_string(), true),
        }
    }

}
