use super::*;

pub(super) struct PrefetchPlan {
    pub(super) tree: Arc<Vec<Resolved>>,
    pub(super) sheet: Arc<crate::theme::stylesheet::Sheet>,
    pub(super) key: Option<crate::geometry::metrics::MetricsKey>,
    pub(super) view: Vec2,
    pub(super) ppp: f32,
    pub(super) requests: Vec<(String, [u32; 2])>,
    pub(super) logos: Vec<(String, [u32; 2])>,
    pub(super) issued: Option<std::time::Instant>,
}

pub(super) const PREFETCH_REISSUE: std::time::Duration = std::time::Duration::from_millis(250);

pub(super) const PREFETCH_PLANS: usize = 6;

const PREFETCH_BYTES: usize = 64 * 1024 * 1024;
const LOW_MEMORY_PREFETCH_BYTES: usize = 128 * 1024 * 1024;

thread_local! {
    static PREFETCH: RefCell<Vec<PrefetchPlan>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn prefetch<A: HomeAssets>(env: &Env<'_, A>, tree: &Arc<Vec<Resolved>>) {
    let sheet = crate::theme::stylesheet::sheet();
    PREFETCH.with(|plans| {
        let mut plans = plans.borrow_mut();
        let at = plans.iter().position(|plan| {
            Arc::ptr_eq(&plan.tree, tree)
                && Arc::ptr_eq(&plan.sheet, &sheet)
                && plan.key == crate::geometry::metrics::active_key()
                && plan.view == env.view.get()
                && plan.ppp == env.ppp
        });
        let at = at.unwrap_or_else(|| {
            let mut requests = Vec::new();
            let mut logos = Vec::new();
            plan_prefetch(env, tree, None, None, &mut requests, &mut logos);
            if plans.len() >= PREFETCH_PLANS {
                plans.remove(0);
            }
            plans.push(PrefetchPlan {
                tree: tree.clone(),
                sheet,
                key: crate::geometry::metrics::active_key(),
                view: env.view.get(),
                ppp: env.ppp,
                requests,
                logos,
                issued: None,
            });
            plans.len() - 1
        });
        if plans[at]
            .issued
            .is_some_and(|issued| issued.elapsed() < PREFETCH_REISSUE)
        {
            return;
        }
        plans[at].issued = Some(std::time::Instant::now());
        let mut assets = env.assets.borrow_mut();
        let mut bytes = 0;
        let budget = if fluxa_artwork::low_memory() {
            LOW_MEMORY_PREFETCH_BYTES
        } else {
            PREFETCH_BYTES
        };
        for (url, target) in &plans[at].requests {
            bytes += target[0] as usize * target[1] as usize * 4;
            if bytes > budget {
                break;
            }
            assets.prefetch_for(Some(url), *target, ArtworkPriority::Prefetch);
        }
        for (id, target) in &plans[at].logos {
            let Some(card) = crate::widgets::card_registry::card(id) else {
                continue;
            };
            crate::widgets::card_logos::want(&card);
            if let Some(url) = crate::widgets::card_logos::logo_of(&card) {
                assets.prefetch_for(Some(&url), *target, ArtworkPriority::Prefetch);
            }
        }
    });
}

pub(super) fn plan_prefetch<A: HomeAssets>(
    env: &Env<'_, A>,
    nodes: &[Resolved],
    hint: Option<f32>,
    expand: Option<f32>,
    into: &mut Vec<(String, [u32; 2])>,
    logos: &mut Vec<(String, [u32; 2])>,
) {
    for node in nodes.iter().filter(|node| !is_float(node)) {
        if node.lazy.is_some() {
            plan_prefetch(env, &lazy::head(node), hint, expand, into, logos);
            continue;
        }
        let width = card_width(node, env).or(hint);
        let expand = if prop(node, "expand").is_empty() || !prop(node, "expandOff").is_empty() {
            expand
        } else {
            width
        };
        let expanded_only =
            node.props.get("expandedOnly").is_some_and(truthy) || !prop(node, "logoOf").is_empty();
        if expanded_only && matches!(node.kind.as_str(), "image" | "video") {
            let Some(base) = expand else {
                continue;
            };
            let logo = prop(node, "logoOf").into_owned();
            if !logo.is_empty() {
                let share = prop(node, "share").parse::<f32>().unwrap_or(1.0);
                let size = Vec2::new(
                    node.width
                        .unwrap_or_else(|| expanded_width(base, 1.0) * share),
                    node.height.unwrap_or(base * 1.5),
                );
                logos.push((logo, crate::artwork_target_size(size, env.ppp)));
            } else if node.kind == "image"
                && let Some(url) = node.src.clone().filter(|url| !url.is_empty())
            {
                let size = Vec2::new(expanded_width(base, 1.0), node.height.unwrap_or(base * 1.5));
                into.push((url, crate::artwork_target_size(size, env.ppp)));
            }
            continue;
        }
        if node.kind == "image" {
            let style = class_parts(node, None)
                .map(|(rule, modifiers)| crate::theme::stylesheet::base_with(&rule, &modifiers));
            let size = match (width, style.and_then(|style| style.aspect)) {
                (Some(width), Some(ratio)) => Vec2::new(width, width / ratio),
                (Some(width), None) if node.fill || style.is_some_and(|style| style.fill_space) => {
                    Vec2::new(width, width * 0.56)
                }
                _ => Vec2::new(env.view.get().x, env.view.get().y * 0.62),
            };
            let target = if prop(node, "fit") == "cover" {
                crate::backdrop_target_size(env.view.get().x, env.ppp)
            } else {
                crate::artwork_target_size(size, env.ppp)
            };
            if let Some(url) = node.src.clone().filter(|url| !url.is_empty()) {
                into.push((url, target));
            }
        }
        if !node.children.is_empty() {
            plan_subtree(env, &node.children, width, expand, into, logos);
        }
    }
}

pub(super) fn warm_float<A: HomeAssets>(env: &Env<'_, A>, float: &Resolved) {
    let (mut art, mut logos) = (Vec::new(), Vec::new());
    plan_prefetch(
        env,
        &float.children,
        float.width,
        None,
        &mut art,
        &mut logos,
    );
    let mut assets = env.assets.borrow_mut();
    for (url, target) in &art {
        assets.prefetch_for(Some(url), *target, ArtworkPriority::Visible);
    }
}

type Wanted = Vec<(String, [u32; 2])>;

struct Subtree {
    children: Arc<Vec<Resolved>>,
    requests: Wanted,
    logos: Wanted,
}

#[derive(Default)]
struct Subtrees {
    stamp: Option<Stamp>,
    entries: HashMap<(usize, u32, u32), Subtree, crate::util::fast::Build>,
}

type Stamp = (u64, Option<crate::geometry::metrics::MetricsKey>, [u32; 3]);

const SUBTREE_LIMIT: usize = 4096;

thread_local! {
    static SUBTREES: RefCell<Subtrees> = RefCell::new(Subtrees::default());
}

fn plan_subtree<A: HomeAssets>(
    env: &Env<'_, A>,
    children: &Arc<Vec<Resolved>>,
    hint: Option<f32>,
    expand: Option<f32>,
    into: &mut Wanted,
    logos: &mut Wanted,
) {
    let view = env.view.get();
    let stamp = (
        crate::theme::stylesheet::generation(),
        crate::geometry::metrics::active_key(),
        [view.x.to_bits(), view.y.to_bits(), env.ppp.to_bits()],
    );
    let slot = (
        Arc::as_ptr(children) as usize,
        hint.map_or(u32::MAX, f32::to_bits),
        expand.map_or(u32::MAX, f32::to_bits),
    );
    let hit = SUBTREES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.stamp != Some(stamp) || cache.entries.len() >= SUBTREE_LIMIT {
            cache.entries.clear();
            cache.stamp = Some(stamp);
        }
        let Some(found) = cache
            .entries
            .get(&slot)
            .filter(|found| Arc::ptr_eq(&found.children, children))
        else {
            return false;
        };
        into.extend_from_slice(&found.requests);
        logos.extend_from_slice(&found.logos);
        true
    });
    if hit {
        return;
    }
    let (from, logos_from) = (into.len(), logos.len());
    plan_prefetch(env, children, hint, expand, into, logos);
    let entry = Subtree {
        children: children.clone(),
        requests: into[from..].to_vec(),
        logos: logos[logos_from..].to_vec(),
    };
    SUBTREES.with(|cache| cache.borrow_mut().entries.insert(slot, entry));
}
