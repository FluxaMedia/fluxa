use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScrollKey {
    Screen(Route),
    Row(Route, usize),
    Pane(Route, usize),
    Chips,
    Strip(&'static str),
}

impl ScrollKey {
    pub(crate) fn axis(self) -> usize {
        match self {
            Self::Screen(_) | Self::Pane(..) => 1,
            _ => 0,
        }
    }

    pub(crate) fn id(self) -> fluxa_ui::ScrollId {
        match self {
            Self::Screen(_) => fluxa_ui::ScrollId::Screen,
            Self::Row(_, row) => fluxa_ui::ScrollId::Row(row),
            Self::Pane(_, pane) => fluxa_ui::ScrollId::Pane(pane),
            Self::Chips => fluxa_ui::ScrollId::Chips,
            Self::Strip(name) => fluxa_ui::ScrollId::Strip(name),
        }
    }
}

#[derive(Default)]
pub(crate) struct ScrollStore {
    offsets: HashMap<ScrollKey, f32>,
}

impl ScrollStore {
    pub(crate) fn reset(&mut self, key: ScrollKey) {
        self.offsets.remove(&key);
    }

    fn get(&self, key: ScrollKey) -> f32 {
        self.offsets.get(&key).copied().unwrap_or(0.0)
    }

    fn panes(&self, route: Route) -> Vec<f32> {
        let len = self
            .offsets
            .keys()
            .filter_map(|key| match key {
                ScrollKey::Pane(owner, pane) if *owner == route => Some(pane + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        (0..len)
            .map(|pane| self.get(ScrollKey::Pane(route, pane)))
            .collect()
    }

    fn rows(&self, route: Route) -> Vec<f32> {
        let len = self
            .offsets
            .keys()
            .filter_map(|key| match key {
                ScrollKey::Row(owner, row) if *owner == route => Some(row + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        (0..len)
            .map(|row| self.get(ScrollKey::Row(route, row)))
            .collect()
    }
}

impl RendererState {
    pub(crate) fn scroll_get(&self, key: ScrollKey) -> f32 {
        self.scroll.get(key)
    }

    pub(crate) fn scroll_set(&mut self, key: ScrollKey, value: f32) {
        self.home.glide_scroll = false;
        self.scroll.offsets.insert(key, value);
        self.scroll_mirror(key, value);
    }

    pub(crate) fn scroll_reset(&mut self, key: ScrollKey) {
        self.home.glide_scroll = false;
        self.scroll.offsets.remove(&key);
        self.scroll_mirror(key, 0.0);
    }

    pub(crate) fn scroll_reset_rows(&mut self, route: Route) {
        let keys: Vec<_> = self
            .scroll
            .offsets
            .keys()
            .copied()
            .filter(|key| matches!(key, ScrollKey::Row(owner, _) if *owner == route))
            .collect();
        for key in keys {
            self.scroll_reset(key);
        }
    }

    pub(crate) fn scroll_reset_panes(&mut self, route: Route) {
        self.scroll
            .offsets
            .retain(|key, _| !matches!(key, ScrollKey::Pane(owner, _) if *owner == route));
    }

    pub(crate) fn scroll_clamp_panes(&mut self) -> bool {
        if self.touch_start.is_some() || self.active_scroll.is_some() {
            return false;
        }
        let (route, regions) = &self.scroll_regions;
        let mut clamped = false;
        for region in regions {
            if let fluxa_ui::ScrollId::Pane(pane) = region.id
                && let Some(offset) = self.scroll.offsets.get_mut(&ScrollKey::Pane(*route, pane))
                && *offset > region.max
            {
                *offset = region.max;
                clamped = true;
            }
        }
        clamped
    }

    pub(crate) fn scroll_reset_screens(&mut self) {
        let keys: Vec<_> = self
            .scroll
            .offsets
            .keys()
            .copied()
            .filter(|key| matches!(key, ScrollKey::Screen(_)))
            .collect();
        for key in keys {
            self.scroll_reset(key);
        }
    }

    pub(crate) fn scroll_sync_models(&mut self) {
        self.home.scroll_offset = self.scroll.get(ScrollKey::Screen(Route::Home));
        self.home.row_scroll_offsets = self.scroll.rows(active_route(self));
        self.folder.row_scroll_offsets = self.scroll.rows(Route::Folder);
        self.home.pane_scroll_offsets = self.scroll.panes(active_route(self));
        for row in 0..self.detail.row_scroll_offsets.len() {
            self.detail.row_scroll_offsets[row] =
                self.scroll.get(ScrollKey::Row(Route::Detail, row));
        }
        let chips = self.scroll.get(ScrollKey::Chips);
        if let Some(player) = self.player.as_mut() {
            player.source_list_mut().source_chips_offset = chips;
        }
    }

    pub(crate) fn scroll_push_strips(&self) {
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        for (key, value) in &self.scroll.offsets {
            if let ScrollKey::Strip(name) = key {
                fluxa_ui::set_strip_offset(
                    &gpu.ui,
                    name,
                    *value,
                );
            }
        }
    }

    fn scroll_mirror(&mut self, key: ScrollKey, value: f32) {
        if let ScrollKey::Row(route, row) = key
            && route == active_route(self)
        {
            mirror_row(&mut self.home.row_scroll_offsets, row, value);
        }
        match key {
            ScrollKey::Screen(Route::Home) => self.home.scroll_offset = value,
            ScrollKey::Row(Route::Folder, row) => {
                mirror_row(&mut self.folder.row_scroll_offsets, row, value)
            }
            ScrollKey::Row(Route::Detail, row) => {
                if let Some(offset) = self.detail.row_scroll_offsets.get_mut(row) {
                    *offset = value;
                }
            }
            ScrollKey::Chips => {
                if let Some(player) = self.player.as_mut() {
                    player.source_list_mut().source_chips_offset = value;
                }
            }
            _ => {}
        }
    }
}

fn mirror_row(offsets: &mut Vec<f32>, row: usize, value: f32) {
    if offsets.len() <= row {
        offsets.resize(row + 1, 0.0);
    }
    offsets[row] = value;
}
