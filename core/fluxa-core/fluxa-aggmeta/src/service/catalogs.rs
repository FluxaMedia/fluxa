use super::*;

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub async fn catalog(
        &self,
        kind: ContentType,
        id: &str,
        skip: usize,
        limit: usize,
    ) -> Result<CatalogPage, MetaError> {
        let def = tmdb_catalog::find(&self.config.catalogs, kind, id).ok_or(MetaError::NotFound)?;
        let size = tmdb_catalog::PAGE_SIZE;
        if let tmdb_catalog::Source::Merged(parts) = &def.source {
            return self.merged_catalog(kind, parts, skip, limit).await;
        }
        let viewer = match &def.source {
            tmdb_catalog::Source::AnilistList { user, .. } if user == anilist::VIEWER_USER => {
                Some(self.anilist_viewer().await?)
            }
            _ => None,
        };
        let discover_key;
        let region = match &def.source {
            tmdb_catalog::Source::Service { region, .. } => region.as_str(),
            tmdb_catalog::Source::AnilistList { user, .. } => {
                viewer.as_deref().unwrap_or(user.as_str())
            }
            tmdb_catalog::Source::Discover {
                genres,
                from,
                to,
                company,
                language,
            } => {
                discover_key = format!("{genres}:{from:?}:{to:?}:{company}:{language}");
                discover_key.as_str()
            }
            tmdb_catalog::Source::Collection(id) => {
                discover_key = id.to_string();
                discover_key.as_str()
            }
            tmdb_catalog::Source::MalVoice(person) => {
                discover_key = person.to_string();
                discover_key.as_str()
            }
            tmdb_catalog::Source::TvmazeSchedule(country) => {
                discover_key = format!("{country}:{}", Timestamp::now().strftime("%Y-%m-%d"));
                discover_key.as_str()
            }
            tmdb_catalog::Source::TvdbFilter(query) => query.as_str(),
            tmdb_catalog::Source::TvdbList(list) => {
                discover_key = list.to_string();
                discover_key.as_str()
            }
            tmdb_catalog::Source::AnimeCustom {
                genre,
                season,
                year,
                tag,
                studio,
            } => {
                discover_key = format!("{genre}:{season}:{year:?}:{tag}:{studio}");
                discover_key.as_str()
            }
            tmdb_catalog::Source::MalList { user, .. } => user.as_str(),
            tmdb_catalog::Source::SimklList(status) => status.as_str(),
            tmdb_catalog::Source::Lumiere { base, genre, .. } => {
                discover_key = format!("{base}:{genre}");
                discover_key.as_str()
            }
            tmdb_catalog::Source::Flixpatrol { base, region, .. } => {
                discover_key = format!("{base}:{region}");
                discover_key.as_str()
            }
            _ => "",
        };
        let personal = matches!(
            def.source,
            tmdb_catalog::Source::AnilistList { .. }
                | tmdb_catalog::Source::MdblistList(_)
                | tmdb_catalog::Source::MalList { .. }
                | tmdb_catalog::Source::SimklList(_)
        );
        let ttl = Duration::from_secs(if personal {
            10 * 60
        } else {
            self.config.cache_hours.unwrap_or(24) * 60 * 60
        });
        let mut page = (skip / size) as u32 + 1;
        let mut offset = skip % size;
        let mut metas = Vec::with_capacity(limit);
        let mut has_more = true;
        while metas.len() < limit && has_more {
            let key = format!(
                "cat:{id}:{}:{}:{}:{region}:{page}",
                kind.as_str(),
                self.config.language,
                self.config.age_gate.movie_cap().unwrap_or("none")
            );
            let body = match self.cache.get(&key).await {
                Some(cached) => serde_json::from_str(&cached).unwrap_or(Value::Null),
                None => {
                    let body = match &def.source {
                        tmdb_catalog::Source::Anime(list) => {
                            self.send_json(anilist::catalog_request(*list, page))
                                .await?
                        }
                        tmdb_catalog::Source::Tvdb(sort) => {
                            let token = self.tvdb_token().await?;
                            let movie = kind == ContentType::Movie;
                            self.send_json(tvdb::get(&tvdb::filter_path(movie, sort, page), &token))
                                .await?
                        }
                        tmdb_catalog::Source::Mal(path) => {
                            let base = self.config.jikan_url.clone();
                            self.plain_json(jikan::catalog_url(&base, path, page))
                                .await?
                        }
                        tmdb_catalog::Source::AnilistList { user, status } => {
                            let name = viewer.as_deref().unwrap_or(user.as_str());
                            let token = if viewer.is_some() {
                                self.config.anilist_token.trim()
                            } else {
                                ""
                            };
                            self.send_json(anilist::user_list_request(name, status, token))
                                .await?
                        }
                        tmdb_catalog::Source::AnimeCustom {
                            genre,
                            season,
                            year,
                            tag,
                            studio,
                        } => {
                            let request = if studio.is_empty() {
                                anilist::custom_request(genre, season, *year, tag, page)
                            } else {
                                anilist::studio_request(studio, page)
                            };
                            self.send_json(request).await?
                        }
                        tmdb_catalog::Source::MalList { user, status } => {
                            self.send_json(mal_list::request(user, *status)).await?
                        }
                        tmdb_catalog::Source::Lumiere { base, list, genre } => {
                            self.plain_json(lumiere::list_url(base, list, genre, kind))
                                .await?
                        }
                        tmdb_catalog::Source::Flixpatrol { base, region, .. } => {
                            self.plain_json(flixpatrol::region_url(base, region))
                                .await?
                        }
                        tmdb_catalog::Source::SimklList(status) => {
                            let token = self.config.simkl_token.trim();
                            if token.is_empty() {
                                return Err(MetaError::NotFound);
                            }
                            let client = self.config.simkl_client_id.trim();
                            self.send_json(simkl::request(kind, status, token, client))
                                .await?
                        }
                        tmdb_catalog::Source::Trakt(list) => {
                            let client = self.config.trakt_client_id.trim();
                            if client.is_empty() {
                                return Err(MetaError::NotFound);
                            }
                            self.send_json(trakt::request(kind, list, client, page))
                                .await?
                        }
                        tmdb_catalog::Source::MalVoice(person) => {
                            let url = format!("{}/people/{person}/voices", self.config.jikan_url);
                            self.plain_json(url).await?
                        }
                        tmdb_catalog::Source::TvmazeSchedule(country) => {
                            let today = Timestamp::now().strftime("%Y-%m-%d").to_string();
                            self.plain_json(tvmaze::schedule_url(&today, country))
                                .await?
                        }
                        tmdb_catalog::Source::TvdbFilter(query) => {
                            let token = self.tvdb_token().await?;
                            let movie = kind == ContentType::Movie;
                            let path = tvdb::filter_path_with(movie, "score", query, page);
                            self.send_json(tvdb::get(&path, &token)).await?
                        }
                        tmdb_catalog::Source::TvdbList(list) => {
                            self.tvdb_list_page(*list, kind == ContentType::Movie, page)
                                .await?
                        }
                        tmdb_catalog::Source::MdblistWatchlist => {
                            let key = self.config.mdblist_api_key.trim();
                            if key.is_empty() {
                                return Err(MetaError::NotFound);
                            }
                            self.plain_json(mdblist::watchlist_url(key, page)).await?
                        }
                        tmdb_catalog::Source::MdblistUpNext => {
                            let key = self.config.mdblist_api_key.trim();
                            if key.is_empty() {
                                return Err(MetaError::NotFound);
                            }
                            self.plain_json(mdblist::upnext_url(key, page)).await?
                        }
                        tmdb_catalog::Source::MdblistList(list) => {
                            let key = self.config.mdblist_api_key.trim();
                            if key.is_empty() {
                                return Err(MetaError::NotFound);
                            }
                            self.plain_json(mdblist::items_url(list, key, page)).await?
                        }
                        _ => {
                            let url = tmdb_catalog::page_url(
                                def,
                                page,
                                &self.config.language,
                                &self.config.age_gate,
                            )
                            .ok_or(MetaError::NotFound)?;
                            self.get_json(url).await?
                        }
                    };
                    self.cache.set(&key, body.to_string(), ttl).await;
                    body
                }
            };
            let fetched = match &def.source {
                tmdb_catalog::Source::Anime(_) | tmdb_catalog::Source::AnimeCustom { .. } => {
                    anilist::parse_catalog(&body)
                }
                tmdb_catalog::Source::Tvdb(_) => {
                    tvdb::parse_filter(kind == ContentType::Movie, &body, page)
                }
                tmdb_catalog::Source::Mal(_) => jikan::parse_catalog(&body),
                tmdb_catalog::Source::MalList { .. } => mal_list::parse(&body, page),
                tmdb_catalog::Source::AnilistList { .. } => anilist::parse_user_list(&body, page),
                tmdb_catalog::Source::MdblistList(_) | tmdb_catalog::Source::MdblistWatchlist => {
                    mdblist::parse_items(kind, &body)
                }
                tmdb_catalog::Source::MdblistUpNext => mdblist::parse_upnext(&body),
                tmdb_catalog::Source::SimklList(_) => simkl::parse(kind, &body, page),
                tmdb_catalog::Source::Lumiere { .. } => {
                    let ids = lumiere::ids(&body);
                    let size = tmdb_catalog::PAGE_SIZE;
                    let start = (page.max(1) as usize - 1) * size;
                    let items = self
                        .imdb_metas(ids.iter().skip(start).take(size), kind)
                        .await;
                    crate::catalog::ProviderPage {
                        items,
                        has_next_page: ids.len() > start + size,
                    }
                }
                tmdb_catalog::Source::Flixpatrol { chart, .. } => {
                    let mut fetched = flixpatrol::parse(kind, chart, &body, page);
                    self.tmdb_posters(&mut fetched.items, kind).await;
                    fetched
                }
                tmdb_catalog::Source::Trakt(_) => {
                    let mut fetched = trakt::parse(kind, &body);
                    self.tmdb_posters(&mut fetched.items, kind).await;
                    fetched
                }
                tmdb_catalog::Source::MalVoice(_) => jikan::parse_voices(&body),
                tmdb_catalog::Source::TvmazeSchedule(_) => tvmaze::parse_schedule(&body),
                tmdb_catalog::Source::TvdbFilter(_) => {
                    tvdb::parse_filter(kind == ContentType::Movie, &body, page)
                }
                tmdb_catalog::Source::TvdbList(_) => {
                    tvdb::parse_list_rows(kind == ContentType::Movie, &body)
                }
                _ => tmdb_catalog::parse_page(kind, &body),
            };
            has_more = fetched.has_next_page;
            let room = limit - metas.len();
            let rules = &self.config.hide_rules;
            let shown = fetched
                .items
                .into_iter()
                .filter(|meta| !tmdb_catalog::hidden(rules, &def.name, meta));
            metas.extend(shown.skip(offset).take(room));
            offset = 0;
            page += 1;
        }
        self.card_art(&mut metas, kind).await;
        Ok(CatalogPage { metas, has_more })
    }

    pub(super) async fn tvdb_list_page(
        &self,
        list: u64,
        movie: bool,
        page: u32,
    ) -> Result<Value, MetaError> {
        let token = self.tvdb_token().await?;
        let body = self
            .send_json(tvdb::get(&tvdb::list_path(list), &token))
            .await?;
        let size = tmdb_catalog::PAGE_SIZE;
        let ids = tvdb::list_entities(&body, movie);
        let start = (page.max(1) as usize - 1) * size;
        let mut rows = Vec::new();
        for id in ids.iter().skip(start).take(size) {
            let detail = self
                .send_json(tvdb::get(&tvdb::base_path(movie, *id), &token))
                .await?;
            if let Some(row) = detail.get("data") {
                rows.push(row.clone());
            }
        }
        Ok(serde_json::json!({"data": rows, "more": ids.len() > start + size}))
    }

    pub(super) async fn merged_catalog(
        &self,
        kind: ContentType,
        parts: &[String],
        skip: usize,
        limit: usize,
    ) -> Result<CatalogPage, MetaError> {
        let share = limit.div_ceil(parts.len().max(1));
        let each = skip / parts.len().max(1);
        let mut columns = Vec::new();
        let mut has_more = false;
        for part in parts {
            if let Ok(page) = Box::pin(self.catalog(kind, part, each, share)).await {
                has_more |= page.has_more;
                columns.push(page.metas.into_iter());
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut metas = Vec::with_capacity(limit);
        'fill: loop {
            let mut progressed = false;
            for column in &mut columns {
                if let Some(meta) = column.next() {
                    progressed = true;
                    if seen.insert(meta.id.clone()) {
                        metas.push(meta);
                        if metas.len() >= limit {
                            break 'fill;
                        }
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        if metas.is_empty() && columns.is_empty() {
            return Err(MetaError::NotFound);
        }
        Ok(CatalogPage { metas, has_more })
    }
}
