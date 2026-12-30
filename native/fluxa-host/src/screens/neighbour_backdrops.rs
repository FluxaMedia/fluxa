use std::time::Duration;

use fluxa_artwork::Priority;
use web_time::Instant;

use crate::{RendererState, Route};

const REACH: usize = 2;
const REST: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(crate) struct Neighbours {
    around: Vec<String>,
    since: Option<Instant>,
}

pub(crate) fn tick(state: &mut RendererState) {
    if state.route != Route::Home {
        return;
    }
    let Some(gpu) = state.gpu.as_mut() else {
        return;
    };
    let Some(size) = fluxa_ui::backdrop_size(&gpu.ui) else {
        return;
    };
    let around = state.home.backdrops_around_focus(REACH);
    let neighbours = &mut state.neighbour_backdrops;
    if around != neighbours.around {
        neighbours.around = around;
        neighbours.since = Some(Instant::now());
        gpu.ui.request_repaint_after(REST);
    } else if neighbours.since.is_some_and(|since| since.elapsed() >= REST) {
        neighbours.since = None;
        for url in &neighbours.around {
            gpu.artwork
                .texture_for_priority(Some(url), size, Priority::Prefetch);
        }
    }
}
