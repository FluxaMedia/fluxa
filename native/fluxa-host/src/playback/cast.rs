use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use web_time::Instant;

use fluxa_ui::{PanelRow, PlayerPanel, localized};

#[cfg(not(target_arch = "wasm32"))]
mod net;

#[cfg(target_arch = "wasm32")]
mod net {
    use std::sync::mpsc::{Receiver, Sender};

    use super::{Cmd, Device, Event};

    pub(super) fn discover(_: Sender<Device>) {}

    pub(super) fn lan_url(url: &str) -> String {
        url.to_owned()
    }

    pub(super) fn start(
        _: Device,
        _: String,
        _: String,
        _: f64,
        events: Sender<Event>,
        _: Receiver<Cmd>,
    ) {
        let _ = events.send(Event::Failed(
            "casting is not available in the browser".to_owned(),
        ));
    }
}

const SEEK_STEP: f64 = 10.0;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Protocol {
    Dlna,
    Chromecast,
    Fcast,
    Roku,
    Airplay,
}

impl Protocol {
    fn key(self) -> &'static str {
        match self {
            Protocol::Dlna => "dlna",
            Protocol::Chromecast => "chromecast",
            Protocol::Fcast => "fcast",
            Protocol::Roku => "roku",
            Protocol::Airplay => "airplay",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        [
            Protocol::Dlna,
            Protocol::Chromecast,
            Protocol::Fcast,
            Protocol::Roku,
            Protocol::Airplay,
        ]
        .into_iter()
        .find(|protocol| protocol.key() == key)
    }

    fn label(self) -> &'static str {
        match self {
            Protocol::Dlna => "DLNA",
            Protocol::Chromecast => "Chromecast",
            Protocol::Fcast => "FCast",
            Protocol::Roku => "Roku",
            Protocol::Airplay => "AirPlay",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Device {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) protocol: Protocol,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) control_url: Option<String>,
}

const MY_TV: &str = "my_tv";

impl Device {
    pub(crate) fn save(&self, storage: &fluxa_effects::Storage) {
        let _ = storage.write_json(
            MY_TV,
            &serde_json::json!({
                "id": self.id,
                "name": self.name,
                "protocol": self.protocol.key(),
                "host": self.host,
                "port": self.port,
                "controlUrl": self.control_url,
            }),
        );
    }

    pub(crate) fn saved(storage: &fluxa_effects::Storage) -> Option<Self> {
        let value = storage.read_json(MY_TV).ok().flatten()?;
        let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
        Some(Self {
            id: text("id")?.to_owned(),
            name: text("name")?.to_owned(),
            protocol: Protocol::from_key(text("protocol")?)?,
            host: text("host")?.to_owned(),
            port: u16::try_from(value.get("port")?.as_u64()?).ok()?,
            control_url: text("controlUrl").map(ToOwned::to_owned),
        })
    }
}

pub(crate) enum Cmd {
    Pause,
    Resume,
    Seek(f64),
    Stop,
}

pub(crate) enum Event {
    Ready,
    Failed(String),
    Position { seconds: f64, playing: bool },
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Row {
    Close,
    Toggle,
    Rewind,
    Forward,
    Stop,
    Device(usize),
}

struct Active {
    name: String,
    ready: bool,
    playing: bool,
    position: f64,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct Cast {
    devices: Vec<Device>,
    discovery: Option<Receiver<Device>>,
    scan_until: Option<Instant>,
    events: Option<Receiver<Event>>,
    control: Option<Sender<Cmd>>,
    active: Option<Active>,
    error: Option<String>,
}

impl Cast {
    pub(crate) fn scan(&mut self) {
        if self.scan_until.is_some_and(|until| until > Instant::now()) {
            return;
        }
        let (tx, rx) = channel();
        self.devices.clear();
        self.discovery = Some(rx);
        self.scan_until = Some(Instant::now() + Duration::from_secs(5));
        net::discover(tx);
    }

    pub(crate) fn listing(&self) -> Vec<(String, &'static str)> {
        self.devices
            .iter()
            .map(|device| (device.name.clone(), device.protocol.label()))
            .collect()
    }

    pub(crate) fn device_count(&self) -> usize {
        self.devices.len()
    }

    pub(crate) fn casting(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn scanning(&self) -> bool {
        self.scan_until.is_some_and(|until| until > Instant::now())
    }

    pub(crate) fn poll(&mut self) {
        if let Some(discovery) = &self.discovery {
            while let Ok(device) = discovery.try_recv() {
                if !self.devices.iter().any(|known| known.id == device.id) {
                    self.devices.push(device);
                }
            }
        }
        let Some(events) = &self.events else {
            return;
        };
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Ready => {
                    if let Some(active) = self.active.as_mut() {
                        active.ready = true;
                        active.since = Instant::now();
                    }
                }
                Event::Failed(error) => {
                    self.error = Some(error);
                    if self.active.as_ref().is_some_and(|active| !active.ready) {
                        self.active = None;
                        self.control = None;
                    }
                }
                Event::Position { seconds, playing } => {
                    if let Some(active) = self.active.as_mut() {
                        active.position = seconds;
                        active.playing = playing;
                        active.since = Instant::now();
                    }
                }
            }
        }
    }

    pub(crate) fn start(&mut self, device: Device, media_url: &str, title: &str, resume: f64) {
        self.stop();
        let (events_tx, events_rx) = channel();
        let (control_tx, control_rx) = channel();
        self.error = None;
        self.events = Some(events_rx);
        self.control = Some(control_tx);
        self.active = Some(Active {
            name: device.name.clone(),
            ready: false,
            playing: true,
            position: resume,
            since: Instant::now(),
        });
        net::start(
            device,
            net::lan_url(media_url),
            title.to_owned(),
            resume,
            events_tx,
            control_rx,
        );
    }

    pub(crate) fn stop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.send(Cmd::Stop);
        }
        self.active = None;
    }

    fn position(&self) -> f64 {
        match &self.active {
            Some(active) if active.playing => {
                active.position + active.since.elapsed().as_secs_f64()
            }
            Some(active) => active.position,
            None => 0.0,
        }
    }

    fn send(&mut self, command: Cmd) {
        if let Some(control) = &self.control {
            let _ = control.send(command);
        }
    }

    pub(crate) fn toggle(&mut self) {
        let position = self.position();
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let playing = !active.playing;
        active.position = position;
        active.since = Instant::now();
        active.playing = playing;
        self.send(if playing { Cmd::Resume } else { Cmd::Pause });
    }

    fn seek_by(&mut self, delta: f64) {
        let target = (self.position() + delta).max(0.0);
        if let Some(active) = self.active.as_mut() {
            active.position = target;
            active.since = Instant::now();
        }
        self.send(Cmd::Seek(target));
    }

    pub(crate) fn rows(&self) -> Vec<Row> {
        if self.active.is_some() {
            return vec![
                Row::Close,
                Row::Toggle,
                Row::Rewind,
                Row::Forward,
                Row::Stop,
            ];
        }
        std::iter::once(Row::Close)
            .chain((0..self.devices.len()).map(Row::Device))
            .collect()
    }

    pub(crate) fn device(&self, index: usize) -> Option<Device> {
        self.devices.get(index).cloned()
    }

    pub(crate) fn apply(&mut self, row: Row) {
        match row {
            Row::Toggle => self.toggle(),
            Row::Rewind => self.seek_by(-SEEK_STEP),
            Row::Forward => self.seek_by(SEEK_STEP),
            Row::Stop => self.stop(),
            Row::Close | Row::Device(_) => {}
        }
    }

    pub(crate) fn model(&self, language: &str) -> PlayerPanel {
        let text = |key: &str| localized(key, language);
        let message = match (&self.active, &self.error) {
            (_, Some(error)) => Some(error.clone()),
            (Some(active), None) if !active.ready => Some(text("player.cast_connecting")),
            (Some(active), None) => Some(text("player.casting_to").replace("%s", &active.name)),
            (None, None) if self.scanning() => Some(text("player.cast_searching")),
            (None, None) if self.devices.is_empty() => Some(text("player.cast_no_devices")),
            (None, None) => None,
        };
        let rows = self
            .rows()
            .into_iter()
            .map(|row| match row {
                Row::Toggle => PanelRow {
                    label: text(
                        if self.active.as_ref().is_some_and(|active| active.playing) {
                            "player.pause"
                        } else {
                            "player.play"
                        },
                    ),
                    value: None,
                    primary: true,
                    ..Default::default()
                },
                Row::Close => PanelRow {
                    label: text("player.back"),
                    back: true,
                    ..Default::default()
                },
                Row::Rewind => PanelRow {
                    label: format!("-{SEEK_STEP:.0}s"),
                    value: None,
                    primary: false,
                    ..Default::default()
                },
                Row::Forward => PanelRow {
                    label: format!("+{SEEK_STEP:.0}s"),
                    value: None,
                    primary: false,
                    ..Default::default()
                },
                Row::Stop => PanelRow {
                    label: text("player.stop_casting"),
                    value: None,
                    primary: false,
                    ..Default::default()
                },
                Row::Device(index) => PanelRow {
                    label: self.devices[index].name.clone(),
                    value: Some(self.devices[index].protocol.label().to_owned()),
                    primary: false,
                    ..Default::default()
                },
            })
            .collect();
        PlayerPanel {
            title: text("player.cast"),
            message,
            rows,
            ..Default::default()
        }
    }
}
