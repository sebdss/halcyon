//! Bilans de sessions et comparaisons (Halcyon 1.5) — logique pure, testable.
//!
//! Aucune valeur n'est estimée : une mesure absente reste `None`, et une comparaison n'est
//! faite que si les deux côtés ont été mesurés.

use crate::GameId;
use std::collections::HashMap;

/// Une session réduite à ce qu'il faut pour les agrégats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionSpan {
    pub game_id: GameId,
    pub started_at: i64,
    pub duration_secs: u64,
}

/// Totaux d'une période.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeriodTotals {
    pub sessions: u32,
    pub total_secs: u64,
    pub longest_secs: u64,
    pub games: u32,
    /// Jeu le plus joué de la période (temps cumulé), le plus petit identifiant en cas d'égalité.
    pub top_game: Option<(GameId, u64)>,
}

impl PeriodTotals {
    /// Totaux des sessions commencées dans `[from, to)`.
    pub fn of(spans: &[SessionSpan], from: i64, to: i64) -> Self {
        let mut t = PeriodTotals::default();
        let mut per_game: HashMap<GameId, u64> = HashMap::new();
        for s in spans.iter().filter(|s| s.started_at >= from && s.started_at < to) {
            t.sessions += 1;
            t.total_secs += s.duration_secs;
            t.longest_secs = t.longest_secs.max(s.duration_secs);
            *per_game.entry(s.game_id).or_default() += s.duration_secs;
        }
        t.games = per_game.len() as u32;
        t.top_game = per_game.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)));
        t
    }

    /// Durée moyenne d'une session (`None` sans session).
    pub fn average_secs(&self) -> Option<u64> {
        (self.sessions > 0).then(|| self.total_secs / self.sessions as u64)
    }
}

/// Évolution d'une valeur entre une période de référence et la période courante.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Rien à comparer : la référence est vide.
    NoReference,
    Same,
    /// Variation relative, en pourcentage (positive = hausse).
    Percent(f32),
}

pub fn change(current: u64, reference: u64) -> Change {
    if reference == 0 {
        return Change::NoReference;
    }
    if current == reference {
        return Change::Same;
    }
    Change::Percent((current as f64 - reference as f64) as f32 / reference as f32 * 100.0)
}

/// Mesures d'une partie utiles au bilan (sous-ensemble du résumé de performances).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfFigures {
    pub fps_avg: Option<f32>,
    pub fps_low1: Option<f32>,
    pub cpu_avg: Option<f32>,
    pub gpu_avg: Option<f32>,
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
}

/// Une ligne du bilan : valeur mesurée et écart à la moyenne des parties précédentes du jeu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figure {
    pub metric: Metric,
    pub value: f32,
    /// Écart relatif (%) à la moyenne des parties précédentes, si au moins une l'a mesuré.
    pub vs_usual: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    FpsAvg,
    FpsLow1,
    CpuAvg,
    GpuAvg,
    CpuTempMax,
    GpuTempMax,
}

impl Metric {
    const ALL: [Metric; 6] = [Metric::FpsAvg, Metric::FpsLow1, Metric::CpuAvg, Metric::GpuAvg, Metric::CpuTempMax, Metric::GpuTempMax];

    fn get(self, p: &PerfFigures) -> Option<f32> {
        match self {
            Metric::FpsAvg => p.fps_avg,
            Metric::FpsLow1 => p.fps_low1,
            Metric::CpuAvg => p.cpu_avg,
            Metric::GpuAvg => p.gpu_avg,
            Metric::CpuTempMax => p.cpu_temp_max,
            Metric::GpuTempMax => p.gpu_temp_max,
        }
    }

    /// Une hausse est-elle une bonne nouvelle ? (FPS oui ; charge et température non.)
    pub fn higher_is_better(self) -> bool {
        matches!(self, Metric::FpsAvg | Metric::FpsLow1)
    }
}

/// Bilan de performances d'une partie : seules les mesures présentes apparaissent.
pub fn figures(current: &PerfFigures, previous: &[PerfFigures]) -> Vec<Figure> {
    Metric::ALL
        .into_iter()
        .filter_map(|metric| {
            let value = metric.get(current).filter(|v| v.is_finite())?;
            let past: Vec<f32> = previous.iter().filter_map(|p| metric.get(p)).filter(|v| v.is_finite()).collect();
            let vs_usual = if past.is_empty() {
                None
            } else {
                let avg = past.iter().sum::<f32>() / past.len() as f32;
                (avg.abs() > f32::EPSILON).then(|| (value - avg) / avg * 100.0)
            };
            Some(Figure { metric, value, vs_usual })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(game: GameId, at: i64, secs: u64) -> SessionSpan {
        SessionSpan { game_id: game, started_at: at, duration_secs: secs }
    }

    #[test]
    fn totals_respect_bounds_and_pick_top_game() {
        let spans = [s(1, 0, 600), s(2, 10, 900), s(1, 20, 600), s(3, 100, 9_999)];
        let t = PeriodTotals::of(&spans, 0, 100);
        assert_eq!((t.sessions, t.total_secs, t.longest_secs, t.games), (3, 2_100, 900, 2));
        assert_eq!(t.top_game, Some((1, 1_200)));
        assert_eq!(t.average_secs(), Some(700));
        assert_eq!(PeriodTotals::of(&spans, 200, 300).average_secs(), None);
    }

    #[test]
    fn ties_choose_smallest_id() {
        let t = PeriodTotals::of(&[s(7, 0, 60), s(3, 1, 60)], 0, 10);
        assert_eq!(t.top_game, Some((3, 60)));
    }

    #[test]
    fn changes() {
        assert_eq!(change(10, 0), Change::NoReference);
        assert_eq!(change(5, 5), Change::Same);
        assert_eq!(change(150, 100), Change::Percent(50.0));
        assert_eq!(change(0, 100), Change::Percent(-100.0));
    }

    #[test]
    fn figures_only_for_measured_values() {
        let cur = PerfFigures { fps_avg: Some(120.0), cpu_avg: Some(40.0), gpu_temp_max: Some(f32::NAN), ..Default::default() };
        let prev = [
            PerfFigures { fps_avg: Some(100.0), ..Default::default() },
            PerfFigures { fps_avg: Some(100.0), cpu_avg: None, ..Default::default() },
        ];
        let f = figures(&cur, &prev);
        assert_eq!(f.len(), 2, "NaN et mesures absentes ignorées");
        assert_eq!(f[0], Figure { metric: Metric::FpsAvg, value: 120.0, vs_usual: Some(20.0) });
        assert_eq!(f[1].metric, Metric::CpuAvg);
        assert_eq!(f[1].vs_usual, None, "jamais mesuré avant : pas de comparaison");
        assert!(Metric::FpsLow1.higher_is_better() && !Metric::GpuTempMax.higher_is_better());
    }
}
