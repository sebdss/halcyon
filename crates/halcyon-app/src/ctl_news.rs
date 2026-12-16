//! Contrôleur : actualités officielles des jeux Steam (Game Hub).
//! Découpé de `controller.rs` en 2.0.

use crate::controller::{post, Controller};
use crate::DetailUi;
use halcyon_core::{GameId, GameScanner, GameSource};
use halcyon_integrations::artwork::Downloader;
use halcyon_integrations::steam_web;
use halcyon_storage::now_unix;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::collections::HashMap;
use std::path::Path;

impl Controller {
    /// Actualités officielles d'un jeu Steam (Game Hub, 1.0.0) : en ligne uniquement, une
    /// requête par jeu et par heure au plus.
    pub(crate) fn refresh_game_news(&self, id: GameId) {
        let Some(app) = self.app() else { return };
        let ui = app.global::<DetailUi>();
        let game = self.lib.borrow().get(id).map(|g| (g.source, g.source_key.clone()));
        let Some((GameSource::Steam, appid)) = game else {
            ui.set_news(ModelRc::default());
            ui.set_news_status("".into());
            return;
        };
        let now = halcyon_storage::now_unix();
        if let Some((at, items)) = self.news_cache.borrow().get(&id).cloned() {
            if now - at < 3600 {
                self.publish_news(id, &items, "");
                return;
            }
        }
        ui.set_news(ModelRc::default());
        if !self.net_allowed() {
            ui.set_news_status(tr!("Hors ligne : actualités indisponibles.").into());
            return;
        }
        ui.set_news_status(tr!("Chargement des actualités…").into());
        std::thread::Builder::new()
            .name("news".into())
            .spawn(move || {
                let dl = halcyon_integrations::artwork::Downloader::new();
                let r = halcyon_integrations::news::fetch_steam(&dl, &appid, 5);
                post(move |c| match r {
                    Ok(items) => {
                        c.news_cache.borrow_mut().insert(id, (now, items.clone()));
                        c.publish_news(id, &items, &if items.is_empty() { tr!("Aucune actualité publiée.") } else { String::new() });
                    }
                    Err(e) => {
                        log::info!("actualités indisponibles : {e}");
                        c.publish_news(id, &[], &tr!("Actualités indisponibles pour le moment."));
                    }
                });
            })
            .ok();
    }

    fn publish_news(&self, id: GameId, items: &[halcyon_integrations::news::NewsItem], status: &str) {
        if self.detail_id.get() != Some(id) {
            return;
        }
        let Some(app) = self.app() else { return };
        let ui = app.global::<DetailUi>();
        let rows: Vec<crate::NewsRow> = items
            .iter()
            .map(|n| crate::NewsRow {
                title: n.title.as_str().into(),
                url: n.url.as_str().into(),
                meta: [halcyon_core::util::format_date(n.date), n.source.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ").into(),
                excerpt: n.excerpt.as_str().into(),
            })
            .collect();
        ui.set_news(ModelRc::new(VecModel::from(rows)));
        ui.set_news_status(status.into());
    }
}

/// Noms des étiquettes de la boutique Steam dans la langue de Halcyon : copie locale,
/// renouvelée au plus une fois par mois (liste publique, sans clé). Hors ligne : la copie.
pub(crate) fn steam_tag_names(cache: &Path, online: bool) -> HashMap<u64, String> {
    const MAX_AGE: i64 = 30 * 86_400;
    let saved: serde_json::Value = std::fs::read_to_string(cache).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let local: HashMap<u64, String> = saved
        .get("tags")
        .and_then(|t| t.as_object())
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let fresh = saved.get("fetched").and_then(|v| v.as_i64()).is_some_and(|t| now_unix() - t < MAX_AGE);
    if !online || (fresh && !local.is_empty()) {
        return local;
    }
    let url = halcyon_integrations::steam_appinfo::tag_list_url(steam_web::steam_language());
    match Downloader::new().get_json(&url).map(|v| halcyon_integrations::steam_appinfo::parse_tag_list(&v)) {
        Ok(tags) if !tags.is_empty() => {
            let map: serde_json::Map<String, serde_json::Value> = tags.iter().map(|(k, v)| (k.to_string(), serde_json::Value::from(v.as_str()))).collect();
            let _ = std::fs::write(cache, serde_json::json!({ "fetched": now_unix(), "tags": map }).to_string());
            tags
        }
        Ok(_) => local,
        Err(e) => {
            log::warn!("étiquettes Steam non téléchargées : {e}");
            local
        }
    }
}
