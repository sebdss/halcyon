//! Alertes de surveillance (Halcyon 1.5) : seuils réglables, logique pure et testée.
//!
//! Une alerte se déclenche quand la mesure dépasse son seuil sur deux relevés consécutifs
//! (un pic isolé ne suffit pas), puis se tait jusqu'à ce que la mesure redescende de
//! `REARM_MARGIN` sous le seuil : pas de rafale de notifications pendant une partie.
//! Une mesure absente ne déclenche ni ne réarme rien.

/// Écart sous le seuil nécessaire pour réarmer une alerte (°C ou points de pourcentage).
pub const REARM_MARGIN: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlertKind {
    CpuTemp,
    GpuTemp,
    Ram,
}

impl AlertKind {
    pub const ALL: [AlertKind; 3] = [AlertKind::CpuTemp, AlertKind::GpuTemp, AlertKind::Ram];
}

/// Seuils (0 = alerte désactivée).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    pub cpu_temp_c: f32,
    pub gpu_temp_c: f32,
    pub ram_percent: f32,
}

impl Thresholds {
    fn get(&self, k: AlertKind) -> f32 {
        match k {
            AlertKind::CpuTemp => self.cpu_temp_c,
            AlertKind::GpuTemp => self.gpu_temp_c,
            AlertKind::Ram => self.ram_percent,
        }
    }
}

/// Valeurs d'un relevé.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub ram_percent: Option<f32>,
}

impl Reading {
    fn get(&self, k: AlertKind) -> Option<f32> {
        match k {
            AlertKind::CpuTemp => self.cpu_temp_c,
            AlertKind::GpuTemp => self.gpu_temp_c,
            AlertKind::Ram => self.ram_percent,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Slot {
    over: u8,
    fired: bool,
}

/// Une alerte déclenchée : mesure et valeur qui l'ont provoquée.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fired {
    pub kind: AlertKind,
    pub value: f32,
    pub threshold: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evaluator {
    thresholds: Thresholds,
    slots: [Slot; 3],
}

impl Evaluator {
    pub fn new(thresholds: Thresholds) -> Self {
        Self { thresholds, slots: [Slot::default(); 3] }
    }

    /// Évalue un relevé ; renvoie les alertes qui viennent de se déclencher.
    pub fn push(&mut self, r: &Reading) -> Vec<Fired> {
        let mut out = Vec::new();
        for (i, k) in AlertKind::ALL.into_iter().enumerate() {
            let threshold = self.thresholds.get(k);
            let Some(v) = r.get(k).filter(|v| v.is_finite()) else { continue };
            if threshold <= 0.0 {
                continue;
            }
            let slot = &mut self.slots[i];
            if v >= threshold {
                slot.over = slot.over.saturating_add(1);
                if slot.over >= 2 && !slot.fired {
                    slot.fired = true;
                    out.push(Fired { kind: k, value: v, threshold });
                }
            } else {
                slot.over = 0;
                if v <= threshold - REARM_MARGIN {
                    slot.fired = false;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Thresholds = Thresholds { cpu_temp_c: 90.0, gpu_temp_c: 0.0, ram_percent: 90.0 };

    fn cpu(v: f32) -> Reading {
        Reading { cpu_temp_c: Some(v), ..Default::default() }
    }

    #[test]
    fn needs_two_consecutive_readings() {
        let mut e = Evaluator::new(T);
        assert!(e.push(&cpu(95.0)).is_empty());
        assert!(e.push(&cpu(80.0)).is_empty(), "pic isolé");
        assert!(e.push(&cpu(91.0)).is_empty());
        let f = e.push(&cpu(92.0));
        assert_eq!(f, vec![Fired { kind: AlertKind::CpuTemp, value: 92.0, threshold: 90.0 }]);
    }

    #[test]
    fn stays_quiet_until_rearmed() {
        let mut e = Evaluator::new(T);
        e.push(&cpu(95.0));
        assert_eq!(e.push(&cpu(95.0)).len(), 1);
        assert!(e.push(&cpu(96.0)).is_empty());
        e.push(&cpu(88.0)); // sous le seuil, mais pas assez pour réarmer
        e.push(&cpu(91.0));
        assert!(e.push(&cpu(91.0)).is_empty());
        e.push(&cpu(84.0)); // réarmée
        e.push(&cpu(91.0));
        assert_eq!(e.push(&cpu(91.0)).len(), 1);
    }

    #[test]
    fn disabled_or_missing_never_fires() {
        let mut e = Evaluator::new(T);
        let r = Reading { gpu_temp_c: Some(110.0), ..Default::default() };
        for _ in 0..5 {
            assert!(e.push(&r).is_empty(), "seuil 0 : désactivée");
            assert!(e.push(&Reading::default()).is_empty());
        }
        let ram = Reading { ram_percent: Some(f32::NAN), ..Default::default() };
        assert!(e.push(&ram).is_empty() && e.push(&ram).is_empty());
    }
}
