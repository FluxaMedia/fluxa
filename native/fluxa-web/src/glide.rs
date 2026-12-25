use fluxa_host::FluxaHost;

const NOTCH: f32 = 50.0;
const SETTLE_MS: f64 = 60.0;

#[derive(Default)]
pub struct Glide {
    left: (f32, f32),
    at: f64,
}

impl Glide {
    pub fn push(&mut self, host: &FluxaHost, delta: (f32, f32), lines: bool) {
        if !lines && delta.0.abs().max(delta.1.abs()) < NOTCH {
            self.left = (0.0, 0.0);
            host.wheel(delta.0, delta.1);
            return;
        }
        if self.left == (0.0, 0.0) {
            self.at = js_sys::Date::now();
        }
        self.left.0 += delta.0;
        self.left.1 += delta.1;
    }

    pub fn step(&mut self, host: &FluxaHost) {
        if self.left == (0.0, 0.0) {
            return;
        }
        let now = js_sys::Date::now();
        let share = 1.0 - (-(now - self.at) / SETTLE_MS).exp() as f32;
        self.at = now;
        let done = self.left.0.abs().max(self.left.1.abs()) < 1.0;
        let share = if done { 1.0 } else { share };
        let (x, y) = (self.left.0 * share, self.left.1 * share);
        self.left = (self.left.0 - x, self.left.1 - y);
        host.wheel(x, y);
    }
}
