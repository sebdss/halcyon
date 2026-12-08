//! Sessions de jeu (Halcyon 1.5) : historique détaillé, notes par session, lien avec le
//! résumé des performances, et historique des opérations sur les mods.
//!
//! Une partie produit deux enregistrements indépendants, écrits par deux fils différents et
//! dans un ordre quelconque : la session (`play_sessions`, à la fin du suivi du processus)
//! et le résumé des performances (`perf_sessions`, à l'arrêt de la mesure). Le second écrit
//! relie les deux, si leurs périodes se recouvrent pour le même jeu.

use crate::perf::{read_perf_at, PerfSession, PERF_COLUMNS};
use crate::{Database, Result};
use halcyon_core::GameId;
use rusqlite::{params, OptionalExtension};

/// Marge de recouvrement (s) : la mesure démarre au lancement, alors que le début observé
/// d'un jeu lancé par sa plateforme arrive quelques secondes ou minutes plus tard.
const LINK_SLACK_SECS: i64 = 180;

/// Une session de jeu avec ses éventuelles mesures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameSession {
    pub id: i64,
    pub game_id: GameId,
    pub game_name: String,
    pub started_at: i64,
    pub duration_secs: u64,
    pub notes: String,
    /// `None` si aucune mesure n'a été faite (historique désactivé, partie trop courte…).
    pub perf: Option<PerfSession>,
}

/// Filtre de l'historique des sessions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionFilter {
    pub game: Option<GameId>,
    /// Bornes Unix incluses sur le début de la session.
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub limit: usize,
}

/// Opération sur un mod, conservée dans l'historique du jeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModAction {
    Imported,
    Removed,
    Enabled,
    Disabled,
    Deployed,
    Undeployed,
    ProfileSaved,
    ProfileApplied,
    ProfileImported,
    ProfileExported,
}

impl ModAction {
    pub fn key(self) -> &'static str {
        match self {
            ModAction::Imported => "imported",
            ModAction::Removed => "removed",
            ModAction::Enabled => "enabled",
            ModAction::Disabled => "disabled",
            ModAction::Deployed => "deployed",
            ModAction::Undeployed => "undeployed",
            ModAction::ProfileSaved => "profile-saved",
            ModAction::ProfileApplied => "profile-applied",
            ModAction::ProfileImported => "profile-imported",
            ModAction::ProfileExported => "profile-exported",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Some(match s {
            "imported" => ModAction::Imported,
            "removed" => ModAction::Removed,
            "enabled" => ModAction::Enabled,
            "disabled" => ModAction::Disabled,
            "deployed" => ModAction::Deployed,
            "undeployed" => ModAction::Undeployed,
            "profile-saved" => ModAction::ProfileSaved,
            "profile-applied" => ModAction::ProfileApplied,
            "profile-imported" => ModAction::ProfileImported,
            "profile-exported" => ModAction::ProfileExported,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModEvent {
    pub game_id: GameId,
    pub at: i64,
    pub action: ModAction,
    pub mod_name: String,
    pub detail: String,
}

/// Événements conservés par jeu.
const MOD_HISTORY_KEEP: i64 = 500;

impl Database {
    /// Relie un résumé de performances fraîchement écrit à la session de jeu qu'il recouvre.
    pub(crate) fn link_perf_to_play(&self, perf_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE play_sessions SET perf_id = ?1 WHERE id = (
                 SELECT s.id FROM play_sessions s, perf_sessions p
                 WHERE p.id = ?1 AND s.game_id = p.game_id AND s.perf_id IS NULL
                   AND s.started_at <= p.started_at + p.duration_secs + ?2
                   AND s.started_at + s.duration_secs >= p.started_at - ?2
                 ORDER BY ABS(s.started_at - p.started_at) LIMIT 1)",
            params![perf_id, LINK_SLACK_SECS],
        )?;
        Ok(())
    }

    /// Relie une session de jeu fraîchement écrite au résumé de performances qu'elle recouvre.
    pub(crate) fn link_play_to_perf(&self, play_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE play_sessions SET perf_id = (
                 SELECT p.id FROM perf_sessions p, play_sessions s
                 WHERE s.id = ?1 AND p.game_id = s.game_id
                   AND p.id NOT IN (SELECT perf_id FROM play_sessions WHERE perf_id IS NOT NULL)
                   AND s.started_at <= p.started_at + p.duration_secs + ?2
                   AND s.started_at + s.duration_secs >= p.started_at - ?2
                 ORDER BY ABS(s.started_at - p.started_at) LIMIT 1)
             WHERE id = ?1 AND perf_id IS NULL",
            params![play_id, LINK_SLACK_SECS],
        )?;
        Ok(())
    }

    /// Historique des sessions, les plus récentes en premier.
    pub fn game_sessions(&self, f: &SessionFilter) -> Result<Vec<GameSession>> {
        let limit = if f.limit == 0 { 500 } else { f.limit } as i64;
        let sql = format!(
            "SELECT s.id, s.game_id, g.name, s.started_at, s.duration_secs, s.notes, p.{cols}
             FROM play_sessions s
             JOIN games g ON g.id = s.game_id
             LEFT JOIN perf_sessions p ON p.id = s.perf_id
             WHERE (?1 IS NULL OR s.game_id = ?1) AND (?2 IS NULL OR s.started_at >= ?2) AND (?3 IS NULL OR s.started_at <= ?3)
             ORDER BY s.started_at DESC, s.id DESC LIMIT ?4",
            cols = PERF_COLUMNS.replace(", ", ", p.")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![f.game, f.since, f.until, limit], read_session)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Une session par identifiant.
    pub fn game_session(&self, id: i64) -> Result<Option<GameSession>> {
        let sql = format!(
            "SELECT s.id, s.game_id, g.name, s.started_at, s.duration_secs, s.notes, p.{cols}
             FROM play_sessions s JOIN games g ON g.id = s.game_id
             LEFT JOIN perf_sessions p ON p.id = s.perf_id WHERE s.id = ?1",
            cols = PERF_COLUMNS.replace(", ", ", p.")
        );
        Ok(self.conn.query_row(&sql, [id], read_session).optional()?)
    }

    /// Dernière session enregistrée (« Reprendre » de l'accueil, bilan de fin de partie).
    pub fn last_game_session(&self) -> Result<Option<GameSession>> {
        Ok(self.game_sessions(&SessionFilter { limit: 1, ..Default::default() })?.into_iter().next())
    }

    /// Notes personnelles d'une session (texte libre, espaces de bord retirés).
    pub fn set_session_notes(&self, id: i64, notes: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE play_sessions SET notes = ?2 WHERE id = ?1", params![id, notes.trim()])? == 1)
    }

    // ------------------------------------------------------------ historique des mods

    pub fn record_mod_event(&self, e: &ModEvent) -> Result<()> {
        self.conn.execute(
            "INSERT INTO mod_history (game_id, at, action, mod_name, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![e.game_id, e.at, e.action.key(), e.mod_name, e.detail],
        )?;
        self.conn.execute(
            "DELETE FROM mod_history WHERE game_id = ?1 AND id NOT IN (SELECT id FROM mod_history WHERE game_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2)",
            params![e.game_id, MOD_HISTORY_KEEP],
        )?;
        Ok(())
    }

    /// Historique des mods d'un jeu, le plus récent en premier. Les actions inconnues
    /// (écrites par une version plus récente) sont ignorées.
    pub fn mod_history(&self, game: GameId, limit: usize) -> Result<Vec<ModEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT game_id, at, action, mod_name, detail FROM mod_history WHERE game_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![game, limit as i64], |r| {
            Ok((r.get::<_, GameId>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (game_id, at, action, mod_name, detail) = row?;
            if let Some(action) = ModAction::from_key(&action) {
                out.push(ModEvent { game_id, at, action, mod_name, detail });
            }
        }
        Ok(out)
    }
}

fn read_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<GameSession> {
    let perf_id: Option<i64> = r.get(6)?;
    Ok(GameSession {
        id: r.get(0)?,
        game_id: r.get(1)?,
        game_name: r.get(2)?,
        started_at: r.get(3)?,
        duration_secs: r.get::<_, i64>(4)?.max(0) as u64,
        notes: r.get(5)?,
        perf: match perf_id {
            Some(_) => Some(read_perf_at(r, 6)?.perf),
            None => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use halcyon_core::{DiscoveredGame, GameSource, ScanReport};

    fn db_with_games() -> (Database, GameId, GameId) {
        let mut db = Database::open_in_memory().unwrap();
        let games = vec![DiscoveredGame::new("1", "Alpha"), DiscoveredGame::new("2", "Beta")];
        db.merge_scan(GameSource::Steam, &ScanReport { games, warnings: vec![], complete: true }).unwrap();
        let all = db.load_games().unwrap();
        let id = |n: &str| all.iter().find(|g| g.name == n).unwrap().id;
        (db, id("Alpha"), id("Beta"))
    }

    fn perf(game: GameId, started_at: i64, duration_secs: u64) -> PerfSession {
        PerfSession { game_id: game, started_at, duration_secs, samples: 10, cpu_avg: 30.0, ..Default::default() }
    }

    #[test]
    fn perf_written_after_session_is_linked() {
        let (db, a, _) = db_with_games();
        db.record_session(a, 1_000, 3_600).unwrap();
        db.record_perf_session(&perf(a, 990, 3_610)).unwrap();
        let s = db.last_game_session().unwrap().unwrap();
        assert_eq!(s.game_name, "Alpha");
        assert_eq!(s.perf.as_ref().map(|p| p.cpu_avg), Some(30.0));
    }

    #[test]
    fn session_written_after_perf_is_linked() {
        let (db, a, _) = db_with_games();
        // Jeu lancé par sa plateforme : détecté 90 s après le début de la mesure.
        db.record_perf_session(&perf(a, 1_000, 1_800)).unwrap();
        db.record_session(a, 1_090, 1_700).unwrap();
        assert!(db.last_game_session().unwrap().unwrap().perf.is_some());
    }

    #[test]
    fn no_link_across_games_or_distant_times() {
        let (db, a, b) = db_with_games();
        db.record_perf_session(&perf(b, 1_000, 600)).unwrap();
        db.record_perf_session(&perf(a, 50_000, 600)).unwrap();
        db.record_session(a, 1_000, 600).unwrap();
        assert!(db.last_game_session().unwrap().unwrap().perf.is_none());
    }

    #[test]
    fn one_perf_links_one_session() {
        let (db, a, _) = db_with_games();
        db.record_perf_session(&perf(a, 1_000, 600)).unwrap();
        db.record_session(a, 1_000, 600).unwrap();
        db.record_session(a, 1_050, 500).unwrap();
        let all = db.game_sessions(&SessionFilter::default()).unwrap();
        assert_eq!(all.iter().filter(|s| s.perf.is_some()).count(), 1);
    }

    #[test]
    fn filters_and_notes() {
        let (db, a, b) = db_with_games();
        db.record_session(a, 100, 60).unwrap();
        db.record_session(b, 200, 60).unwrap();
        db.record_session(a, 300, 60).unwrap();
        let only_a = db.game_sessions(&SessionFilter { game: Some(a), ..Default::default() }).unwrap();
        assert_eq!(only_a.iter().map(|s| s.started_at).collect::<Vec<_>>(), vec![300, 100]);
        let window = db.game_sessions(&SessionFilter { since: Some(150), until: Some(250), ..Default::default() }).unwrap();
        assert_eq!(window.len(), 1);
        assert_eq!(window[0].game_id, b);
        let id = only_a[0].id;
        assert!(db.set_session_notes(id, "  Boss final battu  ").unwrap());
        assert_eq!(db.game_session(id).unwrap().unwrap().notes, "Boss final battu");
        assert!(!db.set_session_notes(9_999, "x").unwrap());
    }

    #[test]
    fn mod_history_round_trip_and_unknown_actions() {
        let (db, a, _) = db_with_games();
        for (i, action) in [ModAction::Imported, ModAction::Enabled, ModAction::Deployed].into_iter().enumerate() {
            db.record_mod_event(&ModEvent { game_id: a, at: i as i64, action, mod_name: "SkyUI".into(), detail: String::new() }).unwrap();
        }
        db.conn.execute("INSERT INTO mod_history (game_id, at, action) VALUES (?1, 99, 'futur')", [a]).unwrap();
        let h = db.mod_history(a, 10).unwrap();
        assert_eq!(h.iter().map(|e| e.action).collect::<Vec<_>>(), vec![ModAction::Deployed, ModAction::Enabled, ModAction::Imported]);
        for a in [ModAction::ProfileExported, ModAction::Undeployed] {
            assert_eq!(ModAction::from_key(a.key()), Some(a));
        }
    }

    #[test]
    fn v7_database_upgrades_without_rewriting() {
        // Une base 1.0.x garde ses sessions ; elles apparaissent sans notes ni mesures.
        let (db, a, _) = db_with_games();
        db.conn.execute("INSERT INTO play_sessions (game_id, started_at, duration_secs) VALUES (?1, 5, 60)", [a]).unwrap();
        let s = db.last_game_session().unwrap().unwrap();
        assert_eq!((s.notes.as_str(), s.perf.is_none()), ("", true));
    }
}
