use super::*;

pub(super) fn catalog_packs(value: Value) -> Vec<ProfileAvatarPack> {
    value
        .get("packs")
        .and_then(|packs| serde_json::from_value::<Vec<ProfileAvatarPack>>(packs.clone()).ok())
        .unwrap_or_default()
}

pub(crate) fn poll_catalog(state: &mut RendererState) {
    let Some(job) = state.catalog_job.as_ref() else {
        return;
    };
    let Ok(outcome) = job.try_recv() else {
        return;
    };
    state.catalog_job = None;
    let Ok(value) = outcome else {
        return;
    };
    if let Some(session) = state.session.as_ref() {
        session
            .storage()
            .write_json_later("nuvio_avatar_packs", value.clone());
    }
    if let Some(model) = state.profiles.as_mut() {
        model.catalog = catalog_packs(value);
        model.fill_default_avatar();
    }
}

pub(super) fn spawn_discovery(
    executor: EffectExecutor,
    repositories: Vec<String>,
    adding: bool,
) -> PackJob {
    let (sender, receiver) = mpsc::channel();
    let task = async move {
        let fetch = |url: String| executor.json(url);
        let mut results = Vec::new();
        for repository in repositories {
            let packs = discover(&fetch, &repository).await;
            results.push((repository, packs));
        }
        let _ = sender.send(results);
    };
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(task);
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || pollster::block_on(task));
    PackJob { adding, receiver }
}

pub(super) async fn parse_pack<F: Future<Output = Option<Value>>>(
    fetch: &impl Fn(String) -> F,
    manifest_url: &str,
    repository: &str,
) -> Option<ProfileAvatarPack> {
    let pack = fetch(manifest_url.to_owned()).await?;
    let parsed = core_value(
        "profileAvatarPackParse",
        json!({"manifestUrl": manifest_url, "pack": pack}),
    )?;
    let mut pack: ProfileAvatarPack = serde_json::from_value(json!({
        "id": parsed.get("manifestUrl"),
        "repositoryUrl": repository,
        "title": parsed.get("title"),
        "manifestUrl": parsed.get("manifestUrl"),
        "avatars": parsed.get("avatars"),
    }))
    .ok()?;
    pack.avatars.retain(|avatar| !avatar.url.is_empty());
    (!pack.avatars.is_empty()).then_some(pack)
}

pub(super) async fn discover<F: Future<Output = Option<Value>>>(
    fetch: &impl Fn(String) -> F,
    repository: &str,
) -> Result<Vec<ProfileAvatarPack>, String> {
    if let Some(plan) = core_value(
        "profileAvatarPackManifestPlan",
        json!({"repositoryUrl": repository}),
    ) && let Some(manifest) = plan.get("manifestUrl").and_then(Value::as_str)
    {
        return parse_pack(fetch, manifest, repository)
            .await
            .map(|pack| vec![pack])
            .ok_or_else(|| "no_valid_avatars".to_owned());
    }
    let plan = core_value(
        "profileAvatarPackRepositoryPlan",
        json!({"repositoryUrl": repository}),
    )
    .ok_or("invalid_url")?;
    let api = plan
        .get("repositoryApiUrl")
        .and_then(Value::as_str)
        .ok_or("invalid_url")?;
    let info = fetch(api.to_owned()).await.ok_or("repository_not_found")?;
    let plan = core_value(
        "profileAvatarPackDiscoveryPlan",
        json!({"repositoryUrl": repository, "repository": info}),
    )
    .ok_or("repository_not_found")?;
    let reference = plan.get("reference").cloned().unwrap_or(Value::Null);
    let tree_url = plan
        .get("treeApiUrl")
        .and_then(Value::as_str)
        .ok_or("repository_not_found")?;
    let tree = fetch(tree_url.to_owned())
        .await
        .ok_or("repository_not_found")?;
    let catalog = core_value(
        "profileAvatarPackCatalog",
        json!({"repositoryUrl": repository, "reference": reference, "tree": tree}),
    )
    .ok_or("no_packs_found")?;
    let manifests = catalog
        .get("categories")
        .and_then(Value::as_array)
        .map(|categories| {
            categories
                .iter()
                .filter_map(|category| category.get("manifestUrl").and_then(Value::as_str))
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if manifests.is_empty() {
        return Err("no_packs_found".to_owned());
    }
    let packs = futures::future::join_all(
        manifests
            .iter()
            .map(|manifest| parse_pack(fetch, manifest, repository)),
    )
    .await
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if packs.is_empty() {
        return Err("no_valid_avatars".to_owned());
    }
    Ok(packs)
}
