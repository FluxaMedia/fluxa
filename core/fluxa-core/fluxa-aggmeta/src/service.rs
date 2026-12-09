mod catalogs;
mod images;
mod queries;
mod sources;
mod transport;

use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::Value;

use crate::age::AgeGate;
use crate::art::select_image;
use crate::art::{self, ArtPolicy};
use crate::cache::{MetaKey, NegativeKind, Stored, TtlClass, store_ttl};
use crate::catalog::ProviderPage;
use crate::ids::{IdSet, normalise_request_id};
use crate::idtables::Resolver;
use crate::merge;
use crate::numbering::{self, SeasonNumbering};
use crate::providers::{
    anidb, anilist, fanart, flixpatrol, gemini, imdb, jikan, kitsu, lumiere, mal_list, mdblist,
    rpdb, simkl, trakt, tvdb, tvmaze,
};
use crate::search::{self, SearchHit};
use crate::tmdb::{self, BuildOptions};
use crate::tmdb_catalog;
use crate::types::{CatalogPage, ContentType, Meta, Provider, default_provider, fallback_chain};

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub url: String,
    pub post_body: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

#[derive(Clone, Debug)]
pub enum FetchError {
    Network(String),
}

pub trait Fetcher {
    fn fetch(&self, req: HttpRequest) -> impl Future<Output = Result<HttpResponse, FetchError>>;
}

pub trait KvCache {
    fn get(&self, key: &str) -> impl Future<Output = Option<String>>;
    fn set(&self, key: &str, value: String, ttl: Duration) -> impl Future<Output = ()>;
    fn delete(&self, key: &str) -> impl Future<Output = ()>;
}

#[derive(Clone, Debug)]
pub struct MetaConfig {
    pub language: String,
    pub providers: HashMap<ContentType, Provider>,
    pub art: ArtPolicy,
    pub fanart_first: bool,
    pub anime_renumber: bool,
    pub tmdb_api_key: String,
    pub tvdb_api_key: String,
    pub jikan_url: String,
    pub anidb_client: String,
    pub fanart_api_key: String,
    pub rpdb_api_key: String,
    pub gemini_api_key: String,
    pub mdblist_api_key: String,
    pub anilist_token: String,
    pub trakt_client_id: String,
    pub simkl_token: String,
    pub simkl_client_id: String,
    pub tvdb_search: Vec<ContentType>,
    pub cache_hours: Option<u64>,
    pub ai_search: bool,
    pub people_search: bool,
    pub catalogs: Vec<tmdb_catalog::CatalogDef>,
    pub age_gate: AgeGate,
    pub season_numbering: SeasonNumbering,
    pub per_show_numbering: HashMap<String, SeasonNumbering>,
    pub episode_order: String,
    pub hide_rules: Vec<tmdb_catalog::HideRule>,
}

impl Default for MetaConfig {
    fn default() -> Self {
        Self {
            language: "en-US".into(),
            providers: HashMap::new(),
            art: ArtPolicy::default(),
            fanart_first: true,
            anime_renumber: false,
            tmdb_api_key: String::new(),
            tvdb_api_key: String::new(),
            jikan_url: jikan::DEFAULT_BASE.into(),
            anidb_client: String::new(),
            fanart_api_key: String::new(),
            rpdb_api_key: String::new(),
            gemini_api_key: String::new(),
            mdblist_api_key: String::new(),
            anilist_token: String::new(),
            trakt_client_id: String::new(),
            tvdb_search: Vec::new(),
            cache_hours: None,
            ai_search: false,
            people_search: false,
            catalogs: tmdb_catalog::defaults(),
            age_gate: AgeGate::default(),
            season_numbering: SeasonNumbering::Sequential,
            per_show_numbering: HashMap::new(),
            episode_order: "official".into(),
            hide_rules: Vec::new(),
            simkl_token: String::new(),
            simkl_client_id: String::new(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum MetaError {
    NotFound,
    Blocked,
    Unavailable(String),
}

pub struct MetaOutcome {
    pub meta: Meta,
    pub degraded: bool,
    pub provider: Provider,
}

pub struct MetaService<F, K> {
    pub fetcher: F,
    pub cache: K,
    pub config: MetaConfig,
    pub resolver: Resolver,
}

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub fn new(fetcher: F, cache: K, config: MetaConfig, resolver: Resolver) -> Self {
        Self {
            fetcher,
            cache,
            config,
            resolver,
        }
    }

    fn primary_for(&self, kind: ContentType) -> Provider {
        self.config
            .providers
            .get(&kind)
            .copied()
            .filter(|p| p.allowed_for(kind))
            .unwrap_or_else(|| default_provider(kind))
    }

    pub async fn meta(
        &self,
        kind: ContentType,
        id: &str,
        now: Timestamp,
    ) -> Result<MetaOutcome, MetaError> {
        let requested = normalise_request_id(id);
        let mut ids = IdSet::from_prefixed(&requested);
        let resolved = self
            .resolver
            .resolve_all(ids.clone(), kind == ContentType::Movie);
        ids = resolved.ids;
        let effective = if ids.is_anime_id() && kind == ContentType::Series {
            ContentType::Anime
        } else {
            kind
        };
        let primary = self.primary_for(effective);
        let show_key = ids.tvdb.map(|n| format!("tvdb:{n}")).unwrap_or_default();
        let numbering = numbering::resolve_numbering(
            &show_key,
            &self.config.per_show_numbering,
            self.config.season_numbering,
        );

        let mut last_err = MetaError::NotFound;
        for (index, provider) in fallback_chain(primary).into_iter().enumerate() {
            let key = MetaKey {
                kind: effective.as_str(),
                id: &requested,
                language: &self.config.language,
                provider: provider.as_str(),
                episode_order: &self.config.episode_order,
                season_numbering: numbering.as_str(),
                signature: "",
            }
            .build();
            let cached = match self.cache.get(&key).await {
                Some(raw) => match serde_json::from_str::<Meta>(&raw) {
                    Ok(m) if !numbering::needs_refetch(&m, numbering) => Some(m),
                    Ok(_) => None,
                    Err(_) => {
                        self.cache.delete(&key).await;
                        None
                    }
                },
                None => None,
            };
            let degraded = index > 0;
            let meta = match cached {
                Some(m) => m,
                None => {
                    match self
                        .provider_meta(provider, effective, &ids, &requested, now)
                        .await
                    {
                        Ok(mut m) => {
                            m.season_numbering = None;
                            if index == 0
                                && provider != Provider::Tmdb
                                && lacks_basics(&m)
                                && let Ok(secondary) =
                                    self.tmdb_meta(effective, &ids, &requested, now).await
                            {
                                merge::fill_missing(&mut m, &secondary);
                            }
                            if let (Some(ttl), Ok(raw)) = (
                                store_ttl(TtlClass::Meta, degraded).map(|ttl| {
                                    self.config
                                        .cache_hours
                                        .map_or(ttl, |hours| Duration::from_secs(hours * 3600))
                                }),
                                serde_json::to_string(&m),
                            ) {
                                self.cache.set(&key, raw, ttl).await;
                            }
                            m
                        }
                        Err(e) => {
                            if e != MetaError::NotFound || last_err == MetaError::NotFound {
                                last_err = e;
                            }
                            continue;
                        }
                    }
                }
            };
            let mut meta = meta;
            self.apply_art(&mut meta, effective, &ids).await;
            if self.config.anime_renumber
                && !matches!(provider, Provider::Tmdb | Provider::Tvdb)
                && let (Some(lists), Some(anidb)) = (&self.resolver.anime_lists, ids.anidb)
            {
                lists.renumber(anidb, &mut meta);
            }
            numbering::project(&mut meta, numbering);
            let certification = meta.app_extras.certification.clone().unwrap_or_default();
            if !self
                .config
                .age_gate
                .allows(&certification, effective != ContentType::Movie)
            {
                return Err(MetaError::Blocked);
            }
            return Ok(MetaOutcome {
                meta,
                degraded,
                provider,
            });
        }
        let negative = match last_err {
            MetaError::NotFound => NegativeKind::NotFound,
            _ => NegativeKind::TemporaryError,
        };
        let key = format!("neg|{requested}");
        if let Ok(raw) = serde_json::to_string(&matches!(negative, NegativeKind::NotFound)) {
            self.cache.set(&key, raw, negative.ttl()).await;
        }
        let _ = Stored::<()>::Negative(negative);
        Err(last_err)
    }
}

fn lacks_basics(meta: &Meta) -> bool {
    meta.description.trim().is_empty() || meta.poster.is_none() || meta.genres.is_empty()
}

fn digital_releases(detail: &Value) -> Vec<String> {
    detail
        .get("release_dates")
        .and_then(|r| r.get("results"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("release_dates").and_then(Value::as_array))
        .flatten()
        .filter(|d| matches!(d.get("type").and_then(Value::as_u64), Some(4..=6)))
        .filter_map(|d| d.get("release_date").and_then(Value::as_str))
        .filter_map(|d| d.get(..10))
        .map(String::from)
        .collect()
}

fn certification(detail: &Value, media: &str) -> Option<String> {
    if media == "movie" {
        detail
            .get("release_dates")
            .and_then(|r| r.get("results"))
            .and_then(Value::as_array)?
            .iter()
            .find(|c| c.get("iso_3166_1").and_then(Value::as_str) == Some("US"))?
            .get("release_dates")
            .and_then(Value::as_array)?
            .iter()
            .filter_map(|d| d.get("certification").and_then(Value::as_str))
            .find(|c| !c.is_empty())
            .map(String::from)
    } else {
        detail
            .get("content_ratings")
            .and_then(|r| r.get("results"))
            .and_then(Value::as_array)?
            .iter()
            .find(|c| c.get("iso_3166_1").and_then(Value::as_str) == Some("US"))?
            .get("rating")
            .and_then(Value::as_str)
            .map(String::from)
    }
}
