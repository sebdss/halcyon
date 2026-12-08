//! Performance Center : mesures en direct, applications gourmandes, recommandations,
//! historique par partie et analyse des journaux de temps d'image.
//!
//! Coût maîtrisé :
//! - mesures en direct sur un fil dédié, **uniquement quand la page est affichée**
//!   (échantillon toutes les 1,5 s ; arrêt dès qu'on change de page) ;
//! - pendant une partie (si l'historique est activé) : un échantillon toutes les 10 s par
//!   défaut, sans liste des processus, avec les capteurs (températures, puissance, réseau)
//!   si le réglage l'autorise ; résumé écrit en base à la fin et relié à la session ;
//! - intervalles, mode économie et interrupteur général : `Settings::monitoring` ;
//! - rien d'autre ne tourne.

use crate::controller::{post, Controller};
use crate::{PerfAppRow, PerfDiskRow, PerfFanRow, PerfGpuRow, PerfRecoRow, PerfSensorRow, PerfSessionRow, PerfUi};
use halcyon_core::model::GameId;
use halcyon_integrations::alerts::{self, AlertKind};
use halcyon_integrations::frametimes;
use halcyon_integrations::sensors::{Sensors, SensorSnapshot};
use halcyon_integrations::sysmon::{self, fmt_mb, History, Level, Monitor, RecoAction, RecoContext, Snapshot};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Points des courbes (1,5 s chacun : 90 s affichées).
const CURVE_POINTS: usize = 60;

#[derive(Default)]
pub(crate) struct PerfState {
    live: Option<Worker>,
    session: Option<Worker>,
    history: History,
    samples: u64,
    /// Derniers disques lus (relus une fois sur dix) : les recommandations en tiennent compte
    /// à chaque échantillon.
    disks: Vec<sysmon::DiskStat>,
}

/// Fil de mesure : arrêté par son drapeau, réveillé pour s'arrêter sans attendre.
struct Worker {
    stop: Arc<AtomicBool>,
    thread: std::thread::Thread,
}

impl Worker {
    fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.unpark();
    }
}

fn spawn(name: &str, f: impl FnOnce(Arc<AtomicBool>) + Send + 'static) -> Option<Worker> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    std::thread::Builder::new().name(name.into()).spawn(move || f(s)).ok().map(|h| Worker { stop, thread: h.thread().clone() })
}

/// Débit lisible : « 12,4 Mo/s », « 830 Ko/s », « 0 Ko/s ».
fn rate(bps: Option<u64>) -> SharedString {
    match bps {
        None => "…".into(),
        Some(b) if b >= 1024 * 1024 => tr!("{v} Mo/s", v = halcyon_i18n::decimal(b as f64 / 1_048_576.0, 1)).into(),
        Some(b) => tr!("{v} Ko/s", v = halcyon_i18n::number(b / 1024)).into(),
    }
}

fn celsius(v: f32) -> String {
    tr!("{v} °C", v = halcyon_i18n::number(v.round().max(0.0) as u64))
}

/// Intervalles proposés dans les réglages (page en ms, parties en s).
pub(crate) const LIVE_CHOICES: [u32; 4] = [1_000, 1_500, 3_000, 5_000];
pub(crate) const SESSION_CHOICES: [u32; 4] = [5, 10, 30, 60];

fn nearest(choices: &[u32], v: u32) -> i32 {
    choices.iter().enumerate().min_by_key(|(_, c)| c.abs_diff(v)).map(|(i, _)| i as i32).unwrap_or(0)
}

fn pct(v: f32) -> SharedString {
    tr!("{v} %", v = halcyon_i18n::number(v.round().max(0.0) as u64)).into()
}

impl Controller {
    // ------------------------------------------------------------------ mesures en direct

    pub(crate) fn perf_open(&self) {
        self.refresh_perf_sessions();
        self.refresh_perf_settings();
        let mut st = self.perfc.borrow_mut();
        if st.live.is_some() {
            return;
        }
        // Surveillance désactivée dans les réglages : aucune mesure, même page ouverte.
        let Some(plan) = self.settings.borrow().monitoring.plan() else {
            drop(st);
            if let Some(app) = self.app() {
                let ui = app.global::<PerfUi>();
                ui.set_sampling(false);
                ui.set_sensors_on(false);
                // Aucune valeur périmée affichée comme si elle était mesurée.
                ui.set_recos(ModelRc::new(VecModel::from(Vec::<PerfRecoRow>::new())));
                ui.set_recos_ready(false);
            }
            return;
        };
        st.history = History::new(CURVE_POINTS);
        st.samples = 0;
        st.live = spawn("perf-live", move |stop| {
            let mut m = Monitor::new();
            let mut sensors = plan.sensors.then(Sensors::new);
            let mut n: u64 = 0;
            while !stop.load(Ordering::Relaxed) {
                // Disques : une fois sur dix (leur taille change lentement).
                let snap = m.sample(plan.apps, n.is_multiple_of(10));
                let sens = sensors.as_mut().map(|s| s.read());
                n += 1;
                post(move |c| c.perf_publish(snap, sens));
                std::thread::park_timeout(plan.live);
            }
        });
        drop(st);
        if let Some(app) = self.app() {
            app.global::<PerfUi>().set_sampling(true);
        }
    }

    /// Page quittée : plus aucune mesure en direct.
    pub(crate) fn perf_close(&self) {
        if let Some(w) = self.perfc.borrow_mut().live.take() {
            w.stop();
            if let Some(app) = self.app() {
                app.global::<PerfUi>().set_sampling(false);
            }
        }
    }

    fn perf_publish(&self, mut snap: Snapshot, sens: Option<SensorSnapshot>) {
        let Some(app) = self.app() else { return };
        // Échantillon arrivé après la fermeture de la page.
        if self.perfc.borrow().live.is_none() {
            return;
        }
        let ui = app.global::<PerfUi>();
        let (cpu_curve, gpu_curve, stable, keep_disks) = {
            let mut st = self.perfc.borrow_mut();
            st.history.push(&snap);
            st.samples += 1;
            let fresh = !snap.disks.is_empty();
            if fresh {
                st.disks = snap.disks.clone();
            }
            let curve = |v: &[f32]| -> Vec<f32> { v.iter().map(|x| x / 100.0).collect() };
            let r = (curve(st.history.cpu()), curve(st.history.gpu()), st.samples >= 5, !fresh);
            if !fresh {
                snap.disks = st.disks.clone();
            }
            r
        };
        ui.set_cpu_name(if snap.cpu_name.is_empty() { tr!("Processeur").into() } else { snap.cpu_name.as_str().into() });
        ui.set_cpu(snap.cpu / 100.0);
        ui.set_cpu_text(if snap.warming_up { "…".into() } else { pct(snap.cpu) });
        ui.set_cores(ModelRc::new(VecModel::from(snap.cores.iter().map(|c| c / 100.0).collect::<Vec<f32>>())));
        ui.set_cpu_curve(ModelRc::new(VecModel::from(cpu_curve)));
        ui.set_gpu_curve(ModelRc::new(VecModel::from(gpu_curve)));
        ui.set_ram(snap.ram_percent() / 100.0);
        ui.set_ram_text(format!("{} / {}", fmt_mb(snap.ram_used_mb), fmt_mb(snap.ram_total_mb)).into());
        ui.set_swap_text(if snap.swap_total_mb > 0 { tr!("Mémoire d'échange : {swap_used_mb} / {swap_total_mb}", swap_used_mb = fmt_mb(snap.swap_used_mb), swap_total_mb = fmt_mb(snap.swap_total_mb)) } else { String::new() }.into());
        let gpus: Vec<PerfGpuRow> = snap
            .gpus
            .iter()
            .map(|g| PerfGpuRow {
                name: g.name.as_str().into(),
                usage: g.usage.map(|u| u / 100.0).unwrap_or(-1.0),
                usage_text: g.usage.map(pct).unwrap_or_else(|| tr!("non fourni par le pilote").into()),
                vram: match (g.vram_used_mb, g.vram_total_mb) {
                    (Some(u), Some(t)) if t > 0 => tr!("Mémoire vidéo {u} / {t}", u = fmt_mb(u), t = fmt_mb(t)),
                    (Some(u), _) => tr!("Mémoire vidéo {u}", u = fmt_mb(u)),
                    _ => String::new(),
                }
                .into(),
            })
            .collect();
        ui.set_gpus(ModelRc::new(VecModel::from(gpus)));
        if !keep_disks {
            let disks: Vec<PerfDiskRow> = snap
                .disks
                .iter()
                .map(|d| {
                    let used = if d.total_mb > 0 { 1.0 - d.free_mb as f32 / d.total_mb as f32 } else { 0.0 };
                    PerfDiskRow { mount: d.mount.as_str().into(), free: tr!("{free_mb} libres sur {total_mb}", free_mb = fmt_mb(d.free_mb), total_mb = fmt_mb(d.total_mb)).into(), used, warn: used > 0.9 }
                })
                .collect();
            ui.set_disks(ModelRc::new(VecModel::from(disks)));
        }
        let apps: Vec<PerfAppRow> = snap
            .apps
            .iter()
            .take(8)
            .map(|a| PerfAppRow {
                name: a.name.as_str().into(),
                count: if a.processes > 1 { trn!(a.processes, "{n} processus", "{n} processus") } else { String::new() }.into(),
                cpu: tr!("{v} %", v = halcyon_i18n::decimal(a.cpu as f64, 1)).into(),
                ram: fmt_mb(a.ram_mb).into(),
            })
            .collect();
        ui.set_apps(ModelRc::new(VecModel::from(apps)));
        if let Some(own) = &snap.own {
            ui.set_own_text(tr!("Halcyon lui-même : {ram_mb} de mémoire, {cpu} % du processeur", ram_mb = fmt_mb(own.ram_mb), cpu = halcyon_i18n::decimal(own.cpu as f64, 1)).into());
        }
        self.perf_publish_sensors(&ui, sens.as_ref());
        // Recommandations : seulement quand la moyenne est significative.
        if stable {
            let ctx = RecoContext { performance_mode: self.performance_active(), game_running: self.active_session.get().is_some(), stable };
            let recos = {
                let st = self.perfc.borrow();
                sysmon::recommend(&snap, &st.history, ctx)
            };
            let rows: Vec<PerfRecoRow> = recos
                .iter()
                .map(|r| PerfRecoRow {
                    title: r.title.as_str().into(),
                    detail: r.detail.as_str().into(),
                    warning: r.level == Level::Warning,
                    action: match r.action {
                        Some(RecoAction::EnablePerformanceMode) => "perf-mode".into(),
                        None => SharedString::new(),
                    },
                })
                .collect();
            ui.set_recos(ModelRc::new(VecModel::from(rows)));
            ui.set_recos_ready(true);
        }
    }

    /// Capteurs (1.5) : absents = « non disponible » avec la raison, jamais estimés.
    fn perf_publish_sensors(&self, ui: &PerfUi<'_>, sens: Option<&SensorSnapshot>) {
        ui.set_sensors_on(sens.is_some());
        let Some(s) = sens else { return };
        ui.set_cpu_temp(s.cpu_temp_c.map(celsius).unwrap_or_else(|| "—".into()).into());
        ui.set_cpu_temp_note(
            match Sensors::cpu_temp_missing(s) {
                None => String::new(),
                Some(halcyon_integrations::sensors::Missing::Platform) => {
                    tr!("Non disponible sous Windows sans pilote noyau, que Halcyon n'installe pas.")
                }
                Some(halcyon_integrations::sensors::Missing::NoSensor) => tr!("Aucune sonde de température du processeur trouvée sur ce PC."),
            }
            .into(),
        );
        let gpus: Vec<PerfSensorRow> = s
            .gpus
            .iter()
            .map(|g| PerfSensorRow {
                name: g.name.as_str().into(),
                temp: g.temp_c.map(celsius).unwrap_or_else(|| "—".into()).into(),
                power: g.power_w.map(|w| tr!("{v} W", v = halcyon_i18n::number(w.round().max(0.0) as u64))).unwrap_or_default().into(),
                fan: match (g.fan_percent, g.fan_rpm) {
                    (_, Some(rpm)) => tr!("ventilateur {v} tr/min", v = halcyon_i18n::number(rpm as u64)),
                    (Some(p), None) => tr!("ventilateur {v} %", v = halcyon_i18n::number(p.round().max(0.0) as u64)),
                    _ => String::new(),
                }
                .into(),
            })
            .collect();
        ui.set_gpu_sensors(ModelRc::new(VecModel::from(gpus)));
        let fans: Vec<PerfFanRow> = s
            .fans
            .iter()
            .take(8)
            .map(|f| PerfFanRow { label: f.label.as_str().into(), value: tr!("{v} tr/min", v = halcyon_i18n::number(f.rpm as u64)).into() })
            .collect();
        ui.set_fans(ModelRc::new(VecModel::from(fans)));
        ui.set_net_down(rate(s.net_rx_bps));
        ui.set_net_up(rate(s.net_tx_bps));
        ui.set_disk_read(rate(s.disk_read_bps));
        ui.set_disk_write(rate(s.disk_write_bps));
    }

    /// Réglages de la surveillance publiés dans la page.
    pub(crate) fn refresh_perf_settings(&self) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<PerfUi>();
        let m = self.settings.borrow().monitoring.clone();
        ui.set_mon_enabled(m.enabled);
        ui.set_mon_sensors(m.sensors);
        ui.set_mon_eco(m.eco);
        ui.set_mon_alerts(m.alerts);
        ui.set_live_idx(nearest(&LIVE_CHOICES, m.live_interval_ms));
        ui.set_session_idx(nearest(&SESSION_CHOICES, m.session_interval_secs));
        let (cpu, gpu, ram) = m.thresholds();
        ui.set_alert_cpu(if m.alerts { cpu } else { m.alert_cpu_temp_c } as i32);
        ui.set_alert_gpu(if m.alerts { gpu } else { m.alert_gpu_temp_c } as i32);
        ui.set_alert_ram(if m.alerts { ram } else { m.alert_ram_percent } as i32);
    }

    /// Interrupteurs : « enabled », « sensors », « eco », « alerts ».
    pub(crate) fn set_monitoring_flag(&self, key: &str, on: bool) {
        {
            let mut s = self.settings.borrow_mut();
            let m = &mut s.monitoring;
            match key {
                "enabled" => m.enabled = on,
                "sensors" => m.sensors = on,
                "eco" => m.eco = on,
                "alerts" => m.alerts = on,
                _ => return,
            }
        }
        self.save_settings();
        self.perf_restart_live();
        if key == "enabled" && !on {
            self.perf_session_stop();
        }
        self.refresh_perf_settings();
    }

    pub(crate) fn set_monitoring_interval(&self, kind: &str, idx: i32) {
        {
            let mut s = self.settings.borrow_mut();
            let i = (idx.max(0) as usize).min(3);
            match kind {
                "live" => s.monitoring.live_interval_ms = LIVE_CHOICES[i],
                "session" => s.monitoring.session_interval_secs = SESSION_CHOICES[i],
                _ => return,
            }
        }
        self.save_settings();
        self.perf_restart_live();
        self.refresh_perf_settings();
    }

    /// Seuil ajusté par pas (« cpu », « gpu » : 5 °C ; « ram » : 2 points) ; 0 coupe l'alerte.
    pub(crate) fn adjust_alert_threshold(&self, kind: &str, delta: i32) {
        use halcyon_storage::MonitoringSettings as M;
        {
            let mut s = self.settings.borrow_mut();
            let m = &mut s.monitoring;
            let (v, step, range) = match kind {
                "cpu" => (&mut m.alert_cpu_temp_c, 5, M::TEMP_C),
                "gpu" => (&mut m.alert_gpu_temp_c, 5, M::TEMP_C),
                "ram" => (&mut m.alert_ram_percent, 2, M::RAM_PERCENT),
                _ => return,
            };
            let next = *v as i32 + delta.signum() * step;
            *v = if next < *range.start() as i32 { 0 } else if *v == 0 && delta > 0 { *range.start() } else { (next as u32).min(*range.end()) };
        }
        self.save_settings();
        self.refresh_perf_settings();
    }

    /// Relance les mesures de la page avec les nouveaux réglages (si elle est ouverte).
    fn perf_restart_live(&self) {
        let open = self.perfc.borrow().live.is_some();
        if open {
            self.perf_close();
            self.perf_open();
        }
    }

    /// Alerte déclenchée pendant une partie : notification système (ne prend pas le focus).
    fn perf_alert(&self, f: alerts::Fired) {
        let game = self.active_session.get().and_then(|id| self.lib.borrow().get(id).map(|g| g.name.clone())).unwrap_or_default();
        let (title, body) = match f.kind {
            AlertKind::CpuTemp => (tr!("Processeur très chaud"), tr!("{v} (seuil {t}). Vérifiez la ventilation du PC.", v = celsius(f.value), t = celsius(f.threshold))),
            AlertKind::GpuTemp => (tr!("Carte graphique très chaude"), tr!("{v} (seuil {t}). Vérifiez la ventilation du PC.", v = celsius(f.value), t = celsius(f.threshold))),
            AlertKind::Ram => (
                tr!("Mémoire presque pleine"),
                tr!("{v} % utilisés (seuil {t} %). Fermer des applications peut éviter des saccades.", v = halcyon_i18n::number(f.value.round() as u64), t = halcyon_i18n::number(f.threshold as u64)),
            ),
        };
        let title = if game.is_empty() { title } else { format!("{title} — {game}") };
        log::warn!("alerte de surveillance : {title} : {body}");
        crate::notify::info(&title, &body);
    }

    /// Rapport Markdown : configuration du PC et dernières parties mesurées (1.5).
    pub(crate) fn perf_export_report(&self) {
        let Some(path) = crate::dialogs::save_file("halcyon-rapport-performances.md", "md") else { return };
        let sessions = self.db().perf_sessions(None, 200).unwrap_or_default();
        let snap = Monitor::new().sample(false, false);
        let dash = || "—".to_string();
        let num = |v: Option<f32>| v.map(|x| halcyon_i18n::number(x.round().max(0.0) as u64)).unwrap_or_else(dash);
        let mut md = String::new();
        md.push_str(&format!("# {}

", tr!("Rapport de performances Halcyon")));
        md.push_str(&format!("- {} : {}
", tr!("Date"), crate::ctl_tracking::date_time(halcyon_storage::now_unix())));
        md.push_str(&format!("- Halcyon : {}
", env!("CARGO_PKG_VERSION")));
        md.push_str(&format!("- {} : {}
", tr!("Processeur"), if snap.cpu_name.is_empty() { dash() } else { snap.cpu_name.clone() }));
        md.push_str(&format!("- {} : {}
", tr!("Mémoire"), fmt_mb(snap.ram_total_mb)));
        for g in &snap.gpus {
            md.push_str(&format!("- {} : {}
", tr!("Carte graphique"), g.name));
        }
        md.push_str(&format!("
{}

", tr!("Valeurs mesurées par Halcyon pendant les parties ; « — » : mesure non disponible sur ce PC ou non faite.")));
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |
|---|---|---|---|---|---|---|---|---|---|---|
",
            tr!("Jeu"),
            tr!("Date"),
            tr!("Durée"),
            tr!("Processeur moy. / max (%)"),
            tr!("Mémoire max"),
            tr!("Carte graphique moy. / max (%)"),
            tr!("Temp. processeur max (°C)"),
            tr!("Temp. carte graphique max (°C)"),
            tr!("Puissance moy. (W)"),
            tr!("FPS moy."),
            tr!("1 % / 0,1 % low"),
        ));
        let lib = self.lib.borrow();
        for p in &sessions {
            let name = lib.get(p.game_id).map(|g| g.name.replace('|', "/")).unwrap_or_else(|| tr!("Jeu retiré"));
            md.push_str(&format!(
                "| {} | {} | {} | {} / {} | {} | {} / {} | {} | {} | {} | {} | {} / {} |
",
                name,
                crate::ctl_tracking::date_time(p.started_at),
                halcyon_core::util::format_playtime(p.duration_secs),
                num(Some(p.cpu_avg)),
                num(Some(p.cpu_max)),
                fmt_mb(p.ram_max_mb),
                num(p.gpu_avg),
                num(p.gpu_max),
                num(p.cpu_temp_max),
                num(p.gpu_temp_max),
                num(p.gpu_power_avg_w),
                num(p.fps_avg),
                num(p.fps_low1),
                num(p.fps_low01),
            ));
        }
        drop(lib);
        if sessions.is_empty() {
            md.push_str(&format!("
{}
", tr!("Aucune partie mesurée pour l'instant.")));
        }
        match std::fs::write(&path, md) {
            Ok(()) => self.toast(tr!("Rapport enregistré : {path}", path = path.display()), false),
            Err(e) => self.toast(tr!("Export impossible : {e}", e = e), true),
        }
    }

    pub(crate) fn perf_reco_action(&self, action: &str) {
        if action == "perf-mode" && !self.performance_active() {
            self.set_performance(true);
        }
    }

    // ------------------------------------------------------------------ historique des parties

    /// Début d'une partie : échantillons espacés, résumé enregistré à la fin.
    pub(crate) fn perf_session_start(&self, game: GameId) {
        let (plan, thresholds, log_dir) = {
            let s = self.settings.borrow();
            if !s.perf_history {
                return;
            }
            let Some(plan) = s.monitoring.plan() else { return };
            let (cpu, gpu, ram) = s.monitoring.thresholds();
            let t = alerts::Thresholds { cpu_temp_c: cpu as f32, gpu_temp_c: gpu as f32, ram_percent: ram as f32 };
            (plan, t, s.frametime_dir.clone())
        };
        let started_sys = std::time::SystemTime::now();
        let db = self.db.clone();
        let started_at = halcyon_storage::now_unix();
        let worker = spawn("perf-session", move |stop| {
            let mut m = Monitor::new();
            let mut acc = sysmon::SessionAccumulator::default();
            let mut sensors = plan.sensors.then(halcyon_integrations::sensors::Sensors::new);
            let mut sacc = halcyon_integrations::sensors::SensorAccumulator::default();
            let mut alerter = alerts::Evaluator::new(thresholds);
            let begin = std::time::Instant::now();
            // Premier échantillon (référence du processeur et du réseau), puis selon le réglage.
            let _ = m.sample(false, false);
            if let Some(s) = sensors.as_mut() {
                sacc.add(&s.read());
            }
            while !stop.load(Ordering::Relaxed) {
                std::thread::park_timeout(plan.session);
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let snap = m.sample(false, false);
                acc.add(&snap);
                let sens = sensors.as_mut().map(|s| s.read());
                if let Some(s) = &sens {
                    sacc.add(s);
                }
                let reading = alerts::Reading {
                    cpu_temp_c: sens.as_ref().and_then(|s| s.cpu_temp_c),
                    gpu_temp_c: sens.as_ref().and_then(|s| s.gpu_temp_max()),
                    ram_percent: (snap.ram_total_mb > 0).then(|| snap.ram_percent()),
                };
                for f in alerter.push(&reading) {
                    post(move |c| c.perf_alert(f));
                }
            }
            if let Some(s) = sensors.as_mut() {
                sacc.add(&s.read());
            }
            if acc.samples < 3 {
                return;
            }
            let p = halcyon_storage::PerfSession {
                game_id: game,
                started_at,
                duration_secs: begin.elapsed().as_secs(),
                samples: acc.samples,
                cpu_avg: acc.cpu_avg(),
                cpu_max: acc.cpu_max,
                ram_avg_mb: acc.ram_avg_mb(),
                ram_max_mb: acc.ram_max_mb,
                ram_total_mb: acc.ram_total_mb,
                gpu_avg: acc.gpu_avg(),
                gpu_max: acc.gpu_max,
                vram_max_mb: acc.vram_max_mb,
                cpu_temp_max: sacc.cpu_temp_max,
                gpu_temp_max: sacc.gpu_temp_max,
                gpu_power_avg_w: sacc.gpu_power_avg_w(),
                net_rx_bytes: sacc.net_bytes().map(|b| b.0),
                net_tx_bytes: sacc.net_bytes().map(|b| b.1),
                ..Default::default()
            };
            let id = match db.lock().unwrap_or_else(|e| e.into_inner()).record_perf_session(&p) {
                Ok(id) => id,
                Err(e) => {
                    log::error!("historique des performances : {e}");
                    return;
                }
            };
            post(|c| {
                c.refresh_perf_sessions();
                c.refresh_home();
            });
            // FPS : journal MangoHud / PresentMon écrit pendant cette partie, s'il y en a un.
            // MangoHud écrit son fichier à la fermeture du jeu : quelques secondes d'attente.
            let Some(dir) = log_dir.or_else(frametimes::mangohud_log_dir) else { return };
            let since = started_sys - std::time::Duration::from_secs(5);
            for _ in 0..10 {
                if let Some(path) = frametimes::log_since(&dir, since) {
                    match frametimes::analyze_file(&path) {
                        Ok((_, s)) => {
                            let r = db.lock().unwrap_or_else(|e| e.into_inner()).set_perf_fps(
                                id,
                                s.avg_fps as f32,
                                s.low1_fps as f32,
                                s.low01_fps as f32,
                                &path.to_string_lossy(),
                            );
                            match r {
                                Ok(()) => log::info!("FPS de la partie lus dans {}", path.display()),
                                Err(e) => log::error!("FPS de la partie : {e}"),
                            }
                            post(|c| {
                c.refresh_perf_sessions();
                c.refresh_home();
            });
                        }
                        Err(e) => log::info!("journal d'images illisible ({}) : {e}", path.display()),
                    }
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
        if let Some(old) = std::mem::replace(&mut self.perfc.borrow_mut().session, worker) {
            old.stop();
        }
    }

    pub(crate) fn perf_session_stop(&self) {
        if let Some(w) = self.perfc.borrow_mut().session.take() {
            w.stop();
        }
    }

    pub(crate) fn refresh_perf_sessions(&self) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<PerfUi>();
        ui.set_history_enabled(self.settings.borrow().perf_history);
        let list = self.db().perf_sessions(None, 30).unwrap_or_else(|e| {
            log::error!("{e}");
            Vec::new()
        });
        let lib = self.lib.borrow();
        let rows: Vec<PerfSessionRow> = list
            .iter()
            .map(|p| PerfSessionRow {
                id: p.game_id as i32,
                game: lib.get(p.game_id).map(|g| g.name.clone()).unwrap_or_else(|| tr!("Jeu retiré")).into(),
                date: halcyon_core::util::format_date(p.started_at).into(),
                duration: halcyon_core::util::format_playtime(p.duration_secs).into(),
                cpu: tr!("{cpu_avg} % (max {cpu_max} %)", cpu_avg = format!("{:.0}", p.cpu_avg), cpu_max = format!("{:.0}", p.cpu_max)).into(),
                ram: tr!("{ram_avg_mb} (max {ram_max_mb})", ram_avg_mb = fmt_mb(p.ram_avg_mb), ram_max_mb = fmt_mb(p.ram_max_mb)).into(),
                gpu: match (p.gpu_avg, p.gpu_max) {
                    (Some(a), Some(m)) => tr!("{a} % (max {m} %)", a = format!("{:.0}", a), m = format!("{:.0}", m)),
                    _ => tr!("non mesurée"),
                }
                .into(),
                vram: p.vram_max_mb.map(fmt_mb).unwrap_or_default().into(),
                fps: match (p.fps_avg, p.fps_low1) {
                    (Some(a), Some(l)) => tr!("{avg} i/s (1 % low {low})", avg = halcyon_i18n::number(a.round() as u64), low = halcyon_i18n::number(l.round() as u64)),
                    _ => String::new(),
                }
                .into(),
            })
            .collect();
        ui.set_sessions(ModelRc::new(VecModel::from(rows)));
    }

    pub(crate) fn set_perf_history(&self, on: bool) {
        self.settings.borrow_mut().perf_history = on;
        self.save_settings();
        if !on {
            self.perf_session_stop();
        }
        self.refresh_perf_sessions();
    }

    // ------------------------------------------------------------------ temps d'image

    /// Analyse un journal choisi (ou le plus récent du dossier mémorisé).
    pub(crate) fn perf_open_frame_log(self: &Rc<Self>, latest: bool) {
        let path = if latest {
            let dir = self.settings.borrow().frametime_dir.clone();
            match dir.as_deref().and_then(frametimes::latest_log) {
                Some(p) => p,
                None => {
                    self.perf_frame_error(&tr!("Aucun journal CSV dans le dossier choisi."));
                    return;
                }
            }
        } else {
            let Some(p) = rfd::FileDialog::new().set_title(tr!("Journal de temps d'image (MangoHud, PresentMon)")).add_filter("CSV", &["csv"]).pick_file() else { return };
            if let Some(dir) = p.parent() {
                self.settings.borrow_mut().frametime_dir = Some(dir.to_path_buf());
                self.save_settings();
            }
            p
        };
        let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        std::thread::Builder::new()
            .name("frametimes".into())
            .spawn(move || {
                let r = frametimes::analyze_file(&path).map(|(log, s)| (log.format, log.application, frametimes::downsample_max(&log.frametimes_ms, 120), s));
                post(move |c| c.perf_frame_done(file, r));
            })
            .ok();
    }

    fn perf_frame_error(&self, msg: &str) {
        if let Some(app) = self.app() {
            let ui = app.global::<PerfUi>();
            ui.set_frame_ready(false);
            ui.set_frame_error(msg.into());
        }
    }

    fn perf_frame_done(&self, file: String, r: Result<(frametimes::LogFormat, String, Vec<f64>, frametimes::Summary), String>) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<PerfUi>();
        match r {
            Ok((format, application, bars, s)) => {
                let worst = bars.iter().cloned().fold(1.0, f64::max);
                let ratio: Vec<f32> = bars.iter().map(|b| (b / worst) as f32).collect();
                let title = if application.is_empty() { format!("{file} · {}", format.label()) } else { format!("{application} · {}", format.label()) };
                let num = |v: f64| halcyon_i18n::decimal(v, 1);
                ui.set_frame_title(title.into());
                ui.set_frame_avg(num(s.avg_fps).into());
                ui.set_frame_low1(num(s.low1_fps).into());
                ui.set_frame_low01(num(s.low01_fps).into());
                ui.set_frame_p99(format!("{} ms", num(s.p99_ms)).into());
                ui.set_frame_max(format!("{} ms", num(s.max_ms)).into());
                ui.set_frame_info(trn!(s.stutters, "{frames} images sur {duration} · {n} saccade (image > 2 × la médiane de {median_ms} ms)", "{frames} images sur {duration} · {n} saccades (image > 2 × la médiane de {median_ms} ms)", frames = halcyon_i18n::number(s.frames as u64), duration = halcyon_core::util::format_playtime(s.duration_secs as u64), median_ms = num(s.median_ms)).into());
                ui.set_frame_bars(ModelRc::new(VecModel::from(ratio)));
                ui.set_frame_worst(format!("{} ms", num(worst)).into());
                ui.set_frame_error(SharedString::new());
                ui.set_frame_ready(true);
            }
            Err(e) => self.perf_frame_error(&format!("{file} : {e}")),
        }
    }
}
