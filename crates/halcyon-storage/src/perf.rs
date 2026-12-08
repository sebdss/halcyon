//! Historique des performances (Performance Center) : un résumé par partie.

use crate::{Database, Result};
use halcyon_core::GameId;
use rusqlite::params;

/// Résumé mesuré d'une partie (système entier : processeur, mémoire, carte graphique).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerfSession {
    pub game_id: GameId,
    pub started_at: i64,
    pub duration_secs: u64,
    pub samples: u32,
    pub cpu_avg: f32,
    pub cpu_max: f32,
    pub ram_avg_mb: u64,
    pub ram_max_mb: u64,
    pub ram_total_mb: u64,
    /// Absent si la carte graphique n'expose pas son taux d'utilisation.
    pub gpu_avg: Option<f32>,
    pub gpu_max: Option<f32>,
    pub vram_max_mb: Option<u64>,
    /// Capteurs (1.5) : `None` = non mesuré sur cette machine, jamais estimé.
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub gpu_power_avg_w: Option<f32>,
    /// Octets reçus / envoyés pendant la partie (toutes interfaces).
    pub net_rx_bytes: Option<u64>,
    pub net_tx_bytes: Option<u64>,
    /// FPS lus dans un journal MangoHud / PresentMon de la partie.
    pub fps_avg: Option<f32>,
    pub fps_low1: Option<f32>,
    pub fps_low01: Option<f32>,
    /// Journal d'images d'où viennent les FPS.
    pub frame_log: Option<String>,
}

/// Une partie mesurée, avec son identifiant en base.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredPerfSession {
    pub id: i64,
    pub perf: PerfSession,
}

/// Parties conservées par jeu (les plus anciennes sont purgées).
const KEEP_PER_GAME: i64 = 50;

impl Database {
    /// Enregistre le résumé d'une partie et le relie à la session de jeu correspondante si
    /// elle est déjà enregistrée. Renvoie l'identifiant du résumé.
    pub fn record_perf_session(&self, p: &PerfSession) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO perf_sessions (game_id, started_at, duration_secs, samples, cpu_avg, cpu_max, ram_avg_mb, ram_max_mb, ram_total_mb, gpu_avg, gpu_max, vram_max_mb,
                                        cpu_temp_max, gpu_temp_max, gpu_power_avg_w, net_rx_bytes, net_tx_bytes, fps_avg, fps_low1, fps_low01, frame_log)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                p.game_id,
                p.started_at,
                p.duration_secs as i64,
                p.samples,
                p.cpu_avg,
                p.cpu_max,
                p.ram_avg_mb as i64,
                p.ram_max_mb as i64,
                p.ram_total_mb as i64,
                p.gpu_avg,
                p.gpu_max,
                p.vram_max_mb.map(|v| v as i64),
                p.cpu_temp_max,
                p.gpu_temp_max,
                p.gpu_power_avg_w,
                p.net_rx_bytes.map(|v| v.min(i64::MAX as u64) as i64),
                p.net_tx_bytes.map(|v| v.min(i64::MAX as u64) as i64),
                p.fps_avg,
                p.fps_low1,
                p.fps_low01,
                p.frame_log
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute(
            "DELETE FROM perf_sessions WHERE game_id = ?1 AND id NOT IN (SELECT id FROM perf_sessions WHERE game_id = ?1 ORDER BY started_at DESC LIMIT ?2)",
            params![p.game_id, KEEP_PER_GAME],
        )?;
        self.link_perf_to_play(id)?;
        Ok(id)
    }

    /// Ajoute les FPS lus après coup dans un journal d'images (MangoHud écrit son fichier
    /// à la fermeture du jeu, après le résumé).
    pub fn set_perf_fps(&self, id: i64, fps_avg: f32, low1: f32, low01: f32, frame_log: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE perf_sessions SET fps_avg = ?2, fps_low1 = ?3, fps_low01 = ?4, frame_log = ?5 WHERE id = ?1",
            params![id, fps_avg, low1, low01, frame_log],
        )?;
        Ok(())
    }

    /// Résumé d'une partie par identifiant.
    pub fn perf_session(&self, id: i64) -> Result<Option<PerfSession>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {PERF_COLUMNS} FROM perf_sessions WHERE id = ?1"))?;
        let mut rows = stmt.query_map([id], read_perf)?;
        Ok(rows.next().transpose()?.map(|s| s.perf))
    }

    /// Dernières parties mesurées, toutes ou pour un jeu, les plus récentes en premier.
    pub fn perf_sessions(&self, game: Option<GameId>, limit: usize) -> Result<Vec<PerfSession>> {
        Ok(self.perf_sessions_with_id(game, limit)?.into_iter().map(|s| s.perf).collect())
    }

    /// Comme [`Database::perf_sessions`], avec l'identifiant de chaque résumé.
    pub fn perf_sessions_with_id(&self, game: Option<GameId>, limit: usize) -> Result<Vec<StoredPerfSession>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {PERF_COLUMNS} FROM perf_sessions WHERE (?1 IS NULL OR game_id = ?1) ORDER BY started_at DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![game, limit as i64], read_perf)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

pub(crate) const PERF_COLUMNS: &str = "id, game_id, started_at, duration_secs, samples, cpu_avg, cpu_max, ram_avg_mb, ram_max_mb, ram_total_mb, gpu_avg, gpu_max, vram_max_mb, \
     cpu_temp_max, gpu_temp_max, gpu_power_avg_w, net_rx_bytes, net_tx_bytes, fps_avg, fps_low1, fps_low01, frame_log";

fn nonneg(v: i64) -> u64 {
    v.max(0) as u64
}

/// Lit une ligne sélectionnée avec [`PERF_COLUMNS`] à partir de la colonne `0`.
pub(crate) fn read_perf(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredPerfSession> {
    read_perf_at(r, 0)
}

/// Lit une ligne sélectionnée avec [`PERF_COLUMNS`] à partir de la colonne `o`.
pub(crate) fn read_perf_at(r: &rusqlite::Row<'_>, o: usize) -> rusqlite::Result<StoredPerfSession> {
    Ok(StoredPerfSession {
        id: r.get(o)?,
        perf: PerfSession {
            game_id: r.get(o + 1)?,
            started_at: r.get(o + 2)?,
            duration_secs: nonneg(r.get(o + 3)?),
            samples: r.get(o + 4)?,
            cpu_avg: r.get(o + 5)?,
            cpu_max: r.get(o + 6)?,
            ram_avg_mb: nonneg(r.get(o + 7)?),
            ram_max_mb: nonneg(r.get(o + 8)?),
            ram_total_mb: nonneg(r.get(o + 9)?),
            gpu_avg: r.get(o + 10)?,
            gpu_max: r.get(o + 11)?,
            vram_max_mb: r.get::<_, Option<i64>>(o + 12)?.map(nonneg),
            cpu_temp_max: r.get(o + 13)?,
            gpu_temp_max: r.get(o + 14)?,
            gpu_power_avg_w: r.get(o + 15)?,
            net_rx_bytes: r.get::<_, Option<i64>>(o + 16)?.map(nonneg),
            net_tx_bytes: r.get::<_, Option<i64>>(o + 17)?.map(nonneg),
            fps_avg: r.get(o + 18)?,
            fps_low1: r.get(o + 19)?,
            fps_low01: r.get(o + 20)?,
            frame_log: r.get(o + 21)?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use halcyon_core::{DiscoveredGame, GameSource, ScanReport};

    #[test]
    fn records_lists_and_purges() {
        let mut db = Database::open_in_memory().unwrap();
        db.merge_scan(GameSource::Steam, &ScanReport { games: vec![DiscoveredGame::new("1", "A")], warnings: vec![], complete: true }).unwrap();
        let id = db.load_games().unwrap()[0].id;
        for i in 0..(KEEP_PER_GAME + 5) {
            let p = PerfSession { game_id: id, started_at: i, duration_secs: 600, samples: 60, cpu_avg: 40.0, cpu_max: 80.0, ram_avg_mb: 8000, ram_max_mb: 9000, ram_total_mb: 16000, gpu_avg: Some(70.0), gpu_max: Some(99.0), vram_max_mb: None, ..Default::default() };
            db.record_perf_session(&p).unwrap();
        }
        let all = db.perf_sessions(None, 500).unwrap();
        assert_eq!(all.len() as i64, KEEP_PER_GAME);
        assert_eq!(all[0].started_at, KEEP_PER_GAME + 4, "les plus récentes d'abord");
        assert_eq!(all[0].gpu_avg, Some(70.0));
        assert_eq!(db.perf_sessions(Some(id + 1), 10).unwrap().len(), 0);
        assert_eq!(all[0].cpu_temp_max, None, "capteur absent : jamais de valeur inventée");
    }

    #[test]
    fn sensors_and_fps_round_trip() {
        let mut db = Database::open_in_memory().unwrap();
        db.merge_scan(GameSource::Steam, &ScanReport { games: vec![DiscoveredGame::new("1", "A")], warnings: vec![], complete: true }).unwrap();
        let game = db.load_games().unwrap()[0].id;
        let p = PerfSession { game_id: game, started_at: 100, duration_secs: 60, samples: 6, cpu_temp_max: Some(71.5), net_rx_bytes: Some(5_000_000_000), ..Default::default() };
        let id = db.record_perf_session(&p).unwrap();
        db.set_perf_fps(id, 143.2, 98.0, 61.5, "/tmp/game.csv").unwrap();
        let got = db.perf_session(id).unwrap().unwrap();
        assert_eq!(got.cpu_temp_max, Some(71.5));
        assert_eq!(got.gpu_temp_max, None);
        assert_eq!(got.net_rx_bytes, Some(5_000_000_000));
        assert_eq!(got.fps_low01, Some(61.5));
        assert_eq!(got.frame_log.as_deref(), Some("/tmp/game.csv"));
        assert!(db.perf_session(id + 99).unwrap().is_none());
    }
}
