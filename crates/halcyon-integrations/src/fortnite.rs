//! Statistiques Fortnite Battle Royale d'un compte (Halcyon 1.5.1), par fortnite-api.com.
//!
//! Epic ne publie pas d'API de statistiques des joueurs : fortnite-api.com (service
//! communautaire, non officiel) les lit sur les serveurs du jeu et les expose avec une clé
//! gratuite (dash.fortnite-api.com, connexion par Discord). Seuls le pseudo Epic et la clé sont
//! envoyés ; la clé passe dans un en-tête, jamais dans l'URL.
//!
//! Le joueur doit avoir activé, dans Fortnite, *Paramètres › Compte et confidentialité ›
//! Statistiques de jeu publiques*. Sinon le service répond que les statistiques sont privées :
//! Halcyon le dit, sans rien afficher d'inventé.

use crate::artwork::{Downloader, FetchError};
use crate::url::encode;
use serde_json::Value;

const API: &str = "https://fortnite-api.com/v2/stats/br/v2";

/// Période des statistiques.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Lifetime,
    Season,
}

impl Window {
    fn param(self) -> &'static str {
        match self {
            Window::Lifetime => "lifetime",
            Window::Season => "season",
        }
    }
}

/// Plateforme du compte recherché (`epic` : compte Epic, PC compris).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountType {
    Epic,
    Psn,
    Xbl,
}

impl AccountType {
    pub fn from_key(s: &str) -> Self {
        match s {
            "psn" => AccountType::Psn,
            "xbl" => AccountType::Xbl,
            _ => AccountType::Epic,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            AccountType::Epic => "epic",
            AccountType::Psn => "psn",
            AccountType::Xbl => "xbl",
        }
    }
}

/// Mode de jeu, dans l'ordre d'affichage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Overall,
    Solo,
    Duo,
    Trio,
    Squad,
    Ltm,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Overall, Mode::Solo, Mode::Duo, Mode::Trio, Mode::Squad, Mode::Ltm];

    fn field(self) -> &'static str {
        match self {
            Mode::Overall => "overall",
            Mode::Solo => "solo",
            Mode::Duo => "duo",
            Mode::Trio => "trio",
            Mode::Squad => "squad",
            Mode::Ltm => "ltm",
        }
    }
}

/// Chiffres d'un mode. Les classements (top 3, 10, 25…) dépendent du mode : absents = `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModeStats {
    pub wins: u64,
    pub matches: u64,
    pub kills: u64,
    pub deaths: u64,
    pub kd: f64,
    pub win_rate: f64,
    pub kills_per_match: f64,
    pub minutes_played: u64,
    pub players_outlived: u64,
    pub top3: Option<u64>,
    pub top5: Option<u64>,
    pub top6: Option<u64>,
    pub top10: Option<u64>,
    pub top12: Option<u64>,
    pub top25: Option<u64>,
    /// Date de la dernière partie prise en compte (ISO 8601), si fournie.
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub account_id: String,
    pub account_name: String,
    pub battle_pass_level: Option<u64>,
    pub battle_pass_progress: Option<u64>,
    /// Tous périphériques confondus, modes présents seulement.
    pub modes: Vec<(Mode, ModeStats)>,
}

impl Stats {
    pub fn mode(&self, m: Mode) -> Option<&ModeStats> {
        self.modes.iter().find(|(k, _)| *k == m).map(|(_, s)| s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Clé refusée par fortnite-api.com (absente, erronée ou révoquée).
    InvalidKey,
    /// « Statistiques de jeu publiques » désactivées dans Fortnite.
    Private,
    /// Aucun compte de ce nom sur cette plateforme.
    NotFound,
    /// Le compte existe mais n'a pas de statistiques pour cette période.
    NoStats,
    RateLimited,
    Network(String),
    Other(String),
}

fn u(v: &Value, k: &str) -> Option<u64> {
    v.get(k).and_then(Value::as_u64)
}

fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(0.0)
}

fn mode_stats(v: &Value) -> Option<ModeStats> {
    // Un mode sans parties n'apporte rien (et le service peut le renvoyer à zéro).
    let matches = u(v, "matches")?;
    Some(ModeStats {
        wins: u(v, "wins").unwrap_or(0),
        matches,
        kills: u(v, "kills").unwrap_or(0),
        deaths: u(v, "deaths").unwrap_or(0),
        kd: f(v, "kd"),
        win_rate: f(v, "winRate"),
        kills_per_match: f(v, "killsPerMatch"),
        minutes_played: u(v, "minutesPlayed").unwrap_or(0),
        players_outlived: u(v, "playersOutlived").unwrap_or(0),
        top3: u(v, "top3"),
        top5: u(v, "top5"),
        top6: u(v, "top6"),
        top10: u(v, "top10"),
        top12: u(v, "top12"),
        top25: u(v, "top25"),
        last_modified: v.get("lastModified").and_then(Value::as_str).map(str::to_string),
    })
}

/// Interprète une réponse (code HTTP et corps).
pub fn parse(status: u16, body: &Value) -> Result<Stats, Error> {
    let message = body.get("error").and_then(Value::as_str).unwrap_or("").to_lowercase();
    match status {
        200 => {}
        401 => return Err(Error::InvalidKey),
        403 if message.contains("public") || message.contains("private") => return Err(Error::Private),
        403 => return Err(Error::InvalidKey),
        404 if message.contains("stats") => return Err(Error::NoStats),
        404 => return Err(Error::NotFound),
        429 => return Err(Error::RateLimited),
        s => return Err(Error::Other(if message.is_empty() { format!("HTTP {s}") } else { format!("HTTP {s} : {message}") })),
    }
    let data = body.get("data").ok_or_else(|| Error::Other(tr!("réponse sans données")))?;
    let all = data.get("stats").and_then(|s| s.get("all"));
    let modes: Vec<(Mode, ModeStats)> = match all {
        Some(all) => Mode::ALL.iter().filter_map(|m| Some((*m, mode_stats(all.get(m.field())?)?))).filter(|(_, s)| s.matches > 0).collect(),
        None => Vec::new(),
    };
    if modes.is_empty() {
        return Err(Error::NoStats);
    }
    let account = data.get("account");
    let bp = data.get("battlePass");
    Ok(Stats {
        account_id: account.and_then(|a| a.get("id")).and_then(Value::as_str).unwrap_or_default().to_string(),
        account_name: account.and_then(|a| a.get("name")).and_then(Value::as_str).unwrap_or_default().to_string(),
        battle_pass_level: bp.and_then(|b| u(b, "level")),
        battle_pass_progress: bp.and_then(|b| u(b, "progress")),
        modes,
    })
}

/// Interroge fortnite-api.com (bloquant : à appeler depuis un fil de fond).
pub fn fetch(dl: &Downloader, key: &str, name: &str, account: AccountType, window: Window) -> Result<Stats, Error> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::InvalidKey);
    }
    let url = format!("{API}?name={}&accountType={}&timeWindow={}", encode(name.trim()), account.key(), window.param());
    match dl.get_json_status(&url, &[("Authorization", key)]) {
        Ok((status, body)) => parse(status, &body),
        Err(FetchError::Network(e)) => Err(Error::Network(e)),
        Err(FetchError::Unavailable(e)) => Err(Error::Other(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "status": 200,
            "data": {
                "account": { "id": "abc123", "name": "Sebi" },
                "battlePass": { "level": 87, "progress": 42 },
                "image": null,
                "stats": {
                    "all": {
                        "overall": { "score": 1, "wins": 120, "top3": 300, "top5": 340, "top6": 350, "top10": 500, "top12": 520, "top25": 800,
                                     "kills": 4000, "killsPerMin": 0.2, "killsPerMatch": 2.5, "deaths": 1480, "kd": 2.7,
                                     "matches": 1600, "winRate": 7.5, "minutesPlayed": 20000, "playersOutlived": 50000,
                                     "lastModified": "2026-12-07T21:04:00Z" },
                        "solo": { "wins": 20, "top10": 90, "top25": 200, "kills": 900, "killsPerMatch": 2.25, "deaths": 380,
                                  "kd": 2.37, "matches": 400, "winRate": 5.0, "minutesPlayed": 5000, "playersOutlived": 9000 },
                        "duo": null,
                        "trio": { "wins": 0, "kills": 0, "deaths": 0, "kd": 0, "matches": 0, "winRate": 0, "minutesPlayed": 0 },
                        "squad": { "wins": 100, "top3": 210, "top6": 300, "kills": 3100, "killsPerMatch": 2.6, "deaths": 1100,
                                   "kd": 2.82, "matches": 1200, "winRate": 8.33, "minutesPlayed": 15000 },
                        "ltm": null
                    },
                    "keyboardMouse": null, "gamepad": null, "touch": null
                }
            }
        })
    }

    #[test]
    fn parses_account_and_modes() {
        let s = parse(200, &sample()).unwrap();
        assert_eq!((s.account_name.as_str(), s.battle_pass_level), ("Sebi", Some(87)));
        assert_eq!(s.modes.iter().map(|m| m.0).collect::<Vec<_>>(), vec![Mode::Overall, Mode::Solo, Mode::Squad], "modes vides ou sans parties ignorés");
        let o = s.mode(Mode::Overall).unwrap();
        assert_eq!((o.wins, o.kills, o.matches, o.top10), (120, 4000, 1600, Some(500)));
        assert!((o.kd - 2.7).abs() < 1e-9);
        assert_eq!(o.last_modified.as_deref(), Some("2026-12-07T21:04:00Z"));
        let solo = s.mode(Mode::Solo).unwrap();
        assert_eq!((solo.top3, solo.top25), (None, Some(200)), "classements propres à chaque mode");
    }

    #[test]
    fn explains_refusals() {
        assert_eq!(parse(403, &json!({"status": 403, "error": "the requested account's stats are not public"})), Err(Error::Private));
        assert_eq!(parse(401, &json!({"status": 401, "error": "invalid api key"})), Err(Error::InvalidKey));
        assert_eq!(parse(403, &json!({"status": 403, "error": "missing or invalid api key"})), Err(Error::InvalidKey));
        assert_eq!(parse(404, &json!({"status": 404, "error": "the requested account does not exist"})), Err(Error::NotFound));
        assert_eq!(parse(404, &json!({"status": 404, "error": "the requested account has no stats"})), Err(Error::NoStats));
        assert_eq!(parse(429, &Value::Null), Err(Error::RateLimited));
        assert!(matches!(parse(500, &Value::Null), Err(Error::Other(_))));
    }

    #[test]
    fn no_data_is_never_zeroes() {
        assert_eq!(parse(200, &json!({"status": 200, "data": {"account": {"id": "x", "name": "y"}, "stats": {"all": null}}})), Err(Error::NoStats));
        assert!(matches!(parse(200, &json!({"status": 200})), Err(Error::Other(_))));
    }

    #[test]
    fn key_is_required() {
        assert_eq!(fetch(&Downloader::new(), "  ", "Sebi", AccountType::Epic, Window::Lifetime), Err(Error::InvalidKey));
        assert_eq!(AccountType::from_key("psn").key(), "psn");
        assert_eq!(AccountType::from_key("?"), AccountType::Epic);
    }
}
