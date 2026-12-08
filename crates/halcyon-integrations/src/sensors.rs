//! Capteurs du Performance Center (Halcyon 1.5) : températures, puissance et ventilateurs
//! des cartes graphiques, températures du processeur, ventilateurs, débit réseau.
//!
//! Sources, sans pilote ni privilège :
//! - **Linux** : `hwmon` (`/sys/class/hwmon`) — `coretemp`, `k10temp`, `zenpower` (processeur),
//!   `amdgpu`, `nouveau`, `i915`, `xe` (cartes graphiques), puces de carte mère (ventilateurs) ;
//! - **NVIDIA** (Linux et Windows) : NVML, chargée à la demande (`libnvidia-ml.so.1`,
//!   `nvml.dll`) et seulement si le pilote l'installe ;
//! - **réseau** : `sysinfo` (compteurs du système).
//!
//! Sous Windows, la température du processeur n'est lisible qu'avec un pilote noyau
//! (WinRing0 et équivalents : vulnérables, bloqués par Microsoft Defender) ; les zones
//! thermiques ACPI exposées par WMI décrivent souvent la carte mère, pas le processeur.
//! Halcyon l'affiche donc « non disponible » plutôt que d'afficher une valeur trompeuse.
//!
//! Une valeur absente reste `None`, jamais estimée. Rien ne tourne en arrière-plan : la
//! lecture se fait à la demande de l'appelant (page ouverte ou partie en cours).

use std::path::{Path, PathBuf};
use std::time::Instant;

/// Rôle d'une puce `hwmon`, d'après son nom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipKind {
    Cpu,
    Gpu,
    Storage,
    Board,
}

pub fn classify_chip(name: &str) -> ChipKind {
    match name.trim() {
        "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "k8temp" | "via_cputemp" => ChipKind::Cpu,
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" => ChipKind::Gpu,
        "nvme" | "drivetemp" => ChipKind::Storage,
        _ => ChipKind::Board,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Temp {
    pub label: String,
    pub celsius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fan {
    pub label: String,
    pub rpm: u32,
}

/// Une puce `hwmon` lue.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub name: String,
    pub kind: ChipKind,
    pub temps: Vec<Temp>,
    pub fans: Vec<Fan>,
    /// Puissance instantanée ou moyenne (W), si la puce l'expose.
    pub power_w: Option<f32>,
    /// Consigne de ventilation (0–100 %), si la puce l'expose (`pwm1`).
    pub fan_percent: Option<f32>,
}

/// Température représentative d'une puce processeur : la sonde « boîtier » si elle existe
/// (`Package id 0`, `Tdie`, puis `Tctl`), sinon la plus haute.
pub fn cpu_package_temp(chip: &Chip) -> Option<f32> {
    for wanted in ["Package id 0", "Tdie", "Tctl"] {
        if let Some(t) = chip.temps.iter().find(|t| t.label == wanted) {
            return Some(t.celsius);
        }
    }
    chip.temps.iter().map(|t| t.celsius).reduce(f32::max)
}

/// Température représentative d'une puce graphique : `edge` (AMD), sinon la première sonde.
pub fn gpu_chip_temp(chip: &Chip) -> Option<f32> {
    chip.temps.iter().find(|t| t.label == "edge").or_else(|| chip.temps.first()).map(|t| t.celsius)
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn read_num(p: &Path) -> Option<i64> {
    read_trim(p)?.parse().ok()
}

/// Valeurs plausibles uniquement : un capteur déconnecté renvoie souvent −273 °C ou 255 °C.
fn plausible_celsius(c: f32) -> bool {
    (-40.0..=150.0).contains(&c)
}

/// Lit toutes les puces sous `root` (normalement `/sys/class/hwmon`).
pub fn read_hwmon(root: &Path) -> Vec<Chip> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    dirs.sort();
    dirs.iter().filter_map(|d| read_chip(d)).collect()
}

fn read_chip(dir: &Path) -> Option<Chip> {
    let name = read_trim(&dir.join("name"))?;
    let mut temps = Vec::new();
    let mut fans = Vec::new();
    for i in 1..=32 {
        if let Some(v) = read_num(&dir.join(format!("temp{i}_input"))) {
            let celsius = v as f32 / 1000.0;
            if plausible_celsius(celsius) {
                let label = read_trim(&dir.join(format!("temp{i}_label"))).unwrap_or_else(|| format!("temp{i}"));
                temps.push(Temp { label, celsius });
            }
        }
        if let Some(rpm) = read_num(&dir.join(format!("fan{i}_input"))) {
            // 0 tr/min : ventilateur arrêté (mode semi-passif) ou connecteur vide ; on garde
            // l'information seulement si la sonde porte un nom.
            let label = read_trim(&dir.join(format!("fan{i}_label")));
            if (0..=30_000).contains(&rpm) && (rpm > 0 || label.is_some()) {
                fans.push(Fan { label: label.unwrap_or_else(|| format!("fan{i}")), rpm: rpm as u32 });
            }
        }
    }
    let power_w = ["power1_average", "power1_input"]
        .iter()
        .find_map(|f| read_num(&dir.join(f)))
        .filter(|&uw| uw > 0)
        .map(|uw| uw as f32 / 1_000_000.0);
    let fan_percent = read_num(&dir.join("pwm1")).filter(|v| (0..=255).contains(v)).map(|v| v as f32 / 255.0 * 100.0);
    Some(Chip { kind: classify_chip(&name), name, temps, fans, power_w, fan_percent })
}

// ------------------------------------------------------------------ NVML

#[allow(non_camel_case_types)]
type nvmlDevice_t = *mut std::ffi::c_void;
type NvmlRet = std::ffi::c_int;

/// Accès minimal à NVML (lecture seule).
struct Nvml {
    _lib: libloading::Library,
    shutdown: unsafe extern "C" fn() -> NvmlRet,
    count: unsafe extern "C" fn(*mut u32) -> NvmlRet,
    handle: unsafe extern "C" fn(u32, *mut nvmlDevice_t) -> NvmlRet,
    name: unsafe extern "C" fn(nvmlDevice_t, *mut std::ffi::c_char, u32) -> NvmlRet,
    temp: unsafe extern "C" fn(nvmlDevice_t, u32, *mut u32) -> NvmlRet,
    power: unsafe extern "C" fn(nvmlDevice_t, *mut u32) -> NvmlRet,
    fan: unsafe extern "C" fn(nvmlDevice_t, *mut u32) -> NvmlRet,
}

const NVML_SUCCESS: NvmlRet = 0;
const NVML_TEMPERATURE_GPU: u32 = 0;

impl Nvml {
    fn load() -> Option<Self> {
        let names: &[&str] = if cfg!(windows) { &["nvml.dll"] } else { &["libnvidia-ml.so.1", "libnvidia-ml.so"] };
        // SAFETY : bibliothèque du pilote NVIDIA ; les signatures suivent `nvml.h` (API stable
        // depuis le pilote 418). Les symboles sont copiés hors de `Library`, gardée en vie
        // avec la structure.
        unsafe {
            let lib = names.iter().find_map(|n| libloading::Library::new(n).ok())?;
            let init: libloading::Symbol<unsafe extern "C" fn() -> NvmlRet> = lib.get(b"nvmlInit_v2\0").ok()?;
            if init() != NVML_SUCCESS {
                return None;
            }
            let n = Nvml {
                shutdown: *lib.get(b"nvmlShutdown\0").ok()?,
                count: *lib.get(b"nvmlDeviceGetCount_v2\0").ok()?,
                handle: *lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?,
                name: *lib.get(b"nvmlDeviceGetName\0").ok()?,
                temp: *lib.get(b"nvmlDeviceGetTemperature\0").ok()?,
                power: *lib.get(b"nvmlDeviceGetPowerUsage\0").ok()?,
                fan: *lib.get(b"nvmlDeviceGetFanSpeed\0").ok()?,
                _lib: lib,
            };
            Some(n)
        }
    }

    fn read(&self) -> Vec<GpuSensor> {
        let mut out = Vec::new();
        // SAFETY : pointeurs vers des variables locales, tampons de taille déclarée.
        unsafe {
            let mut count = 0u32;
            if (self.count)(&mut count) != NVML_SUCCESS {
                return out;
            }
            for i in 0..count.min(8) {
                let mut dev: nvmlDevice_t = std::ptr::null_mut();
                if (self.handle)(i, &mut dev) != NVML_SUCCESS {
                    continue;
                }
                let mut buf = [0 as std::ffi::c_char; 96];
                let name = if (self.name)(dev, buf.as_mut_ptr(), buf.len() as u32) == NVML_SUCCESS {
                    std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
                } else {
                    "NVIDIA".to_string()
                };
                let mut v = 0u32;
                let temp_c = ((self.temp)(dev, NVML_TEMPERATURE_GPU, &mut v) == NVML_SUCCESS).then_some(v as f32).filter(|c| plausible_celsius(*c));
                let power_w = ((self.power)(dev, &mut v) == NVML_SUCCESS).then_some(v as f32 / 1000.0);
                let fan_percent = ((self.fan)(dev, &mut v) == NVML_SUCCESS).then_some(v.min(100) as f32);
                out.push(GpuSensor { name, temp_c, power_w, fan_percent, fan_rpm: None });
            }
        }
        out
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY : appariée à `nvmlInit_v2` réussi dans `load`.
        unsafe {
            (self.shutdown)();
        }
    }
}

// ------------------------------------------------------------------ lecture

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSensor {
    pub name: String,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub fan_percent: Option<f32>,
    pub fan_rpm: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SensorSnapshot {
    pub cpu_temp_c: Option<f32>,
    pub gpus: Vec<GpuSensor>,
    /// Ventilateurs du boîtier et du processeur (carte mère).
    pub fans: Vec<Fan>,
    /// Débit (octets/s) depuis la lecture précédente ; `None` à la première lecture.
    pub net_rx_bps: Option<u64>,
    pub net_tx_bps: Option<u64>,
    /// Cumul depuis le démarrage du système (toutes interfaces sauf boucle locale).
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    /// Activité des disques (octets/s, tous disques physiques) depuis la lecture précédente.
    pub disk_read_bps: Option<u64>,
    pub disk_write_bps: Option<u64>,
}

impl SensorSnapshot {
    pub fn gpu_temp_max(&self) -> Option<f32> {
        self.gpus.iter().filter_map(|g| g.temp_c).reduce(f32::max)
    }

    pub fn gpu_power_total(&self) -> Option<f32> {
        let v: Vec<f32> = self.gpus.iter().filter_map(|g| g.power_w).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    }
}

/// Pourquoi une mesure manque (affiché à la place de la valeur).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// La plateforme ne permet pas cette mesure sans pilote noyau.
    Platform,
    /// Aucun capteur de ce type n'a été trouvé sur cette machine.
    NoSensor,
}

/// Débit entre deux cumuls (octets/s), `None` si le compteur a reculé (interface relancée).
pub fn rate(prev_total: u64, total: u64, secs: f64) -> Option<u64> {
    if secs <= 0.0 || total < prev_total {
        return None;
    }
    Some(((total - prev_total) as f64 / secs).round() as u64)
}

pub struct Sensors {
    nvml: Option<Nvml>,
    networks: Option<sysinfo::Networks>,
    last_net: Option<(Instant, u64, u64)>,
    disks: Option<sysinfo::Disks>,
    last_disk: Option<Instant>,
    #[cfg(target_os = "linux")]
    hwmon_root: PathBuf,
}

impl Default for Sensors {
    fn default() -> Self {
        Self::new()
    }
}

impl Sensors {
    pub fn new() -> Self {
        let nvml = Nvml::load();
        if nvml.is_none() {
            log::debug!("NVML absente : pas de capteurs NVIDIA");
        }
        Self {
            nvml,
            networks: sysinfo::Networks::new_with_refreshed_list().map_err(|e| log::info!("débit réseau non mesurable : {e}")).ok(),
            last_net: None,
            disks: sysinfo::Disks::new_with_refreshed_list_specifics(sysinfo::DiskRefreshKind::nothing().with_io_usage())
                .map_err(|e| log::info!("activité des disques non mesurable : {e}"))
                .ok(),
            last_disk: None,
            #[cfg(target_os = "linux")]
            hwmon_root: PathBuf::from("/sys/class/hwmon"),
        }
    }

    /// Raison de l'absence de la température du processeur, si elle manque.
    pub fn cpu_temp_missing(snap: &SensorSnapshot) -> Option<Missing> {
        match snap.cpu_temp_c {
            Some(_) => None,
            None if cfg!(windows) => Some(Missing::Platform),
            None => Some(Missing::NoSensor),
        }
    }

    pub fn read(&mut self) -> SensorSnapshot {
        let mut snap = SensorSnapshot::default();
        #[cfg(target_os = "linux")]
        {
            for chip in read_hwmon(&self.hwmon_root) {
                match chip.kind {
                    ChipKind::Cpu => {
                        let t = cpu_package_temp(&chip);
                        snap.cpu_temp_c = match (snap.cpu_temp_c, t) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            (a, b) => a.or(b),
                        };
                    }
                    // Les cartes NVIDIA (pilote propriétaire) passent par NVML ; `nouveau`
                    // et les autres pilotes libres par hwmon.
                    ChipKind::Gpu => snap.gpus.push(GpuSensor {
                        name: chip.name.clone(),
                        temp_c: gpu_chip_temp(&chip),
                        power_w: chip.power_w,
                        fan_percent: chip.fan_percent,
                        fan_rpm: chip.fans.first().map(|f| f.rpm),
                    }),
                    ChipKind::Board => snap.fans.extend(chip.fans),
                    ChipKind::Storage => {}
                }
            }
        }
        if let Some(n) = &self.nvml {
            snap.gpus.extend(n.read());
        }
        self.read_disks(&mut snap);
        let (mut rx, mut tx) = (0u64, 0u64);
        let Some(networks) = self.networks.as_mut() else { return snap };
        networks.refresh(true);
        for (name, data) in networks.iter() {
            let name = name.to_string_lossy();
            if name == "lo" || name.starts_with("Loopback") {
                continue;
            }
            rx = rx.saturating_add(data.total_received());
            tx = tx.saturating_add(data.total_transmitted());
        }
        let now = Instant::now();
        if let Some((t, prx, ptx)) = self.last_net {
            let secs = now.duration_since(t).as_secs_f64();
            snap.net_rx_bps = rate(prx, rx, secs);
            snap.net_tx_bps = rate(ptx, tx, secs);
        }
        self.last_net = Some((now, rx, tx));
        snap.net_rx_total = rx;
        snap.net_tx_total = tx;
        snap
    }
}

impl Sensors {
    /// Débit de lecture et d'écriture des disques. Plusieurs volumes d'un même disque
    /// (sous-volumes btrfs de Bazzite, partitions) ne sont comptés qu'une fois.
    fn read_disks(&mut self, snap: &mut SensorSnapshot) {
        let Some(disks) = self.disks.as_mut() else { return };
        disks.refresh_specifics(false, sysinfo::DiskRefreshKind::nothing().with_io_usage());
        let now = Instant::now();
        let prev = self.last_disk.replace(now);
        let mut seen = std::collections::HashSet::new();
        let (mut r, mut w) = (0u64, 0u64);
        for d in disks.iter() {
            if !seen.insert(d.name().to_os_string()) {
                continue;
            }
            let u = d.usage();
            r = r.saturating_add(u.read_bytes);
            w = w.saturating_add(u.written_bytes);
        }
        if let Some(t) = prev {
            let secs = now.duration_since(t).as_secs_f64();
            if secs > 0.0 {
                snap.disk_read_bps = Some((r as f64 / secs).round() as u64);
                snap.disk_write_bps = Some((w as f64 / secs).round() as u64);
            }
        }
    }
}

/// Cumul des capteurs pendant une partie (résumé enregistré avec la session).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SensorAccumulator {
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    power_sum: f64,
    power_n: u32,
    net_first: Option<(u64, u64)>,
    net_last: Option<(u64, u64)>,
    net_n: u32,
}

fn max_opt(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (x, y) => x.or(y),
    }
}

impl SensorAccumulator {
    pub fn add(&mut self, s: &SensorSnapshot) {
        self.cpu_temp_max = max_opt(self.cpu_temp_max, s.cpu_temp_c);
        self.gpu_temp_max = max_opt(self.gpu_temp_max, s.gpu_temp_max());
        if let Some(p) = s.gpu_power_total() {
            self.power_sum += p as f64;
            self.power_n += 1;
        }
        let net = (s.net_rx_total, s.net_tx_total);
        if self.net_first.is_none() {
            self.net_first = Some(net);
        }
        self.net_last = Some(net);
        self.net_n += 1;
    }

    pub fn gpu_power_avg_w(&self) -> Option<f32> {
        (self.power_n > 0).then(|| (self.power_sum / self.power_n as f64) as f32)
    }

    /// Octets échangés pendant la partie ; `None` si un compteur a reculé ou une seule lecture.
    pub fn net_bytes(&self) -> Option<(u64, u64)> {
        let (a, b) = (self.net_first?, self.net_last?);
        if self.net_n < 2 {
            return None;
        }
        Some((b.0.checked_sub(a.0)?, b.1.checked_sub(a.1)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn chip(root: &Path, dir: &str, files: &[(&str, &str)]) {
        let d = root.join(dir);
        fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            fs::write(d.join(f), format!("{v}\n")).unwrap();
        }
    }

    #[test]
    fn reads_intel_amd_and_board_chips() {
        let t = tempfile::tempdir().unwrap();
        chip(t.path(), "hwmon0", &[("name", "coretemp"), ("temp1_input", "64000"), ("temp1_label", "Package id 0"), ("temp2_input", "71000"), ("temp2_label", "Core 0")]);
        chip(
            t.path(),
            "hwmon1",
            &[("name", "amdgpu"), ("temp1_input", "55000"), ("temp1_label", "edge"), ("temp2_input", "80000"), ("temp2_label", "junction"), ("power1_average", "185000000"), ("fan1_input", "1450"), ("pwm1", "102")],
        );
        chip(t.path(), "hwmon2", &[("name", "nct6798"), ("fan1_input", "900"), ("fan2_input", "0"), ("fan3_input", "0"), ("fan3_label", "CPU_OPT"), ("temp1_input", "-273000")]);
        chip(t.path(), "hwmon3", &[("name", "nvme"), ("temp1_input", "41000")]);
        fs::create_dir_all(t.path().join("hwmon4")).unwrap(); // sans `name` : ignorée

        let chips = read_hwmon(t.path());
        assert_eq!(chips.len(), 4);
        assert_eq!(chips[0].kind, ChipKind::Cpu);
        assert_eq!(cpu_package_temp(&chips[0]), Some(64.0), "sonde boîtier préférée au cœur le plus chaud");
        assert_eq!(chips[1].kind, ChipKind::Gpu);
        assert_eq!(gpu_chip_temp(&chips[1]), Some(55.0));
        assert_eq!(chips[1].power_w, Some(185.0));
        assert_eq!(chips[1].fan_percent.map(|p| p.round()), Some(40.0));
        assert_eq!(chips[2].kind, ChipKind::Board);
        assert_eq!(chips[2].fans.iter().map(|f| (f.label.as_str(), f.rpm)).collect::<Vec<_>>(), [("fan1", 900), ("CPU_OPT", 0)], "connecteur vide sans nom ignoré");
        assert!(chips[2].temps.is_empty(), "−273 °C : sonde déconnectée");
        assert_eq!(chips[3].kind, ChipKind::Storage);
    }

    #[test]
    fn ryzen_prefers_tdie_then_tctl() {
        let mk = |labels: &[(&str, f32)]| Chip {
            name: "k10temp".into(),
            kind: ChipKind::Cpu,
            temps: labels.iter().map(|(l, c)| Temp { label: l.to_string(), celsius: *c }).collect(),
            fans: vec![],
            power_w: None,
            fan_percent: None,
        };
        assert_eq!(cpu_package_temp(&mk(&[("Tctl", 80.0), ("Tdie", 70.0)])), Some(70.0));
        assert_eq!(cpu_package_temp(&mk(&[("Tccd1", 66.0), ("Tctl", 68.0)])), Some(68.0));
        assert_eq!(cpu_package_temp(&mk(&[("Tccd1", 66.0), ("Tccd2", 69.0)])), Some(69.0));
        assert_eq!(cpu_package_temp(&mk(&[])), None);
    }

    #[test]
    fn missing_root_reads_nothing() {
        assert!(read_hwmon(Path::new("/nonexistent/hwmon")).is_empty());
    }

    #[test]
    fn rates_and_counter_resets() {
        assert_eq!(rate(1_000, 3_000, 2.0), Some(1_000));
        assert_eq!(rate(3_000, 1_000, 2.0), None);
        assert_eq!(rate(0, 10, 0.0), None);
    }

    #[test]
    fn accumulator_keeps_max_and_average_without_inventing() {
        let mut acc = SensorAccumulator::default();
        let s = |cpu: Option<f32>, gpu: Option<f32>, p: Option<f32>, rx: u64| SensorSnapshot {
            cpu_temp_c: cpu,
            gpus: vec![GpuSensor { temp_c: gpu, power_w: p, ..Default::default() }],
            net_rx_total: rx,
            net_tx_total: rx / 10,
            ..Default::default()
        };
        acc.add(&s(None, Some(60.0), Some(200.0), 1_000));
        assert_eq!(acc.net_bytes(), None, "une seule lecture");
        acc.add(&s(None, Some(72.0), Some(100.0), 6_000));
        acc.add(&s(None, Some(65.0), None, 11_000));
        assert_eq!(acc.cpu_temp_max, None);
        assert_eq!(acc.gpu_temp_max, Some(72.0));
        assert_eq!(acc.gpu_power_avg_w(), Some(150.0));
        assert_eq!(acc.net_bytes(), Some((10_000, 1_000)));
        acc.add(&s(None, None, None, 5));
        assert_eq!(acc.net_bytes(), None, "compteur remis à zéro : pas de cumul faux");
    }

    #[test]
    fn snapshot_helpers() {
        let s = SensorSnapshot {
            gpus: vec![
                GpuSensor { temp_c: Some(50.0), power_w: Some(20.0), ..Default::default() },
                GpuSensor { temp_c: Some(66.0), power_w: None, ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(s.gpu_temp_max(), Some(66.0));
        assert_eq!(s.gpu_power_total(), Some(20.0));
        assert_eq!(SensorSnapshot::default().gpu_power_total(), None);
    }

    /// Lecture réelle (machine de test) : ne doit ni paniquer ni inventer.
    #[test]
    fn live_read_is_safe() {
        let mut s = Sensors::new();
        let a = s.read();
        let b = s.read();
        assert!(a.net_rx_bps.is_none());
        assert!(b.net_rx_total >= a.net_rx_total || b.net_rx_bps.is_none());
        if let Some(t) = b.cpu_temp_c {
            assert!(plausible_celsius(t));
        }
    }
}
