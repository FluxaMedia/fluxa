use super::*;

#[derive(Clone, Debug)]
pub struct ChoiceRequest {
    pub key: String,
    pub title: String,
    pub options: Vec<(String, String)>,
    pub selected: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayerGesture {
    Volume(f32),
    VolumeSet(f32),
    VolumeSlide(f32),
    Brightness(f32),
}

#[derive(Clone, Debug, Default)]
pub struct HomeLayout {
    pub choices: Vec<(u64, ChoiceRequest)>,
    pub focusable: Vec<(u64, Rect)>,
    pub clipped: Vec<(u64, Rect)>,
    pub scrolled: Vec<(u64, u64)>,
    pub rail: Vec<u64>,
    pub pane: Vec<u64>,
    pub chosen: Vec<u64>,
    pub neighbors: Vec<(u64, crate::Dir, u64)>,
    pub activated: Option<u64>,
    pub hovered: Option<(u64, Rect)>,
    pub text_input: Option<String>,
    pub text_input_node: Option<u64>,
    pub setting_change: Option<(String, serde_json::Value)>,
    /// Settings bars on screen. A press on one drags its value, not the page.
    pub sliders: Vec<Rect>,
    pub filter_change: Option<(String, String)>,
    /// Core page requests generated when a shelf approaches its loaded end.
    pub load_more: Vec<serde_json::Value>,
    pub seek_to: Option<f64>,
    pub seek_hover: Option<f64>,
    pub filmstrip: Option<Vec<f64>>,
    pub player_gesture: Option<PlayerGesture>,
    pub profiles: Option<ProfilesRequest>,
    pub welcome: Option<WelcomeRequest>,
    pub scroll_max: Option<f32>,
}

impl HomeLayout {
    pub fn target_at(&self, point: Pos2) -> Option<(u64, Rect)> {
        self.focusable
            .iter()
            .rev()
            .find(|(id, rect)| {
                rect.contains(point)
                    && self
                        .clipped
                        .iter()
                        .find(|(cut, _)| cut == id)
                        .is_none_or(|(_, shown)| shown.contains(point))
            })
            .copied()
    }
}

pub fn home_row_of_card(home: &HomeModel, card: usize) -> Option<usize> {
    let mut start = 0;
    for (index, (_, cards, _)) in home.content_rows_with_kind().enumerate() {
        if card < start + cards.len() {
            return Some(index);
        }
        start += cards.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_scrolled_under_a_header_leaves_the_header_clickable() {
        let header = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(100.0, 40.0));
        let row = Rect::from_min_size(Pos2::new(0.0, 20.0), Vec2::new(100.0, 40.0));
        let list = Rect::from_min_size(Pos2::new(0.0, 40.0), Vec2::new(100.0, 200.0));
        let layout = HomeLayout {
            focusable: vec![(1, header), (2, row)],
            clipped: vec![(2, row.intersect(list))],
            ..Default::default()
        };
        assert_eq!(
            layout.target_at(Pos2::new(50.0, 30.0)).map(|hit| hit.0),
            Some(1)
        );
        assert_eq!(
            layout.target_at(Pos2::new(50.0, 50.0)).map(|hit| hit.0),
            Some(2)
        );
    }
}
