//! OSC in / out and the REST webserver (M7 slice 2). Both follow
//! Preferences › OSC / Webserver and end in [`LavmfxApp::control`].
//!
//! OSC output (feedback): every ~33 ms the values of watched addresses are
//! read and sent when they changed. Watched = a built-in set (composition
//! master / speed / tempo / crossfader, each layer's master, opacity, volume,
//! bypass, solo, name; each clip's `connected` state and name in the active
//! deck) plus every param address a controller has sent to. Everything is
//! resent within a second (a slice per tick) for controllers that connect later.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use lavmfx_core::control::{self, Outcome, Value};
use lavmfx_io::osc::{OscInput, OscOutput};
use lavmfx_io::web::{HttpRequest, WebServer};

use super::LavmfxApp;
use super::prefs::{Osc, Webserver};

#[derive(Default)]
pub struct Remote {
    osc_cfg: Option<Osc>,
    osc_in: Option<OscInput>,
    osc_out: Option<OscOutput>,
    web_cfg: Option<Webserver>,
    web: Option<WebServer>,
    /// mDNS announcement of OSC Query, and the (HTTP port, OSC port) it was made for.
    announce: Option<lavmfx_io::mdns::Announce>,
    announce_cfg: Option<(u16, Option<u16>)>,
    /// Param addresses controllers have used (fed back too).
    watched: BTreeSet<String>,
    /// Last value sent per address.
    sent: HashMap<String, Value>,
    /// Last (connected state, name) sent per clip slot [layer][column]: slots
    /// are sent only when they change (a 10 000-slot `.avc` made ~20 000
    /// strings per tick otherwise).
    slots: Vec<Vec<(i64, String)>>,
    last_feedback: Option<Instant>,
    /// Last full resend (controllers that connect later, e.g. a tablet
    /// opening Open Stage Control, get everything within a second).
    last_full: Option<Instant>,
    /// Feedback ticks (selects the slice of values resent this tick).
    tick: u64,
    /// Buttons held on the web page, and when it last said so.
    web_held: HashMap<lavmfx_core::Id, Instant>,
    pub osc_status: String,
    pub web_status: String,
    /// Tablet grid window offset (layer, column).
    pub grid_off: (usize, usize),
    /// The tablet moved its window: the app's clip grid scrolls to match.
    pub grid_pending: bool,
    /// (lowest layer, first column) the app's clip grid showed last; when it
    /// changes (scrolled in the app), the tablet's window follows.
    pub grid_seen: Option<(usize, usize)>,
    /// Slice Chase effect the tablet's Chase tab controls (index into the
    /// composition's chase effects, see `tablet::chase_effects`); `None` =
    /// the first one that isn't bypassed.
    pub chase_pick: Option<usize>,
}

impl Remote {
    /// Our own OSC Query announcement, while it's on.
    pub fn announced(&self) -> Option<&lavmfx_io::mdns::Announce> {
        self.announce.as_ref()
    }

    /// The OSC output of Preferences › OSC, while it's on.
    pub fn osc_output(&mut self) -> Option<&mut OscOutput> {
        self.osc_out.as_mut()
    }
}

/// `%20` and the like in a URL path turned back into characters.
fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c)))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Readable bind failure ("port 8080 is already used by another program…").
fn bind_error(port: u16, e: &str) -> String {
    if e.contains("in use") || e.contains("os error 98") || e.contains("os error 10048") {
        format!(
            "port {port} is already used by another program; choose another port (e.g. {})",
            port + 1
        )
    } else if e.contains("os error 13") || e.contains("ermission") {
        format!("no permission for port {port}; use a port above 1024")
    } else {
        format!("can't use port {port}: {e}")
    }
}

/// Clip slot changes sent per feedback tick (~30 ticks/s).
const SLOT_BUDGET: usize = 200;

/// Unchanged values are resent once every this many feedback ticks (~1 s).
const REFRESH_TICKS: u64 = 30;

/// The page repeats a held button every 0.5 s; after this long without a
/// word it's let go.
const WEB_HOLD_S: f32 = 2.0;

/// Clip `connected` states.
const EMPTY: i64 = 0;
const DISCONNECTED: i64 = 1;
const CONNECTED: i64 = 3;

impl LavmfxApp {
    /// Once per frame: apply preference changes, handle input, send feedback.
    pub(super) fn tick_remote(&mut self) {
        self.sync_remote();
        self.drop_web_holds();
        let msgs = self.remote.osc_in.as_ref().map(OscInput::poll).unwrap_or_default();
        for m in msgs {
            let what = if m.query {
                "(query)".to_owned()
            } else {
                super::control_monitor::value_text(&m.value)
            };
            self.ctl_mon.note("OSC", format!("{} {what}", m.address));
            if m.address.starts_with("/lavmfx/") {
                self.tablet_osc(&m);
                continue;
            }
            // OSC address patterns (`/composition/layers/*/video/opacity`) hit
            // every match; all of them settle into one undo step together. An
            // address that only looks like a pattern (an effect named "[x]")
            // and matches nothing is tried as written.
            let mut targets = Vec::new();
            if control::is_pattern(&m.address) {
                let sel = self.control_selection();
                targets = control::expand(&mut self.comp, &sel, &m.address);
                log::debug!("osc: {} → {} addresses", m.address, targets.len());
            }
            if targets.is_empty() {
                targets.push(m.address.clone());
            }
            for address in &targets {
                self.osc_message(address, &m.value, m.query);
            }
        }
        let reqs = self.remote.web.as_ref().map(WebServer::poll).unwrap_or_default();
        for r in reqs {
            self.rest(r);
        }
        self.osc_feedback();
        self.prefs_win.osc_status = self.remote.osc_status.clone();
        self.prefs_win.web_status = self.remote.web_status.clone();
    }

    /// One incoming OSC message to a concrete address: a query answers with
    /// the current value, anything else goes to [`Self::control`].
    fn osc_message(&mut self, address: &str, value: &Value, query: bool) {
        if query {
            let sel = self.control_selection();
            if let Some(v) = control::read(&mut self.comp, &sel, address)
                && let Some(out) = self.remote.osc_out.as_mut()
            {
                out.send(address, &v);
            }
            return;
        }
        let out = self.control(address, value.clone());
        match out {
            Outcome::Changed | Outcome::Ignored if !address.ends_with("/connect") => {
                self.remote.watched.insert(address.to_owned());
            }
            Outcome::Unknown => log::debug!("osc: unknown address {address}"),
            _ => {}
        }
        if let Outcome::Action(control::Action::ConnectClip {
            layer,
            column,
            on: true,
        }) = out
            && self.prefs.general.follow_external_triggers
        {
            self.select_only((layer, column));
        }
    }

    fn sync_remote(&mut self) {
        let o = self.prefs.osc.clone();
        if self.remote.osc_cfg.as_ref() != Some(&o) {
            let r = &mut self.remote;
            r.osc_in = None;
            r.osc_out = None;
            r.sent.clear();
            r.slots.clear();
            let mut status = Vec::new();
            if o.input {
                match OscInput::start(o.in_port) {
                    Ok(i) => {
                        r.osc_in = Some(i);
                        status.push(format!("Listening on port {}", o.in_port));
                    }
                    Err(e) => status.push(format!("Error: OSC input: {}", bind_error(o.in_port, &e.to_string()))),
                }
            }
            if o.output {
                match OscOutput::new(&o.out_address, o.out_port, o.bundles) {
                    Ok(out) => {
                        status.push(format!("sending to {}", out.target));
                        r.osc_out = Some(out);
                    }
                    Err(e) => status.push(format!("Output: {e}")),
                }
            }
            r.osc_status = status.join(", ");
            log::info!("OSC: {}", r.osc_status);
            if let Some(e) = status.iter().find(|s| s.starts_with("Error: ")) {
                self.status = e.trim_start_matches("Error: ").to_owned();
            }
            r.osc_cfg = Some(o);
        }
        let w = self.prefs.webserver.clone();
        if self.remote.web_cfg.as_ref() != Some(&w) {
            let r = &mut self.remote;
            r.web = None;
            r.web_status = if w.enabled {
                match WebServer::start(&w.address, w.port) {
                    Ok(s) => {
                        r.web = Some(s);
                        format!("REST API at http://{}:{}/api/v1/composition", w.address, w.port)
                    }
                    Err(e) => format!("Error: webserver: {}", bind_error(w.port, &e.to_string())),
                }
            } else {
                String::new()
            };
            if !r.web_status.is_empty() {
                log::info!("Webserver: {}", r.web_status);
            }
            if let Some(e) = r.web_status.strip_prefix("Error: ") {
                self.status = e.to_owned();
            }
            self.remote.web_cfg = Some(w.clone());
            self.remote.announce_cfg = None; // the status line was rebuilt
        }
        // OSC Query on the network: needs the webserver running.
        let osc_port = self.prefs.osc.input.then_some(self.prefs.osc.in_port);
        let want = (self.remote.web.is_some() && w.announce).then_some((w.port, osc_port));
        if self.remote.announce_cfg != want || (want.is_none() && self.remote.announce.is_some()) {
            let r = &mut self.remote;
            r.announce = None;
            if let Some((http, osc)) = want {
                match lavmfx_io::mdns::Announce::start("LAVMFX", http, osc) {
                    Ok(a) => {
                        r.announce = Some(a);
                        r.web_status += ", OSC Query announced on the network";
                    }
                    Err(e) => r.web_status += &format!(", Error: {e}"),
                }
                log::info!("Webserver: {}", r.web_status);
            }
            r.announce_cfg = want;
        }
    }

    /// OSC Query (`GET /`, `/composition/…`, `?HOST_INFO`, `?VALUE` …): the
    /// OSC address tree as JSON ([`lavmfx_core::oscquery`]).
    fn osc_query(&mut self, r: HttpRequest) {
        use lavmfx_core::oscquery;
        let query = r.query.split('&').next().unwrap_or("").to_owned();
        if query.eq_ignore_ascii_case("HOST_INFO") {
            r.json(&oscquery::host_info("LAVMFX", self.prefs.osc.in_port));
            return;
        }
        let path = url_decode(&r.path);
        let tree = oscquery::tree(&self.comp);
        let Some(node) = oscquery::node(&tree, &path) else {
            r.respond(404, "text/plain", b"no such OSC address".to_vec());
            return;
        };
        if query.is_empty() {
            r.json(node);
        } else {
            match oscquery::attribute(node, &query) {
                Some(v) => r.json(&v),
                // An attribute this node doesn't have.
                None => r.respond(204, "text/plain", Vec::new()),
            }
        }
    }

    fn osc_feedback(&mut self) {
        if self.remote.osc_out.is_none() || self.remote.last_feedback.is_some_and(|t| t.elapsed().as_millis() < 33) {
            return;
        }
        self.remote.last_feedback = Some(Instant::now());
        // Once a second: effect lists are rebuilt. Unchanged values are resent
        // a slice per tick (all within ~1 s), not in one burst: hundreds of
        // datagrams at once overflow the receiver (Open Stage Control dropped some).
        let full = self.remote.last_full.is_none_or(|t| t.elapsed().as_secs_f32() >= 1.0);
        if full {
            self.remote.last_full = Some(Instant::now());
        }
        self.remote.tick = self.remote.tick.wrapping_add(1);
        let mut vals: Vec<(String, Value)> = Vec::new();
        // Changed clip slots: always sent, not part of the slow resend.
        let mut slot_vals: Vec<(String, Value)> = Vec::new();
        let mut params: Vec<String> = [
            "/composition/master",
            "/composition/bypassed",
            "/composition/speed",
            "/composition/tempocontroller/tempo",
            "/composition/crossfader/phase",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let deck = self.comp.active_deck();
        for (li, l) in self.comp.layers.iter().enumerate() {
            let a = format!("/composition/layers/{}", li + 1);
            for p in ["master", "video/opacity", "audio/volume", "bypassed", "solo"] {
                params.push(format!("{a}/{p}"));
            }
            vals.push((format!("{a}/name"), Value::Str(l.name.value.clone())));
            let playing = self
                .playing
                .get(li)
                .and_then(Option::as_ref)
                .filter(|p| p.slot.deck == deck)
                .map(|p| p.slot.col);
            if self.remote.slots.len() <= li {
                self.remote.slots.resize(li + 1, Vec::new());
            }
            let row = &mut self.remote.slots[li];
            row.resize(l.clips.len(), (-1, String::new()));
            for ((ci, c), seen) in l.clips.iter().enumerate().zip(row.iter_mut()) {
                let state = if c.is_empty() {
                    EMPTY
                } else if playing == Some(ci) {
                    CONNECTED
                } else {
                    DISCONNECTED
                };
                // At most SLOT_BUDGET changes per tick (opening a big composition
                // changes thousands; a burst overflows the receiver): the rest
                // stay unsent and go out on the next ticks.
                if slot_vals.len() >= SLOT_BUDGET {
                    break;
                }
                if seen.0 != state {
                    seen.0 = state;
                    slot_vals.push((format!("{a}/clips/{}/connected", ci + 1), Value::Int(state)));
                }
                if seen.1 != c.name.value {
                    seen.1.clone_from(&c.name.value);
                    slot_vals.push((format!("{a}/clips/{}/name", ci + 1), Value::Str(c.name.value.clone())));
                }
            }
        }
        super::prof::mark("osc: clip slots");
        params.extend(self.remote.watched.iter().cloned());
        // (sent as, read from): the tablet's relative addresses read absolute ones.
        let mut pairs: Vec<(String, String)> = params.into_iter().map(|p| (p.clone(), p)).collect();
        self.tablet_feedback(&mut vals, &mut pairs);
        super::prof::mark(if full { "osc: tablet full" } else { "osc: tablet" });
        let sel = self.control_selection();
        let reads: Vec<String> = pairs.iter().map(|(_, r)| r.clone()).collect();
        for ((send, _), v) in pairs.into_iter().zip(control::read_many(&mut self.comp, &sel, &reads)) {
            if let Some(v) = v {
                vals.push((send, v));
            }
        }
        super::prof::mark("osc: read params");
        let r = &mut self.remote;
        let Some(out) = r.osc_out.as_mut() else { return };
        let slice = (r.tick % REFRESH_TICKS) as usize;
        for (i, (a, v)) in vals.into_iter().enumerate() {
            let changed = r.sent.get(&a) != Some(&v);
            if changed || i % REFRESH_TICKS as usize == slice {
                out.send(&a, &v);
                // The Control Monitor shows changes, not the slow resend of every value.
                if changed {
                    self.ctl_mon
                        .note_out("OSC", format!("{a} {}", super::control_monitor::value_text(&v)));
                }
                r.sent.insert(a, v);
            }
        }
        for (a, v) in slot_vals {
            out.send(&a, &v);
            self.ctl_mon
                .note_out("OSC", format!("{a} {}", super::control_monitor::value_text(&v)));
        }
        out.flush();
        super::prof::mark("osc: send");
    }

    // ------------------------------------------------------------------ REST

    fn rest(&mut self, r: HttpRequest) {
        if r.method == "GET" && (r.path == "/" || r.path.starts_with("/composition")) {
            self.osc_query(r);
            return;
        }
        if r.path == "/panels" || r.path.starts_with("/panels/") {
            self.web_panels(r);
            return;
        }
        let Some(path) = r.path.strip_prefix("/api/v1").map(str::to_owned) else {
            r.respond(404, "text/plain", b"not found".to_vec());
            return;
        };
        log::debug!("REST {} {path}", r.method);
        if let Some(rest) = path.strip_prefix("/lavmfx/") {
            // These can load any file by path: this computer only, even when
            // the webserver listens on the network.
            if !r.local {
                r.respond(
                    403,
                    "text/plain",
                    b"/api/v1/lavmfx/ answers only on this computer".to_vec(),
                );
                return;
            }
            let rest = rest.to_owned();
            self.agent_api(r, &rest);
            return;
        }
        if path == "/product" {
            r.json(&serde_json::json!({
                "name": "LAVMFX",
                "major": 7, "minor": 19, "micro": 0, "revision": 0
            }));
            return;
        }
        let Some(addr) = control::rest_path(&self.comp, &path) else {
            r.respond(404, "text/plain", b"unknown path".to_vec());
            return;
        };
        let sel = self.control_selection();
        match r.method.as_str() {
            "GET" => match control::owner_json(&self.comp, &sel, &addr) {
                Some(v) => r.json(&v),
                None => r.respond(404, "text/plain", b"not found".to_vec()),
            },
            "PUT" => {
                let Ok(patch) = serde_json::from_str::<serde_json::Value>(&r.body) else {
                    r.respond(400, "text/plain", b"body is not JSON".to_vec());
                    return;
                };
                match control::patch(&mut self.comp, &sel, &addr, &patch) {
                    Some(_) => {
                        self.after_external_change();
                        r.respond(204, "text/plain", Vec::new());
                    }
                    None => r.respond(404, "text/plain", b"not found".to_vec()),
                }
            }
            "POST" => {
                // Body `false` = release of a press (connect); default = press.
                let v = match r.body.trim() {
                    "false" => Value::Bool(false),
                    _ => Value::Trigger,
                };
                match self.control(&addr, v) {
                    Outcome::Unknown => r.respond(404, "text/plain", b"unknown action".to_vec()),
                    _ => r.respond(204, "text/plain", Vec::new()),
                }
            }
            _ => r.respond(405, "text/plain", b"method not allowed".to_vec()),
        }
    }

    /// The control panels as a web page (`/panels`): the page, the panels'
    /// state it polls, and what fingers on it did.
    fn web_panels(&mut self, r: HttpRequest) {
        use lavmfx_core::signal::web;
        match (r.method.as_str(), r.path.trim_end_matches('/')) {
            ("GET", "/panels") => r.respond(200, "text/html; charset=utf-8", include_bytes!("panels.html").to_vec()),
            ("GET", "/panels/state") => {
                let hex = |c: eframe::egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
                let t = super::theme::cur();
                r.json(&serde_json::json!({
                    "panels": web::state(&self.comp.signals, &lavmfx_core::trigger::held()),
                    "theme": {
                        "ground": hex(t.ground), "field": hex(t.field), "button": hex(t.button),
                        "text": hex(t.text), "weak": hex(t.text_weak), "accent": hex(t.accent),
                        "dim": hex(t.accent_dim), "on": hex(t.on_accent), "bad": hex(t.danger),
                    },
                }));
            }
            // `[[value id, value], …]`, in the order they happened.
            ("POST", "/panels/set") => {
                let Ok(list) = serde_json::from_str::<Vec<(lavmfx_core::Id, serde_json::Value)>>(&r.body) else {
                    r.respond(400, "text/plain", b"body must be [[id, value], ...]".to_vec());
                    return;
                };
                for (id, v) in &list {
                    match web::touch(&mut self.comp.signals, *id, v) {
                        Some(web::Touch::Hold(id, on)) => self.web_hold(id, on),
                        Some(web::Touch::Set) => self.history_poke = Some(Instant::now()),
                        // A control that's gone: the page redraws with its next poll.
                        None => {}
                    }
                }
                r.respond(204, "text/plain", Vec::new());
            }
            ("GET" | "POST", _) => r.respond(404, "text/plain", b"not found".to_vec()),
            _ => r.respond(405, "text/plain", b"method not allowed".to_vec()),
        }
    }

    /// A button on the web page went down (or is still held) or up.
    fn web_hold(&mut self, id: lavmfx_core::Id, on: bool) {
        lavmfx_core::trigger::hold(id, on);
        if on {
            self.remote.web_held.insert(id, Instant::now());
        } else {
            self.remote.web_held.remove(&id);
        }
    }

    /// Let go of web page buttons whose page went away (closed, asleep, out
    /// of reach) without a release.
    fn drop_web_holds(&mut self) {
        self.remote.web_held.retain(|id, at| {
            let there = at.elapsed().as_secs_f32() < WEB_HOLD_S;
            if !there {
                lavmfx_core::trigger::hold(*id, false);
            }
            there
        });
    }

    /// Port of the running webserver.
    pub(super) fn web_port(&self) -> Option<u16> {
        self.remote.web.as_ref().map(|w| w.port)
    }

    /// After a REST PUT: tempo follows, an undo step can be recorded.
    fn after_external_change(&mut self) {
        let bpm = self.comp.tempo_controller.tempo.value;
        if (bpm - self.clock.bpm).abs() > 1e-9 {
            self.clock.set_bpm(bpm);
        }
        self.history_poke = Some(Instant::now());
    }
}
