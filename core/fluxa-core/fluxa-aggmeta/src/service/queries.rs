use super::*;

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub(super) fn uses_tvdb_search(&self, kind: ContentType) -> bool {
        !self.config.tvdb_api_key.trim().is_empty() && self.config.tvdb_search.contains(&kind)
    }

    pub(super) async fn search_page(
        &self,
        anime: bool,
        kind: ContentType,
        query: &str,
        page: u32,
    ) -> Result<ProviderPage<Meta>, MetaError> {
        let key = format!(
            "search:{}{}:{}:{}:{}:{page}",
            if anime { "anime" } else { kind.as_str() },
            if !anime && self.uses_tvdb_search(kind) {
                "+tvdb"
            } else {
                ""
            },
            self.config.language,
            self.config.age_gate.movie_cap().unwrap_or("none"),
            search::cache_query(query)
        );
        let body = match self.cache.get(&key).await {
            Some(cached) => serde_json::from_str(&cached).unwrap_or(Value::Null),
            None => {
                let body = if anime {
                    self.send_json(anilist::search_request(query, page)).await?
                } else if self.uses_tvdb_search(kind) {
                    let token = self.tvdb_token().await?;
                    let movie = kind == ContentType::Movie;
                    self.send_json(tvdb::get(&tvdb::search_path(movie, query, page), &token))
                        .await?
                } else {
                    let url = tmdb_catalog::search_url(kind, query, page, &self.config.language);
                    self.get_json(url).await?
                };
                self.cache
                    .set(&key, body.to_string(), Duration::from_secs(60 * 60))
                    .await;
                body
            }
        };
        Ok(if anime {
            anilist::parse_catalog(&body)
        } else if self.uses_tvdb_search(kind) {
            tvdb::parse_search(kind == ContentType::Movie, &body)
        } else {
            tmdb_catalog::parse_page(kind, &body)
        })
    }

    pub(super) async fn people_hits(&self, kind: ContentType, query: &str) -> Vec<SearchHit> {
        let key = format!(
            "people:{}:{}:{}",
            kind.as_str(),
            self.config.language,
            search::cache_query(query)
        );
        let body = match self.cache.get(&key).await {
            Some(cached) => serde_json::from_str(&cached).unwrap_or(Value::Null),
            None => {
                let language = &self.config.language;
                let url = format!(
                    "{}/search/person?language={language}&query={}&include_adult=false",
                    crate::tmdb::API_BASE,
                    search::encode_component(query)
                );
                let Some(person) = self
                    .get_json(url)
                    .await
                    .ok()
                    .and_then(|found| found.pointer("/results/0/id").and_then(Value::as_u64))
                else {
                    return Vec::new();
                };
                let credits = format!(
                    "{}/person/{person}/combined_credits?language={language}",
                    crate::tmdb::API_BASE
                );
                let Ok(credits) = self.get_json(credits).await else {
                    return Vec::new();
                };
                let media = if kind == ContentType::Movie {
                    "movie"
                } else {
                    "tv"
                };
                let mut rows: Vec<Value> = ["cast", "crew"]
                    .iter()
                    .filter_map(|group| credits.get(group).and_then(Value::as_array))
                    .flatten()
                    .filter(|row| row.get("media_type").and_then(Value::as_str) == Some(media))
                    .cloned()
                    .collect();
                rows.sort_by(|a, b| {
                    let popularity =
                        |row: &Value| row.get("popularity").and_then(Value::as_f64).unwrap_or(0.0);
                    popularity(b).total_cmp(&popularity(a))
                });
                let body = serde_json::json!({"results": rows});
                self.cache
                    .set(&key, body.to_string(), Duration::from_secs(6 * 60 * 60))
                    .await;
                body
            }
        };
        tmdb_catalog::parse_page(kind, &body)
            .items
            .into_iter()
            .take(tmdb_catalog::PAGE_SIZE)
            .map(|meta| SearchHit {
                ids: IdSet::from_prefixed(&meta.id),
                meta,
            })
            .collect()
    }

    pub(super) async fn ai_hits(
        &self,
        anime: bool,
        kind: ContentType,
        query: &str,
    ) -> Vec<SearchHit> {
        let key = format!(
            "ai:{}:{}",
            if anime { "anime" } else { kind.as_str() },
            search::cache_query(query)
        );
        let titles: Vec<String> = match self.cache.get(&key).await {
            Some(cached) => serde_json::from_str(&cached).unwrap_or_default(),
            None => {
                let request = gemini::request(
                    self.config.gemini_api_key.trim(),
                    query,
                    anime,
                    kind == ContentType::Movie,
                );
                let titles = match self.send_json(request).await {
                    Ok(body) => gemini::titles(&body),
                    Err(_) => return Vec::new(),
                };
                if let Ok(raw) = serde_json::to_string(&titles) {
                    self.cache
                        .set(&key, raw, Duration::from_secs(24 * 60 * 60))
                        .await;
                }
                titles
            }
        };
        let mut hits = Vec::new();
        for title in titles {
            if let Ok(page) = self.search_page(anime, kind, &title, 1).await {
                hits.extend(page.items.into_iter().take(1).map(|meta| SearchHit {
                    ids: IdSet::from_prefixed(&meta.id),
                    meta,
                }));
            }
        }
        hits
    }

    pub async fn search(
        &self,
        anime: bool,
        kind: ContentType,
        query: &str,
        skip: usize,
        limit: usize,
    ) -> Result<CatalogPage, MetaError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(CatalogPage {
                metas: Vec::new(),
                has_more: false,
            });
        }
        let ai = if skip == 0
            && self.config.ai_search
            && !self.config.gemini_api_key.trim().is_empty()
        {
            self.ai_hits(anime, kind, query).await
        } else {
            Vec::new()
        };
        let people = if skip == 0 && self.config.people_search && !anime {
            self.people_hits(kind, query).await
        } else {
            Vec::new()
        };
        let size = tmdb_catalog::PAGE_SIZE;
        let mut page = (skip / size) as u32 + 1;
        let mut offset = skip % size;
        let mut plain = Vec::new();
        let mut has_more = true;
        let mut failure = None;
        while plain.len() < limit && has_more {
            match self.search_page(anime, kind, query, page).await {
                Ok(fetched) => {
                    has_more = fetched.has_next_page;
                    let room = limit - plain.len();
                    plain.extend(fetched.items.into_iter().skip(offset).take(room));
                }
                Err(error) => {
                    failure = Some(error);
                    has_more = false;
                }
            }
            offset = 0;
            page += 1;
        }
        if let (Some(error), true) = (
            failure,
            plain.is_empty() && ai.is_empty() && people.is_empty(),
        ) {
            return Err(error);
        }
        let plain_hits = plain
            .into_iter()
            .map(|meta| SearchHit {
                ids: IdSet::from_prefixed(&meta.id),
                meta,
            })
            .collect();
        let mut metas = search::merge_results(vec![ai, people, plain_hits]);
        if !anime && self.config.age_gate.cap.is_some() {
            let now = Timestamp::now();
            let mut allowed = Vec::with_capacity(metas.len());
            for meta in metas {
                let blocked = meta.id.starts_with("tmdb:")
                    && self.meta(kind, &meta.id, now).await.err() == Some(MetaError::Blocked);
                if !blocked {
                    allowed.push(meta);
                }
            }
            metas = allowed;
        }
        self.card_art(&mut metas, kind).await;
        Ok(CatalogPage { metas, has_more })
    }
}
