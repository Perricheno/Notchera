//! The iPhone link's commands and what arrives from the phone
//! (`pages::iphone`, `services::iphone`, `poni_core::phonelink`). A child of
//! `app`.
//!
//! Nothing runs until Connect iPhone is pressed. From then on the receiver is
//! one thread asleep in `accept`, and the minute timer checks that the network
//! is still a Private one.

use super::App;
use crate::events::AppEvent;
use crate::icons::Icon;
use crate::pages::iphone::{summary, IphoneCmd, Pairing, PhoneRow};
use crate::services::{self, iphone};
use crate::state::InlineAction;
use poni_core::datetime::LocalDateTime;
use poni_core::geom::palette;
use poni_core::phonedrop::QrMatrix;
use poni_core::phonelink::server::{Event, Key, Server, SETUP_FOR};
use poni_core::phonelink::{key_hash, Battery, Payload, Phone, Readings, Saved, MAX_PHONES};
use std::mem::discriminant;
use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

#[derive(Default)]
pub(super) struct State {
    saved: Saved,
    readings: Readings,
    server: Option<Server>,
    /// The phone whose QR code is up, and since when.
    pairing: Option<(u32, Instant)>,
    /// What phones not yet allowed sent: the newest of each kind.
    held: Vec<(u32, Payload)>,
    /// The phone the Allow notice is about.
    asked: u32,
    /// The text last shared, for the notice's Copy.
    shared: String,
}

fn today() -> String {
    let t: LocalDateTime = crate::clock::local_now();
    t.day_key()
}

impl App {
    /// At launch: the readings show, and receiving starts if it was left on.
    pub(super) fn iphone_start(&mut self) {
        self.iphone.saved = iphone::load_saved();
        self.iphone.readings = iphone::load_readings();
        if self.iphone.saved.enabled && !self.iphone.saved.phones.is_empty() {
            self.iphone_listen();
        }
        self.iphone_view();
    }

    /// Each minute: an old QR code goes away, a new day moves the week on,
    /// and the receiver follows the network (none on a Public one).
    pub(super) fn iphone_tick(&mut self) {
        let s = &self.iphone.saved;
        if self.selftest.is_some() || (s.phones.is_empty() && self.iphone.readings.days.is_empty()) {
            return;
        }
        if self.iphone.pairing.is_some_and(|(_, at)| at.elapsed() >= SETUP_FOR) {
            self.iphone_end_pairing();
        }
        if self.iphone.saved.enabled && !self.iphone.saved.phones.is_empty() {
            self.iphone_listen();
        }
        self.iphone_view();
    }

    /// Start the receiver, or move or stop it as the network now asks.
    fn iphone_listen(&mut self) {
        let address = iphone::private_address();
        let p = &mut self.iphone;
        let ip = match address {
            Ok(ip) => IpAddr::V4(ip),
            Err(why) => {
                if p.server.take().is_some() {
                    crate::pinfo!("iphone: stopped, the network isn't private");
                }
                self.st.iphone.error = Some(why.into());
                return;
            }
        };
        if p.server.as_ref().is_none_or(|s| s.addr().ip() != ip) {
            p.server = None;
            let sink = self.sink.clone();
            match Server::start(SocketAddr::new(ip, iphone::PORT), services::phonedrop::pc_name(), move |e| sink.send(AppEvent::Iphone(e))) {
                Ok(s) => {
                    crate::pinfo!("iphone: listening on {}", s.addr());
                    p.server = Some(s);
                }
                Err(e) => {
                    crate::pwarn!("iphone: port {} unavailable ({e})", iphone::PORT);
                    self.st.iphone.error = Some(format!("Couldn't open port {} on this PC: something else is using it.", iphone::PORT));
                    return;
                }
            }
        }
        self.st.iphone.error = None;
        self.iphone_keys();
    }

    fn iphone_keys(&self) {
        if let Some(s) = &self.iphone.server {
            s.set_keys(self.iphone.saved.phones.iter().map(|p| Key { phone: p.id, hash: p.key.clone(), confirmed: p.confirmed }).collect());
        }
    }

    fn iphone_end_pairing(&mut self) {
        self.iphone.pairing = None;
        self.st.iphone.pairing = None;
        if let Some(s) = &self.iphone.server {
            s.set_setup(None);
        }
    }

    /// Everything Settings and the Health page show, from what is held.
    fn iphone_view(&mut self) {
        let today = today();
        let p = &mut self.iphone;
        if p.readings.prune(&today) {
            iphone::save_readings(&p.readings);
        }
        let v = &mut self.st.iphone;
        v.rows = p.saved.phones.iter().map(|p| PhoneRow { id: p.id, label: p.label.clone(), confirmed: p.confirmed, last_seen: p.last_seen }).collect();
        v.enabled = p.saved.enabled;
        v.listening = p.server.as_ref().map(|s| s.addr().to_string());
        v.battery = p.saved.battery.map(|b| (b.level, b.charging, b.at));
        v.goal = p.saved.goal;
        v.days = p.readings.days.len();
        v.latest = p.readings.days.last_key_value().map(|(date, r)| {
            let day = if *date == today { "Today".to_string() } else { date.clone() };
            format!("{day}: {}", summary(r.steps, r.distance_m, r.active_kcal, r.exercise_min, r.sleep_min, r.heart_rate))
        });
        v.health = p.readings.snapshot(p.saved.goal, &today);
        let health = v.health.clone();
        self.health_readings(health);
        self.settings_dirty();
    }

    pub(super) fn iphone_cmd(&mut self, cmd: IphoneCmd) {
        if cmd != IphoneCmd::DeleteData {
            self.st.iphone.confirm_delete = false;
        }
        match cmd {
            IphoneCmd::Connect => self.iphone_connect(),
            IphoneCmd::Done => self.iphone_end_pairing(),
            IphoneCmd::Allow(id) => self.iphone_allow(id),
            IphoneCmd::Forget(id) => {
                if self.iphone.pairing.is_some_and(|(p, _)| p == id) {
                    self.iphone_end_pairing();
                }
                self.iphone.saved.phones.retain(|p| p.id != id);
                self.iphone.held.retain(|(p, _)| *p != id);
                if self.iphone.saved.phones.is_empty() {
                    self.iphone.saved.enabled = false;
                    self.iphone.server = None;
                    self.st.iphone.error = None;
                }
                iphone::save_saved(&self.iphone.saved);
                self.iphone_keys();
            }
            IphoneCmd::Receive(on) => {
                self.iphone.saved.enabled = on;
                iphone::save_saved(&self.iphone.saved);
                if on {
                    self.iphone_listen();
                } else {
                    self.iphone_end_pairing();
                    self.iphone.server = None;
                    self.st.iphone.error = None;
                }
            }
            IphoneCmd::Goal(d) => {
                let goal = i64::from(self.iphone.saved.goal) + i64::from(d) * 500;
                self.iphone.saved.goal = goal.clamp(1_000, 50_000) as u32;
                iphone::save_saved(&self.iphone.saved);
            }
            IphoneCmd::DeleteData => {
                if self.st.iphone.confirm_delete {
                    self.st.iphone.confirm_delete = false;
                    self.iphone.readings = Readings::default();
                    self.iphone.saved.battery = None;
                    self.iphone.held.clear();
                    iphone::delete_readings();
                    iphone::save_saved(&self.iphone.saved);
                } else {
                    self.st.iphone.confirm_delete = true;
                }
            }
        }
        self.iphone_view();
    }

    /// A new key, a QR code with its setup page, and the receiver to serve it.
    fn iphone_connect(&mut self) {
        self.iphone_end_pairing();
        // Keys shown before that no phone ever used.
        self.iphone.saved.phones.retain(|p| p.confirmed || p.last_seen.is_some());
        if self.iphone.saved.phones.len() >= MAX_PHONES {
            self.st.iphone.error = Some("That's the most phones. Remove one first.".into());
            return;
        }
        let Some(token) = iphone::new_token() else {
            self.st.iphone.error = Some("Windows couldn't make a key.".into());
            return;
        };
        let id = self.iphone.saved.phones.iter().map(|p| p.id).max().unwrap_or(0).max(crate::clock::unix_now() as u32) + 1;
        self.iphone.saved.phones.push(Phone { id, label: "iPhone".into(), key: key_hash(&token), confirmed: false, last_seen: None });
        self.iphone.saved.enabled = true;
        self.iphone_listen();
        let qr = self.iphone.server.as_ref().map(|s| s.setup_url(&token)).and_then(|url| Some((QrMatrix::encode(&url)?, url)));
        match (qr, &self.iphone.server) {
            (Some((qr, url)), Some(server)) => {
                server.set_setup(Some((id, token)));
                self.iphone.pairing = Some((id, Instant::now()));
                self.st.iphone.pairing = Some(Pairing { qr, url });
                iphone::save_saved(&self.iphone.saved);
            }
            // No network to serve it on: the key is thrown away.
            _ => {
                self.iphone.saved.phones.retain(|p| p.id != id);
                self.iphone.saved.enabled = !self.iphone.saved.phones.is_empty();
                self.iphone_keys();
            }
        }
    }

    fn iphone_allow(&mut self, id: u32) {
        let Some(p) = self.iphone.saved.phones.iter_mut().find(|p| p.id == id) else { return };
        p.confirmed = true;
        iphone::save_saved(&self.iphone.saved);
        self.iphone_keys();
        self.iphone_end_pairing();
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.iphone.held).into_iter().partition(|(p, _)| *p == id);
        self.iphone.held = others;
        for (_, payload) in mine {
            self.iphone_apply(payload);
        }
    }

    /// The notice's Allow or Copy.
    pub(super) fn iphone_inline(&mut self, a: InlineAction) {
        if a == InlineAction::CopyShared {
            services::clipboard::set_text(self.hwnd, &self.iphone.shared);
            return;
        }
        self.iphone_allow(self.iphone.asked);
        self.iphone_view();
    }

    pub(super) fn iphone_event(&mut self, e: Event) {
        let now = crate::clock::unix_now();
        let id = match &e {
            Event::Setup { phone, .. } | Event::Data { phone, .. } => *phone,
        };
        // A request that was on its way when the phone was removed.
        let Some(phone) = self.iphone.saved.phones.iter_mut().find(|p| p.id == id) else { return };
        phone.last_seen = Some(now);
        let confirmed = phone.confirmed;
        match e {
            Event::Setup { label, .. } => {
                phone.label = label.into();
            }
            Event::Data { payload, .. } if !confirmed => {
                let label = phone.label.clone();
                let new = !self.iphone.held.iter().any(|(p, _)| *p == id);
                self.iphone.held.retain(|(p, old)| *p != id || discriminant(old) != discriminant(&payload));
                self.iphone.held.push((id, payload));
                if new {
                    self.iphone.asked = id;
                    self.st.notify(Icon::Phone, palette::BLUE, format!("Allow this {label}?"), "It wants to send to this PC", 30.0, None);
                    self.st.set_notice_inline(InlineAction::AllowPhone);
                }
            }
            Event::Data { payload, .. } => self.iphone_apply(payload),
        }
        iphone::save_saved(&self.iphone.saved);
        self.iphone_view();
        self.request_frame();
    }

    fn iphone_apply(&mut self, payload: Payload) {
        let now = crate::clock::unix_now();
        match payload {
            Payload::Health { date, reading } => {
                if self.iphone.readings.add(&date, reading, &today(), now) {
                    iphone::save_readings(&self.iphone.readings);
                }
            }
            Payload::Battery { level, charging } => {
                self.iphone.saved.battery = Some(Battery { level, charging, at: now });
                iphone::save_saved(&self.iphone.saved);
            }
            Payload::Share(text) => {
                let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
                self.iphone.shared = text;
                self.st.notify(Icon::Phone, palette::BLUE, "From your iPhone", line, 12.0, None);
                self.st.set_notice_inline(InlineAction::CopyShared);
            }
        }
    }
}
