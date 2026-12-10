//! Statistiques Fortnite dans la fiche du jeu (1.5.1), par fortnite-api.com.
//!
//! - Une requête au plus toutes les 10 minutes par période (cache en mémoire) ; le bouton
//!   *Actualiser* force une nouvelle lecture, au plus une fois par minute.
//! - Fil de fond, résultat publié sur le fil de l'interface : rien ne bloque la fiche.
//! - Aucun chiffre sans réponse du service : profil privé, clé refusée ou compte introuvable
//!   sont expliqués à la place.

use crate::controller::{post, Controller};
use crate::{FnTile, FortniteUi};
use halcyon_core::util::search_key;
use halcyon_core::{Game, GameSource};
use halcyon_integrations::artwork::Downloader;
use halcyon_integrations::fortnite::{self, AccountType, Error, Mode, ModeStats, Stats, Window};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::time::{Duration, Instant};

/// Durée de validité d'une lecture.
const FRESH: Duration = Duration::from_secs(600);
/// Délai minimal entre deux actualisations demandées à la main.
const MANUAL_GAP: Duration = Duration::from_secs(60);

/// Une lecture : instant (fraîcheur), date Unix (affichage), résultat.
type Reading = (Instant, i64, Result<Stats, Error>);

#[derive(Default)]
pub(crate) struct FortniteState {
    /// Dernière réponse par période (0 : depuis toujours, 1 : saison).
    cache: [Option<Reading>; 2],
    /// Requête en cours (période).
    pending: Option<usize>,
    /// Identité de la configuration ayant produit le cache (pseudo, plateforme).
    owner: String,
}

/// La fiche est-elle celle de Fortnite ? (Epic : `AppName` « Fortnite » ; sinon le nom.)
pub(crate) fn is_fortnite(g: &Game) -> bool {
    is_fortnite_parts(g.source, &g.source_key, &g.name)
}

fn is_fortnite_parts(source: GameSource, key: &str, name: &str) -> bool {
    (source == GameSource::Epic && key.eq_ignore_ascii_case("fortnite")) || search_key(name) == "fortnite"
}

fn mode_label(m: Mode) -> String {
    match m {
        Mode::Overall => tr!("Tous les modes"),
        Mode::Solo => tr!("Solo"),
        Mode::Duo => tr!("Duo"),
        Mode::Trio => tr!("Trio"),
        Mode::Squad => tr!("Escouade"),
        Mode::Ltm => tr!("Modes temporaires"),
    }
}

fn int(v: u64) -> String {
    halcyon_i18n::number(v)
}

fn tiles(s: &ModeStats) -> Vec<FnTile> {
    let tile = |value: String, label: String| FnTile { value: value.into(), label: label.into() };
    vec![
        tile(int(s.wins), tr!("victoires (top 1)")),
        tile(int(s.kills), tr!("éliminations")),
        tile(int(s.matches), tr!("parties")),
        tile(halcyon_i18n::decimal(s.kd, 2), tr!("ratio éliminations / morts")),
        tile(tr!("{v} %", v = halcyon_i18n::decimal(s.win_rate, 1)), tr!("de victoires")),
        tile(halcyon_core::util::format_playtime(s.minutes_played * 60), tr!("de jeu")),
    ]
}

fn places(s: &ModeStats) -> Vec<FnTile> {
    let mut out = Vec::new();
    for (label, v) in [("Top 3", s.top3), ("Top 5", s.top5), ("Top 6", s.top6), ("Top 10", s.top10), ("Top 12", s.top12), ("Top 25", s.top25)] {
        if let Some(v) = v {
            out.push(FnTile { value: int(v).into(), label: label.into() });
        }
    }
    out.push(FnTile { value: halcyon_i18n::decimal(s.kills_per_match, 2).into(), label: tr!("éliminations par partie").into() });
    out
}

fn error_text(e: &Error) -> String {
    match e {
        Error::InvalidKey => tr!("fortnite-api.com refuse la clé d'API : vérifiez-la (Compte…). Une clé se crée gratuitement sur dash.fortnite-api.com."),
        Error::Private => tr!("Vos statistiques sont privées. Dans Fortnite : Paramètres › Compte et confidentialité › Statistiques de jeu publiques, puis Actualiser."),
        Error::NotFound => tr!("Aucun compte de ce nom sur cette plateforme : vérifiez le pseudo Epic (Compte…)."),
        Error::NoStats => tr!("Aucune statistique pour cette période."),
        Error::RateLimited => tr!("fortnite-api.com limite les requêtes : réessayez dans une minute."),
        Error::Network(e) => tr!("Connexion à fortnite-api.com impossible : {e}", e = e),
        Error::Other(e) => tr!("fortnite-api.com : {e}", e = e),
    }
}

impl Controller {
    /// Fiche ouverte : affiche ou masque la rubrique, puis lit les statistiques si besoin.
    pub(crate) fn fortnite_detail(&self, g: &Game) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<FortniteUi>();
        let visible = is_fortnite(g);
        ui.set_visible(visible);
        if !visible {
            return;
        }
        {
            let s = self.settings.borrow();
            ui.set_name(s.fortnite_name.as_str().into());
            ui.set_key(s.fortnite_api_key.as_str().into());
            ui.set_account_idx(match AccountType::from_key(&s.fortnite_account) {
                AccountType::Epic => 0,
                AccountType::Psn => 1,
                AccountType::Xbl => 2,
            });
            ui.set_configured(!s.fortnite_name.trim().is_empty() && !s.fortnite_api_key.trim().is_empty());
        }
        self.fortnite_refresh(false);
    }

    /// Lit la période choisie dans la fiche (cache de 10 min, sauf `force`), puis publie.
    pub(crate) fn fortnite_refresh(&self, force: bool) {
        let Some(app) = self.app() else { return };
        let w = app.global::<FortniteUi>().get_window_idx().clamp(0, 1) as usize;
        self.fortnite_fetch(w, force);
    }

    /// Temps de jeu de Fortnite repris des statistiques (depuis toujours) : au démarrage, au
    /// retour de la connexion et après une partie. Sans effet si rien n'est configuré.
    pub(crate) fn fortnite_sync(&self, force: bool) {
        let configured = {
            let s = self.settings.borrow();
            !s.fortnite_name.trim().is_empty() && !s.fortnite_api_key.trim().is_empty()
        };
        if configured && self.fortnite_game().is_some() {
            self.fortnite_fetch(0, force);
        }
    }

    /// Jeu Fortnite de la bibliothèque (le premier reconnu).
    fn fortnite_game(&self) -> Option<halcyon_core::GameId> {
        self.fortnite_games().into_iter().next()
    }

    /// Toutes les entrées Fortnite (launcher Epic, Heroic, ajout manuel… : une même
    /// bibliothèque peut en compter plusieurs, surtout après un changement de système).
    fn fortnite_games(&self) -> Vec<halcyon_core::GameId> {
        self.lib.borrow().games.iter().filter(|g| is_fortnite(g)).map(|g| g.id).collect()
    }

    /// Lit une période (0 : depuis toujours, 1 : saison) si le cache est périmé ou si `force`.
    fn fortnite_fetch(&self, w: usize, force: bool) {
        let app = self.app();
        let ui = app.as_ref().map(|a| a.global::<FortniteUi>());
        let (name, key, account) = {
            let s = self.settings.borrow();
            (s.fortnite_name.trim().to_string(), s.fortnite_api_key.trim().to_string(), AccountType::from_key(&s.fortnite_account))
        };
        if name.is_empty() || key.is_empty() {
            if let Some(ui) = &ui {
                ui.set_configured(false);
            }
            return;
        }
        let owner = format!("{}|{}", name.to_lowercase(), account.key());
        {
            let mut st = self.fortnite.borrow_mut();
            if st.owner != owner {
                *st = FortniteState { owner, ..Default::default() };
            }
            let age = st.cache[w].as_ref().map(|(t, _, _)| t.elapsed());
            let fresh = age.is_some_and(|a| a < FRESH);
            let too_soon = age.is_some_and(|a| a < MANUAL_GAP);
            if (fresh && !force) || (force && too_soon) || st.pending == Some(w) {
                drop(st);
                self.fortnite_publish();
                return;
            }
            st.pending = Some(w);
        }
        if !self.net_allowed() {
            self.fortnite.borrow_mut().pending = None;
            self.fortnite_publish();
            if let Some(ui) = &ui {
                if self.fortnite.borrow().cache[w].is_none() {
                    ui.set_message(tr!("Hors ligne : les statistiques Fortnite seront lues au retour de la connexion.").into());
                }
            }
            return;
        }
        if let Some(ui) = &ui {
            ui.set_loading(true);
        }
        let window = if w == 1 { Window::Season } else { Window::Lifetime };
        std::thread::Builder::new()
            .name("fortnite-stats".into())
            .spawn(move || {
                let r = fortnite::fetch(&Downloader::new(), &key, &name, account, window);
                if let Err(e) = &r {
                    log::info!("statistiques Fortnite : {e:?}");
                }
                post(move |c| {
                    {
                        let mut st = c.fortnite.borrow_mut();
                        st.pending = None;
                        st.cache[w] = Some((Instant::now(), halcyon_storage::now_unix(), r));
                    }
                    c.fortnite_publish();
                });
            })
            .ok();
    }

    /// Le temps de jeu « depuis toujours » du service devient celui de Fortnite, pour chaque
    /// entrée Fortnite de la bibliothèque.
    fn fortnite_apply_playtime(&self, s: &Stats) {
        let Some(overall) = s.mode(Mode::Overall) else { return };
        let secs = overall.minutes_played * 60;
        if secs == 0 {
            return;
        }
        let last = overall.last_modified.as_deref().and_then(halcyon_core::util::parse_datetime);
        for id in self.fortnite_games() {
            let current = self.lib.borrow().get(id).map(|g| (g.playtime_secs, g.playtime_platform_secs, g.playtime_manual_secs));
            let Some((local, platform, manual)) = current else { continue };
            if manual.is_some() {
                log::info!("temps de jeu Fortnite (jeu {id}) : correction manuelle conservée, temps du compte {secs} s");
            }
            if (local, platform) == (secs, Some(secs)) {
                continue;
            }
            if let Err(e) = self.db().set_service_playtime(id, secs, last) {
                log::error!("temps de jeu Fortnite (jeu {id}) : {e}");
                continue;
            }
            if let Some(g) = self.lib.borrow_mut().get_mut(id) {
                g.playtime_secs = secs;
                g.playtime_platform_secs = Some(secs);
                if let Some(t) = last {
                    g.last_played = Some(g.last_played.map_or(t, |l| l.max(t)));
                }
            }
            log::info!("temps de jeu Fortnite (jeu {id}) repris de fortnite-api.com : {secs} s");
            self.game_changed(id);
        }
    }

    /// Publie la période et le mode choisis à partir du cache.
    pub(crate) fn fortnite_publish(&self) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<FortniteUi>();
        let w = ui.get_window_idx().clamp(0, 1) as usize;
        let st = self.fortnite.borrow();
        ui.set_loading(st.pending.is_some());
        let Some((_, at, result)) = &st.cache[w] else {
            ui.set_has_data(false);
            ui.set_message(SharedString::new());
            return;
        };
        match result {
            Err(e) => {
                ui.set_has_data(false);
                ui.set_message(error_text(e).into());
            }
            Ok(s) => {
                if w == 0 {
                    // Lecture faite avant que la bibliothèque soit prête, ou nouvelle entrée
                    // Fortnite depuis : le temps de jeu suit toujours le compte.
                    let stats = s.clone();
                    post(move |c| c.fortnite_apply_playtime(&stats));
                }
                ui.set_message(SharedString::new());
                ui.set_has_data(true);
                let labels: Vec<SharedString> = s.modes.iter().map(|(m, _)| mode_label(*m).into()).collect();
                let idx = (ui.get_mode_idx().max(0) as usize).min(s.modes.len().saturating_sub(1));
                ui.set_mode_idx(idx as i32);
                ui.set_modes(ModelRc::new(VecModel::from(labels)));
                if let Some((_, m)) = s.modes.get(idx) {
                    ui.set_tiles(ModelRc::new(VecModel::from(tiles(m))));
                    ui.set_places(ModelRc::new(VecModel::from(places(m))));
                }
                ui.set_account(s.account_name.as_str().into());
                let clock = crate::ctl_tracking::date_time(*at);
                ui.set_info(
                    match s.battle_pass_level {
                        Some(l) => tr!("passe de combat niveau {level} · lu le {date} · données fortnite-api.com", level = l, date = clock),
                        None => tr!("lu le {date} · données fortnite-api.com", date = clock),
                    }
                    .into(),
                );
            }
        }
    }

    pub(crate) fn fortnite_save_config(&self, name: &str, key: &str, account: i32) {
        {
            let mut s = self.settings.borrow_mut();
            s.fortnite_name = name.trim().to_string();
            s.fortnite_api_key = key.trim().to_string();
            s.fortnite_account = match account {
                1 => AccountType::Psn,
                2 => AccountType::Xbl,
                _ => AccountType::Epic,
            }
            .key()
            .to_string();
        }
        self.save_settings();
        halcyon_storage::audit::event("fortnite_config", &format!("compte {}", name.trim()));
        if let Some(app) = self.app() {
            let ui = app.global::<FortniteUi>();
            ui.set_configured(true);
            ui.set_name(name.trim().into());
            ui.set_key(key.trim().into());
            ui.set_account_idx(account.clamp(0, 2));
        }
        *self.fortnite.borrow_mut() = FortniteState::default();
        self.fortnite_refresh(false);
        // Le temps de jeu suit le compte : relu même si la fiche affiche la saison.
        self.fortnite_sync(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_fortnite() {
        assert!(is_fortnite_parts(GameSource::Epic, "Fortnite", "Fortnite"));
        assert!(is_fortnite_parts(GameSource::Manual, "x", "FORTNITE"));
        assert!(is_fortnite_parts(GameSource::Epic, "fortnite", "Fortnite®"));
        assert!(!is_fortnite_parts(GameSource::Steam, "123", "Fortnite Festival Remix"));
    }

    #[test]
    fn places_only_for_known_ranks() {
        let s = ModeStats { top10: Some(4), top25: Some(9), kills_per_match: 2.5, ..Default::default() };
        let p = places(&s);
        assert_eq!(p.iter().map(|t| t.label.to_string()).collect::<Vec<_>>(), vec!["Top 10", "Top 25", "éliminations par partie"]);
    }
}
