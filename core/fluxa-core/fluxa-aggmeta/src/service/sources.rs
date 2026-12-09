use super::*;

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub(super) async fn tvdb_meta(
        &self,
        kind: ContentType,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let id = ids.tvdb.ok_or(MetaError::NotFound)?;
        let movie = kind == ContentType::Movie;
        let token = self.tvdb_token().await?;
        let detail = self
            .send_json(tvdb::get(&tvdb::detail_path(movie, id), &token))
            .await?;
        let mut meta =
            tvdb::build_meta(&detail, movie, requested, Vec::new()).ok_or(MetaError::NotFound)?;
        if !movie {
            let mut pages = Vec::new();
            for page in 0..tvdb::MAX_EPISODE_PAGES {
                let body = self
                    .send_json(tvdb::get(
                        &tvdb::episodes_path(id, &self.config.episode_order, page),
                        &token,
                    ))
                    .await?;
                let more = tvdb::has_next_page(&body);
                pages.push(body);
                if !more {
                    break;
                }
            }
            meta.videos = Some(tvdb::build_videos(&pages, &meta.id, now));
        }
        Ok(meta)
    }

    pub(super) async fn tvmaze_meta(
        &self,
        kind: ContentType,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        if kind == ContentType::Movie {
            return Err(MetaError::NotFound);
        }
        let url = tvmaze::show_url(ids).ok_or(MetaError::NotFound)?;
        let mut show = self.plain_json(url).await?;
        if tvmaze::needs_embed(&show) {
            let id = show
                .get("id")
                .and_then(Value::as_u64)
                .ok_or(MetaError::NotFound)?;
            show = self.plain_json(tvmaze::embedded_url(id)).await?;
        }
        tvmaze::build_meta(&show, requested, now).ok_or(MetaError::NotFound)
    }

    pub(super) async fn imdb_meta(
        &self,
        kind: ContentType,
        ids: &IdSet,
        _requested: &str,
    ) -> Result<Meta, MetaError> {
        let id = ids.imdb.as_deref().ok_or(MetaError::NotFound)?;
        let body = self.plain_json(imdb::suggestion_url(id)).await?;
        imdb::build_meta(&body, id, kind == ContentType::Movie).ok_or(MetaError::NotFound)
    }

    pub(super) async fn anilist_meta(
        &self,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let request = anilist::request(ids).ok_or(MetaError::NotFound)?;
        let body = self.send_json(request).await?;
        anilist::build_meta(&body, requested, now).ok_or(MetaError::NotFound)
    }

    pub(super) async fn kitsu_meta(
        &self,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let id = ids.kitsu.ok_or(MetaError::NotFound)?;
        let doc = self.plain_json(kitsu::detail_url(id)).await?;
        let mut meta = kitsu::build_meta(&doc, requested, Vec::new()).ok_or(MetaError::NotFound)?;
        if meta.kind == "series" {
            let mut pages = Vec::new();
            for page in 0..kitsu::MAX_EPISODE_PAGES {
                let body = self
                    .plain_json(kitsu::episodes_url(id, page * kitsu::EPISODE_PAGE))
                    .await?;
                let more = kitsu::has_next_page(&body);
                pages.push(body);
                if !more {
                    break;
                }
            }
            meta.videos = Some(kitsu::build_videos(&pages, &meta.id, now));
        }
        Ok(meta)
    }

    pub(super) async fn mal_meta(
        &self,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let id = ids.mal.ok_or(MetaError::NotFound)?;
        let base = &self.config.jikan_url;
        let doc = self.plain_json(jikan::detail_url(base, id)).await?;
        let mut meta = jikan::build_meta(&doc, requested, Vec::new()).ok_or(MetaError::NotFound)?;
        if meta.kind == "series" {
            let mut pages = Vec::new();
            for page in 1..=jikan::MAX_EPISODE_PAGES {
                let body = self.plain_json(jikan::episodes_url(base, id, page)).await?;
                let more = jikan::has_next_page(&body);
                pages.push(body);
                if !more {
                    break;
                }
            }
            let runtime = doc
                .pointer("/data/duration")
                .and_then(Value::as_str)
                .and_then(jikan::minutes);
            meta.videos = Some(jikan::build_videos(&pages, &meta.id, runtime, now));
        }
        Ok(meta)
    }

    pub(super) async fn anidb_meta(
        &self,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let id = ids.anidb.ok_or(MetaError::NotFound)?;
        let url = anidb::request_url(&self.config.anidb_client, id).ok_or(MetaError::NotFound)?;
        let response = self
            .fetcher
            .fetch(HttpRequest {
                url,
                post_body: None,
                headers: Vec::new(),
            })
            .await
            .map_err(|FetchError::Network(e)| MetaError::Unavailable(e))?;
        match response.status {
            200 => anidb::build_meta(&response.body, requested, now).ok_or(MetaError::NotFound),
            404 => Err(MetaError::NotFound),
            status => Err(MetaError::Unavailable(format!("status {status}"))),
        }
    }

    pub(super) async fn provider_meta(
        &self,
        provider: Provider,
        kind: ContentType,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        match provider {
            Provider::Tmdb => self.tmdb_meta(kind, ids, requested, now).await,
            Provider::Tvdb => self.tvdb_meta(kind, ids, requested, now).await,
            Provider::Tvmaze => self.tvmaze_meta(kind, ids, requested, now).await,
            Provider::Imdb => self.imdb_meta(kind, ids, requested).await,
            Provider::Anilist => self.anilist_meta(ids, requested, now).await,
            Provider::Kitsu => self.kitsu_meta(ids, requested, now).await,
            Provider::Mal => self.mal_meta(ids, requested, now).await,
            Provider::Anidb => self.anidb_meta(ids, requested, now).await,
        }
    }

    pub(super) async fn tmdb_meta(
        &self,
        kind: ContentType,
        ids: &IdSet,
        requested: &str,
        now: Timestamp,
    ) -> Result<Meta, MetaError> {
        let media = if kind == ContentType::Movie {
            "movie"
        } else {
            "tv"
        };
        let tmdb_id = match ids.tmdb {
            Some(id) => id,
            None => {
                let imdb = ids.imdb.as_deref().ok_or(MetaError::NotFound)?;
                let found = self.get_json(tmdb::find_url(imdb, "imdb_id")).await?;
                let key = if media == "movie" {
                    "movie_results"
                } else {
                    "tv_results"
                };
                found
                    .get(key)
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|r| r.get("id"))
                    .and_then(Value::as_u64)
                    .ok_or(MetaError::NotFound)?
            }
        };
        let append = if media == "movie" {
            "release_dates"
        } else {
            "content_ratings"
        };
        let detail = self
            .get_json(tmdb::detail_url(
                media,
                tmdb_id,
                &self.config.language,
                append,
            ))
            .await?;
        let opts = BuildOptions {
            language: self.config.language.clone(),
            art: self.config.art.clone(),
            requested_id: requested.to_string(),
        };
        let mut meta = tmdb::build_meta(media, &detail, &opts);
        meta.p_tmdb = Some(tmdb_id);
        meta.app_extras.certification = certification(&detail, media);
        meta.app_extras.digital_releases = digital_releases(&detail);
        if media == "tv" {
            let numbers: Vec<u32> = detail
                .get("seasons")
                .and_then(Value::as_array)
                .map(|s| {
                    s.iter()
                        .filter(|x| tmdb::season_is_valid(x))
                        .filter_map(|x| x.get("season_number").and_then(Value::as_u64))
                        .map(|n| n as u32)
                        .collect()
                })
                .unwrap_or_default();
            let mut seasons = Vec::new();
            for batch in tmdb::season_append_batches(&numbers) {
                let url = format!(
                    "{}/tv/{tmdb_id}?language={}&append_to_response={batch}",
                    tmdb::API_BASE,
                    self.config.language
                );
                let body = self.get_json(url).await?;
                for n in &numbers {
                    if let Some(s) = body.get(format!("season/{n}")) {
                        seasons.push(s.clone());
                    }
                }
            }
            let origin = detail
                .get("origin_country")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str);
            let show_id = if meta.id.is_empty() {
                requested.to_string()
            } else {
                meta.id.clone()
            };
            meta.videos = Some(tmdb::build_videos(
                &show_id,
                &seasons,
                meta.background.as_deref(),
                origin,
                now,
            ));
        }
        Ok(meta)
    }
}
