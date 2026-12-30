use fluxa_artwork::Priority;

use crate::{RendererState, Route};

pub(crate) fn tick(state: &mut RendererState) {
    if state.route != Route::Detail {
        state.episode_stills = None;
        return;
    }
    let Some(gpu) = state.gpu.as_mut() else {
        return;
    };
    let Some(size) = fluxa_ui::episode_still_size(&gpu.ui) else {
        return;
    };
    let Some(first) = state.detail.episodes.first() else {
        return;
    };
    let queued = (first.id.clone(), state.detail.episodes.len(), size);
    if state.episode_stills.as_ref() == Some(&queued) {
        return;
    }
    state.episode_stills = Some(queued);
    for episode in &state.detail.episodes {
        if !state.detail.episode_view(episode).hide_still {
            let still = episode.thumbnail.as_deref();
            gpu.artwork.texture_for_priority(still, size, Priority::Prefetch);
        }
    }
}
