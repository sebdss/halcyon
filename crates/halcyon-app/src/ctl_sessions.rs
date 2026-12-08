//! Sessions de jeu (1.5) : historique filtrable, bilan de chaque partie, notes.
//!
//! Lecture seule de la base (une requête par rafraîchissement, 500 sessions au plus) ; le
//! bilan compare les mesures de la partie à la moyenne des parties précédentes du même jeu,
//! seulement pour les mesures présentes des deux côtés (`halcyon_core::session::figures`).

use crate::controller::Controller;
use crate::ctl_tracking::date_time;
use crate::models::card_for;
use crate::{SessionFigure, SessionItem, SessionsUi};
use halcyon_core::session::{figures, Metric, PerfFigures};
use halcyon_core::util::{self, search_key};
use halcyon_integrations::sysmon::fmt_mb;
use halcyon_storage::{now_unix, GameSession, PerfSession, SessionFilter};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

const DAY: i64 = 86_400;
const LIMIT: usize = 500;
/// Parties de référence pour « d'habitude ».
const REFERENCE: usize = 20;

fn perf_figures(p: &PerfSession) -> PerfFigures {
    PerfFigures {
        fps_avg: p.fps_avg,
        fps_low1: p.fps_low1,
        cpu_avg: (p.samples > 0).then_some(p.cpu_avg),
        gpu_avg: p.gpu_avg,
        cpu_temp_max: p.cpu_temp_max,
        gpu_temp_max: p.gpu_temp_max,
    }
}

fn metric_label(m: Metric) -> String {
    match m {
        Metric::FpsAvg => tr!("Images par seconde (moyenne)"),
        Metric::FpsLow1 => tr!("1 % low"),
        Metric::CpuAvg => tr!("Processeur (charge moyenne)"),
        Metric::GpuAvg => tr!("Carte graphique (charge moyenne)"),
        Metric::CpuTempMax => tr!("Température du processeur (max)"),
        Metric::GpuTempMax => tr!("Température de la carte graphique (max)"),
    }
}

fn metric_value(m: Metric, v: f32) -> String {
    let n = halcyon_i18n::number(v.round().max(0.0) as u64);
    match m {
        Metric::FpsAvg | Metric::FpsLow1 => tr!("{v} i/s", v = n),
        Metric::CpuAvg | Metric::GpuAvg => tr!("{v} %", v = n),
        Metric::CpuTempMax | Metric::GpuTempMax => tr!("{v} °C", v = n),
    }
}

/// Écart affiché et ton : en dessous de 3 %, l'écart est jugé non significatif.
fn delta(m: Metric, d: Option<f32>) -> (String, i32) {
    let Some(d) = d else { return (String::new(), 0) };
    if d.abs() < 3.0 {
        return (tr!("comme d'habitude"), 0);
    }
    let pct = halcyon_i18n::number(d.abs().round() as u64);
    let text = if d > 0.0 { tr!("+{v} % que d'habitude", v = pct) } else { tr!("−{v} % que d'habitude", v = pct) };
    let better = (d > 0.0) == m.higher_is_better();
    (text, if better { 1 } else { -1 })
}

fn bytes(b: u64) -> String {
    if b < 1024 * 1024 {
        tr!("{v} Ko", v = halcyon_i18n::number(b / 1024))
    } else {
        fmt_mb(b / (1024 * 1024))
    }
}

/// Voisin de `current` dans `ids` (bornes respectées) ; sans sélection, le premier.
fn neighbour(ids: &[i32], current: Option<i32>, delta: i32) -> Option<i32> {
    let Some(cur) = current.and_then(|c| ids.iter().position(|&i| i == c)) else { return ids.first().copied() };
    let next = (cur as i64 + delta as i64).clamp(0, ids.len() as i64 - 1) as usize;
    (next != cur).then(|| ids[next])
}

impl Controller {
    pub(crate) fn refresh_sessions(&self) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<SessionsUi>();
        let now = now_unix();
        let since = match ui.get_period() {
            0 => Some(now - 7 * DAY),
            1 => Some(now - 30 * DAY),
            2 => Some(now - 365 * DAY),
            _ => None,
        };
        let search = search_key(&ui.get_search());
        let (all_empty, mut sessions) = {
            let db = self.db();
            let any = db.last_game_session().ok().flatten().is_none();
            (any, db.game_sessions(&SessionFilter { since, limit: LIMIT, ..Default::default() }).unwrap_or_default())
        };
        if !search.is_empty() {
            sessions.retain(|s| search_key(&s.game_name).contains(&search));
        }
        let total: u64 = sessions.iter().map(|s| s.duration_secs).sum();
        ui.set_empty(all_empty);
        ui.set_summary(
            trn!(sessions.len(), "{n} session · {total}", "{n} sessions · {total}", total = util::format_playtime(total)).into(),
        );
        let items: Vec<SessionItem> = sessions
            .iter()
            .map(|s| SessionItem {
                id: s.id as i32,
                game_id: s.game_id as i32,
                game: s.game_name.as_str().into(),
                date: date_time(s.started_at).into(),
                duration: util::format_playtime(s.duration_secs).into(),
                measured: s.perf.is_some(),
                has_notes: !s.notes.is_empty(),
            })
            .collect();
        ui.set_items(ModelRc::new(VecModel::from(items)));
        // Sélection conservée si elle reste visible, sinon la session la plus récente.
        let keep = ui.get_has_selection() && sessions.iter().any(|s| s.id == ui.get_sel_id() as i64);
        match (keep, sessions.first()) {
            (true, _) => self.session_select(ui.get_sel_id() as i64),
            (false, Some(first)) => self.show_session(first),
            (false, None) => ui.set_has_selection(false),
        }
    }

    /// Session voisine dans la liste affichée (flèches, manette).
    pub(crate) fn session_step(&self, delta: i32) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<SessionsUi>();
        let ids: Vec<i32> = ui.get_items().iter().map(|s| s.id).collect();
        if let Some(id) = neighbour(&ids, ui.get_has_selection().then(|| ui.get_sel_id()), delta) {
            self.sound(halcyon_audio::Cue::Select);
            self.session_select(id as i64);
        }
    }

    pub(crate) fn session_select(&self, id: i64) {
        let s = self.db().game_session(id).ok().flatten();
        match s {
            Some(s) => self.show_session(&s),
            None => {
                if let Some(app) = self.app() {
                    app.global::<SessionsUi>().set_has_selection(false);
                }
            }
        }
    }

    fn show_session(&self, s: &GameSession) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<SessionsUi>();
        ui.set_has_selection(true);
        ui.set_sel_id(s.id as i32);
        ui.set_sel_game_id(s.game_id as i32);
        ui.set_sel_game(s.game_name.as_str().into());
        ui.set_sel_date(date_time(s.started_at).into());
        ui.set_sel_duration(util::format_playtime(s.duration_secs).into());
        ui.set_sel_notes(s.notes.as_str().into());
        if let Some(g) = self.lib.borrow().get(s.game_id) {
            ui.set_sel_card(card_for(g, &self.images, now_unix()));
        }

        let mut rows: Vec<SessionFigure> = Vec::new();
        if let Some(p) = &s.perf {
            let previous: Vec<PerfFigures> = self
                .db()
                .perf_sessions(Some(s.game_id), REFERENCE + 1)
                .unwrap_or_default()
                .iter()
                .filter(|o| o.started_at < p.started_at)
                .take(REFERENCE)
                .map(perf_figures)
                .collect();
            for f in figures(&perf_figures(p), &previous) {
                let (d, tone) = delta(f.metric, f.vs_usual);
                rows.push(SessionFigure { label: metric_label(f.metric).into(), value: metric_value(f.metric, f.value).into(), delta: d.into(), tone });
            }
            if let Some(low) = p.fps_low01 {
                // Juste après le 1 % low, avec les autres mesures d'images.
                let at = rows.iter().position(|r| r.label.as_str() == metric_label(Metric::FpsLow1)).map(|i| i + 1).unwrap_or(rows.len());
                rows.insert(at, SessionFigure { label: tr!("0,1 % low").into(), value: metric_value(Metric::FpsLow1, low).into(), delta: "".into(), tone: 0 });
            }
            if p.ram_max_mb > 0 {
                rows.push(SessionFigure {
                    label: tr!("Mémoire (max)").into(),
                    value: format!("{} / {}", fmt_mb(p.ram_max_mb), fmt_mb(p.ram_total_mb)).into(),
                    delta: "".into(),
                    tone: 0,
                });
            }
            if let Some(v) = p.vram_max_mb {
                rows.push(SessionFigure { label: tr!("Mémoire vidéo (max)").into(), value: fmt_mb(v).into(), delta: "".into(), tone: 0 });
            }
            if let Some(w) = p.gpu_power_avg_w {
                rows.push(SessionFigure {
                    label: tr!("Puissance de la carte graphique (moyenne)").into(),
                    value: tr!("{v} W", v = halcyon_i18n::number(w.round().max(0.0) as u64)).into(),
                    delta: "".into(),
                    tone: 0,
                });
            }
            if let (Some(rx), Some(tx)) = (p.net_rx_bytes, p.net_tx_bytes) {
                rows.push(SessionFigure {
                    label: tr!("Réseau (reçu · envoyé)").into(),
                    value: format!("{} · {}", bytes(rx), bytes(tx)).into(),
                    delta: "".into(),
                    tone: 0,
                });
            }
        }
        let note = if s.perf.is_some() {
            String::new()
        } else {
            let st = self.settings.borrow();
            if !st.monitoring.enabled {
                tr!("La surveillance matérielle est désactivée dans les réglages : aucune mesure n'a été faite.")
            } else if !st.perf_history {
                tr!("L'historique des performances est désactivé (page Performances) : aucune mesure n'a été faite.")
            } else {
                tr!("Aucune mesure pour cette session : partie trop courte, lancée avant l'activation de l'historique, ou jeu non détecté pendant son exécution.")
            }
        };
        ui.set_perf_note(note.into());
        ui.set_figures(ModelRc::new(VecModel::from(rows)));
    }

    pub(crate) fn session_save_notes(&self, id: i64, notes: &str) {
        let r = self.db().set_session_notes(id, notes);
        match r {
            Ok(true) => {
                self.toast(tr!("Note enregistrée"), false);
                self.refresh_sessions();
            }
            Ok(false) => self.toast(tr!("Cette session n'existe plus"), true),
            Err(e) => {
                log::error!("note de session : {e}");
                self.toast(tr!("Enregistrement impossible : {e}", e = e), true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_respect_direction_and_threshold() {
        assert_eq!(delta(Metric::FpsAvg, None).1, 0);
        assert_eq!(delta(Metric::FpsAvg, Some(2.0)).1, 0);
        assert_eq!(delta(Metric::FpsAvg, Some(10.0)).1, 1);
        assert_eq!(delta(Metric::GpuTempMax, Some(10.0)).1, -1);
        assert_eq!(delta(Metric::CpuAvg, Some(-12.0)).1, 1);
    }

    #[test]
    fn neighbours_stay_in_bounds() {
        let ids = [5, 9, 2];
        assert_eq!(neighbour(&ids, Some(9), 1), Some(2));
        assert_eq!(neighbour(&ids, Some(9), -1), Some(5));
        assert_eq!(neighbour(&ids, Some(2), 1), None);
        assert_eq!(neighbour(&ids, Some(5), -1), None);
        assert_eq!(neighbour(&ids, None, 1), Some(5));
        assert_eq!(neighbour(&[], None, 1), None);
    }

    #[test]
    fn cpu_average_needs_samples() {
        let p = PerfSession { cpu_avg: 0.0, samples: 0, ..Default::default() };
        assert_eq!(perf_figures(&p).cpu_avg, None);
    }
}
