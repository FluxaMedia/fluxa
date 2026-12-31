use super::{EffectExecutor, http_client, str_field};
use crate::executor::core_value;
use serde_json::{Value, json};

impl EffectExecutor {
    /// `search` is the title, given only for something animated: another film of that
    /// name must not lend its characters.
    pub(in crate::executor) async fn fetch_characters(&self, payload: &Value) -> Result<Value, String> {
        let client = http_client()?;
        let id = str_field(payload, "id");
        let resolver = self.anime_id_resolver(&client).await;
        // An episode tells the season, whose characters the first one may not have.
        let found = [false, true].into_iter().find_map(|whole_title| {
            fluxa_aggmeta::anilist_target::anilist_target(&resolver, id, whole_title)
        });
        let characters = match core_value(
            "animeCharacters",
            json!({
                "step": "request",
                "id": found.map(|target| target.media_id),
                "search": str_field(payload, "search"),
            }),
        )
        // Nothing to ask by: neither an anime's id nor a title.
        .filter(Value::is_object)
        {
            Some(plan) => {
                let response = Self::provider_get(&client, &plan, "AniList").await?;
                core_value("animeCharacters", json!({"step": "read", "response": response}))
            }
            None => None,
        };
        Ok(json!({"id": id, "characters": characters.unwrap_or_else(|| json!([]))}))
    }
}
