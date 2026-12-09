use super::*;

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub(super) async fn fanart_artwork(&self, movie: bool, ids: &IdSet) -> Option<fanart::Artwork> {
        let key = self.config.fanart_api_key.trim();
        if key.is_empty() {
            return None;
        }
        let id = if movie {
            ids.tmdb.map(|n| n.to_string()).or_else(|| ids.imdb.clone())
        } else {
            ids.tvdb.map(|n| n.to_string())
        }?;
        let cache_key = format!("fanart|{}|{id}", if movie { "m" } else { "t" });
        let doc = match self.cache.get(&cache_key).await {
            Some(raw) => serde_json::from_str(&raw).ok()?,
            None => {
                let doc = self
                    .plain_json(fanart::url(movie, &id, key))
                    .await
                    .unwrap_or(Value::Null);
                self.cache
                    .set(&cache_key, doc.to_string(), Duration::from_secs(3 * 86_400))
                    .await;
                doc
            }
        };
        Some(fanart::artwork(&doc, movie))
    }

    pub(super) async fn apply_art(&self, meta: &mut Meta, kind: ContentType, ids: &IdSet) {
        let movie = kind == ContentType::Movie;
        if let Some(art) = self.fanart_artwork(movie, ids).await {
            let policy = &self.config.art;
            let pick = |items: &[crate::art::ImageCandidate]| {
                select_image(items, policy).map(|c| c.file_path.clone())
            };
            let keep = |current: &Option<String>, found: Option<String>| {
                if self.config.fanart_first || current.is_none() {
                    found
                } else {
                    None
                }
            };
            let poster = keep(&meta.poster, pick(&art.posters));
            let background = keep(&meta.background, pick(&art.backgrounds));
            let logo = keep(&meta.logo, pick(&art.logos));
            merge::overlay_art(meta, poster, background, logo, None);
        }
        let imdb = meta
            .imdb_id
            .clone()
            .or_else(|| ids.imdb.clone())
            .unwrap_or_default();
        if let Some(poster) = rpdb::poster_url(&self.config.rpdb_api_key, &imdb) {
            meta.poster = Some(poster);
        }
    }

    pub(super) async fn card_art(&self, metas: &mut [Meta], kind: ContentType) {
        if self.config.fanart_api_key.trim().is_empty()
            && self.config.rpdb_api_key.trim().is_empty()
        {
            return;
        }
        for meta in metas {
            let ids = self
                .resolver
                .resolve_all(IdSet::from_prefixed(&meta.id), kind == ContentType::Movie)
                .ids;
            let mut card = meta.clone();
            self.apply_art(&mut card, kind, &ids).await;
            meta.poster = card.poster;
        }
    }

    pub(super) async fn imdb_metas<'a>(
        &self,
        ids: impl Iterator<Item = &'a String>,
        kind: ContentType,
    ) -> Vec<Meta> {
        let field = if kind == ContentType::Movie {
            "movie_results"
        } else {
            "tv_results"
        };
        let mut out = Vec::new();
        for id in ids {
            let key = format!("find:{id}");
            let body = match self.cache.get(&key).await {
                Some(cached) => serde_json::from_str(&cached).unwrap_or(Value::Null),
                None => {
                    let Ok(found) = self.get_json(tmdb::find_url(id, "imdb_id")).await else {
                        continue;
                    };
                    self.cache
                        .set(&key, found.to_string(), Duration::from_secs(7 * 24 * 3600))
                        .await;
                    found
                }
            };
            let item = body.get(field).and_then(|r| r.get(0));
            if let Some(mut meta) = item.and_then(|item| tmdb_catalog::meta(kind, item)) {
                meta.id = id.clone();
                meta.imdb_id = Some(id.clone());
                out.push(meta);
            }
        }
        out
    }

    pub(super) async fn tmdb_posters(&self, metas: &mut [Meta], kind: ContentType) {
        if self.config.tmdb_api_key.trim().is_empty() {
            return;
        }
        let media = if kind == ContentType::Movie {
            "movie"
        } else {
            "tv"
        };
        for meta in metas.iter_mut().filter(|m| m.poster.is_none()) {
            let Some(tmdb) = meta.p_tmdb else { continue };
            let key = format!("poster:{media}:{tmdb}");
            let paths = match self.cache.get(&key).await {
                Some(cached) => cached,
                None => {
                    let url = format!("{}/{media}/{tmdb}", tmdb::API_BASE);
                    let Ok(detail) = self.get_json(url).await else {
                        continue;
                    };
                    let field = |name: &str| {
                        detail
                            .get(name)
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned()
                    };
                    let joined = format!("{}|{}", field("poster_path"), field("backdrop_path"));
                    self.cache
                        .set(&key, joined.clone(), Duration::from_secs(7 * 24 * 3600))
                        .await;
                    joined
                }
            };
            let (poster, backdrop) = paths.split_once('|').unwrap_or_default();
            if !poster.is_empty() {
                meta.poster = Some(art::tmdb_image_url("w500", poster));
            }
            if !backdrop.is_empty() {
                meta.background = Some(art::tmdb_image_url("w1280", backdrop));
            }
        }
    }
}
