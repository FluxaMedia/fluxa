use super::*;

impl<F: Fetcher, K: KvCache> MetaService<F, K> {
    pub(super) async fn get_json(&self, url: String) -> Result<Value, MetaError> {
        let sep = if url.contains('?') { '&' } else { '?' };
        let full = format!("{url}{sep}api_key={}", self.config.tmdb_api_key);
        self.send_json(HttpRequest {
            url: full,
            post_body: None,
            headers: Vec::new(),
        })
        .await
    }

    pub(super) async fn plain_json(&self, url: String) -> Result<Value, MetaError> {
        self.send_json(HttpRequest {
            url,
            post_body: None,
            headers: vec![("Accept".into(), "application/json".into())],
        })
        .await
    }

    pub(super) async fn anilist_viewer(&self) -> Result<String, MetaError> {
        use std::hash::{Hash, Hasher};
        let token = self.config.anilist_token.trim();
        if token.is_empty() {
            return Err(MetaError::NotFound);
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        token.hash(&mut hasher);
        let key = format!("anilist-viewer|{:x}", hasher.finish());
        if let Some(name) = self.cache.get(&key).await {
            return Ok(name);
        }
        let body = self.send_json(anilist::viewer_request(token)).await?;
        let name = anilist::viewer_name(&body).ok_or(MetaError::NotFound)?;
        self.cache
            .set(&key, name.clone(), Duration::from_secs(86_400))
            .await;
        Ok(name)
    }

    pub(super) async fn send_json(&self, request: HttpRequest) -> Result<Value, MetaError> {
        let mut last = MetaError::Unavailable("no attempt".into());
        for _ in 0..3 {
            match self.fetcher.fetch(request.clone()).await {
                Ok(r) if r.status == 200 => {
                    return serde_json::from_str(&r.body)
                        .map_err(|e| MetaError::Unavailable(e.to_string()));
                }
                Ok(r) if r.status == 404 => return Err(MetaError::NotFound),
                Ok(r) if !tmdb::should_retry(r.status) => {
                    return Err(MetaError::Unavailable(format!("status {}", r.status)));
                }
                Ok(r) => last = MetaError::Unavailable(format!("status {}", r.status)),
                Err(FetchError::Network(e)) => last = MetaError::Unavailable(e),
            }
        }
        Err(last)
    }

    pub(super) async fn tvdb_token(&self) -> Result<String, MetaError> {
        let key = self.config.tvdb_api_key.trim();
        if key.is_empty() {
            return Err(MetaError::NotFound);
        }
        if let Some(token) = self.cache.get("tvdb-token").await {
            return Ok(token);
        }
        let login = self.send_json(tvdb::login_request(key)).await?;
        let token = tvdb::token(&login)
            .ok_or_else(|| MetaError::Unavailable("tvdb login rejected".into()))?;
        self.cache
            .set(
                "tvdb-token",
                token.clone(),
                Duration::from_secs(25 * 86_400),
            )
            .await;
        Ok(token)
    }
}
