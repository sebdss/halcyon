//! Téléchargement des visuels manquants (fonction **en ligne**, désactivable).
//!
//! Les images sont écrites dans le cache local puis référencées en base :
//! elles restent disponibles hors ligne ensuite.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Échec d'un téléchargement : le réseau (à retenter plus tard) ou la ressource (inutile d'insister).
#[derive(Debug)]
pub enum FetchError {
    Network(String),
    Unavailable(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "{}", tr!("réseau : {e}", e = e)),
            Self::Unavailable(e) => write!(f, "indisponible : {e}"),
        }
    }
}

fn classify(e: ureq::Error) -> FetchError {
    match e {
        ureq::Error::StatusCode(401) | ureq::Error::StatusCode(403) => {
            FetchError::Unavailable(tr!("accès refusé (clé d'API invalide ou profil privé)"))
        }
        ureq::Error::StatusCode(429) => FetchError::Network(tr!("trop de requêtes, réessai plus tard")),
        ureq::Error::StatusCode(code) => FetchError::Unavailable(format!("HTTP {code}")),
        other => FetchError::Network(other.to_string()),
    }
}

pub struct Downloader {
    agent: ureq::Agent,
}

impl Default for Downloader {
    fn default() -> Self {
        Self::new()
    }
}

impl Downloader {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(concat!("Halcyon/", env!("CARGO_PKG_VERSION")))
            .build();
        Self { agent: ureq::Agent::new_with_config(config) }
    }

    /// Requête GET renvoyant du JSON.
    pub fn get_json(&self, url: &str) -> Result<serde_json::Value, FetchError> {
        self.get_json_with(url, &[])
    }

    /// Requête GET avec en-têtes (clé d'API transmise dans un en-tête, jamais dans l'URL).
    pub fn get_json_with(&self, url: &str, headers: &[(&str, &str)]) -> Result<serde_json::Value, FetchError> {
        let mut req = self.agent.get(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut resp = req.call().map_err(classify)?;
        let bytes = resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(classify)?;
        serde_json::from_slice(&bytes).map_err(|e| FetchError::Unavailable(tr!("JSON invalide : {e}", e = e)))
    }

    /// GET renvoyant le code HTTP et le JSON, même en cas d'erreur (API qui expliquent leurs
    /// refus dans le corps de la réponse : profil privé, clé invalide…).
    pub fn get_json_status(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, serde_json::Value), FetchError> {
        let mut req = self.agent.get(url).config().http_status_as_error(false).build();
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut resp = req.call().map_err(classify)?;
        let status = resp.status().as_u16();
        let bytes = resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(classify)?;
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        Ok((status, json))
    }

    /// POST de formulaire renvoyant du JSON (API publiques de Steam).
    pub fn post_form_json(&self, url: &str, form: &[(String, String)]) -> Result<serde_json::Value, FetchError> {
        let body = form.iter().map(|(k, v)| format!("{}={}", crate::url::encode(k), crate::url::encode(v))).collect::<Vec<_>>().join("&");
        let mut resp = self.agent.post(url).header("Content-Type", "application/x-www-form-urlencoded").send(body).map_err(classify)?;
        let bytes = resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(classify)?;
        serde_json::from_slice(&bytes).map_err(|e| FetchError::Unavailable(tr!("JSON invalide : {e}", e = e)))
    }

    /// Télécharge un fichier quelconque (icônes, captures) vers `dest`.
    pub fn fetch_to(&self, url: &str, dest: &Path) -> Result<(), FetchError> {
        let mut resp = self.agent.get(url).call().map_err(classify)?;
        let bytes = resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(classify)?;
        let tmp = dest.with_extension("part");
        std::fs::write(&tmp, &bytes).map_err(|e| FetchError::Network(tr!("écriture : {e}", e = e)))?;
        std::fs::rename(&tmp, dest).map_err(|e| FetchError::Network(tr!("écriture : {e}", e = e)))
    }

    /// Télécharge `url` vers `dest` seulement s'il a changé depuis `etag` (en-tête
    /// `If-None-Match`). `Ok(None)` : inchangé ; `Ok(Some(etag))` : fichier écrit.
    pub fn fetch_if_changed(&self, url: &str, dest: &Path, etag: Option<&str>, max: u64) -> Result<Option<String>, FetchError> {
        let mut req = self.agent.get(url);
        if let Some(e) = etag.filter(|e| !e.is_empty()) {
            req = req.header("If-None-Match", e);
        }
        let mut resp = req.call().map_err(classify)?;
        if resp.status().as_u16() == 304 {
            return Ok(None);
        }
        let new_etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let bytes = resp.body_mut().with_config().limit(max).read_to_vec().map_err(classify)?;
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| FetchError::Network(tr!("écriture : {e}", e = e)))?;
        }
        let tmp = dest.with_extension("part");
        std::fs::write(&tmp, &bytes).map_err(|e| FetchError::Network(tr!("écriture : {e}", e = e)))?;
        std::fs::rename(&tmp, dest).map_err(|e| FetchError::Network(tr!("écriture : {e}", e = e)))?;
        Ok(Some(new_etag))
    }

    /// Essaie chaque URL dans l'ordre ; enregistre la première image valide sous
    /// `dest_stem` + extension déduite du type MIME.
    pub fn fetch_first(&self, urls: &[String], dest_stem: &Path) -> Result<PathBuf, FetchError> {
        let mut last_err = FetchError::Unavailable(tr!("aucune URL"));
        for url in urls {
            match self.fetch(url, dest_stem) {
                Ok(p) => return Ok(p),
                Err(e @ FetchError::Network(_)) => return Err(e),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn fetch(&self, url: &str, dest_stem: &Path) -> Result<PathBuf, FetchError> {
        let unavailable = |e: String| FetchError::Unavailable(e);
        let mut resp = self.agent.get(url).call().map_err(classify)?;
        let mime = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ext = match mime.split(';').next().unwrap_or("").trim() {
            "image/jpeg" | "image/jpg" => "jpg",
            "image/png" => "png",
            "image/webp" => "webp",
            other => return Err(unavailable(tr!("type de contenu inattendu « {other} »", other = other))),
        };
        let bytes = resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(classify)?;
        if bytes.len() < 64 {
            return Err(unavailable(tr!("image vide")));
        }
        let dest = dest_stem.with_extension(ext);
        let tmp = dest_stem.with_extension("part");
        let disk = |e: std::io::Error| FetchError::Network(tr!("écriture : {e}", e = e));
        let mut f = std::fs::File::create(&tmp).map_err(disk)?;
        f.write_all(&bytes).map_err(disk)?;
        drop(f);
        std::fs::rename(&tmp, &dest).map_err(disk)?;
        Ok(dest)
    }
}

/// Variantes d'URL à essayer pour un visuel (ex. Steam : version 2x puis 1x).
pub fn url_candidates(url: &str) -> Vec<String> {
    let mut v = vec![url.to_string()];
    if url.contains("_2x.") {
        v.push(url.replace("_2x.", "."));
    }
    v
}
