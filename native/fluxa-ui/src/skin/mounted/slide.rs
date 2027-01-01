use super::*;

/// The values a settings bar can land on, as its template describes them.
pub(super) struct SliderRange {
    key: String,
    min: f64,
    max: f64,
    step: f64,
    stops: Vec<f64>,
}

impl SliderRange {
    pub(super) fn of(node: &Resolved) -> Self {
        let number = |name: &str| prop(node, name).parse::<f64>().unwrap_or(0.0);
        Self {
            key: prop(node, "setting").into_owned(),
            min: number("min"),
            max: number("max"),
            step: number("step"),
            stops: prop(node, "stops")
                .split(',')
                .filter_map(|stop| stop.trim().parse().ok())
                .collect(),
        }
    }

    pub(super) fn value_at(&self, fraction: f64) -> Option<f64> {
        if self.key.is_empty() {
            return None;
        }
        if let Some(last) = self.stops.len().checked_sub(1) {
            return self.stops.get((fraction * last as f64).round() as usize).copied();
        }
        if self.max <= self.min || self.step <= 0.0 {
            return None;
        }
        let steps = ((self.max - self.min) * fraction / self.step).round();
        let snapped = (self.min + steps * self.step).clamp(self.min, self.max);
        Some((snapped * 1000.0).round() / 1000.0)
    }

    pub(super) fn change(self, value: f64) -> (String, Value) {
        let whole = self.step.fract() == 0.0;
        let value = if whole { serde_json::json!(value as i64) } else { serde_json::json!(value) };
        (self.key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(min: f64, max: f64, step: f64, stops: &[f64]) -> SliderRange {
        SliderRange { key: "k".to_owned(), min, max, step, stops: stops.to_vec() }
    }

    #[test]
    fn drag_snaps_to_step() {
        let bar = range(50.0, 200.0, 5.0, &[]);
        assert_eq!(bar.value_at(0.0), Some(50.0));
        assert_eq!(bar.value_at(0.34), Some(100.0));
        assert_eq!(bar.value_at(1.0), Some(200.0));
    }

    #[test]
    fn stops_are_evenly_spaced_on_the_bar() {
        let bar = range(1.0, 720.0, 1.0, &[1.0, 12.0, 24.0, 720.0]);
        assert_eq!(bar.value_at(0.0), Some(1.0));
        assert_eq!(bar.value_at(0.4), Some(12.0));
        assert_eq!(bar.value_at(1.0), Some(720.0));
    }

    #[test]
    fn fractional_steps_do_not_drift() {
        assert_eq!(range(0.0, 1.0, 0.05, &[]).value_at(0.35), Some(0.35));
    }
}
