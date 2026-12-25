//! The phone's door: serves the phone page (built from the `phone/` folder) and
//! runs what it asks for on the running Elise, so there is only one Elise.
//!
//! - Listens on 127.0.0.1 only, never on the network. The phone reaches it
//!   through a USB cable (`adb reverse`) or a private link on this PC.
//! - Off until the owner turns it on in Settings. One phone at a time, paired
//!   with a six-digit code shown on the laptop; "Disconnect" forgets it.
//! - Only the commands in `call()` exist here: no files, no settings, no API key.
//! - Separate from the connector (Claude), whose rules are stricter: here it is
//!   the owner tapping, so task lists and products can be changed.
//!
//! Release builds abort on panic, so everything that feeds date maths is checked
//! first (`sane_event`, `sane_range`).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::connector::{new_token, read_head, same, Head, IO_TIMEOUT};
use crate::db::Db;
use crate::events::{self, Scope};
use crate::model::Event;
use crate::{checklist, projects, recur};

/// Fixed, so the phone's home-screen icon keeps working.
pub const PORT: u16 = 14780;
const MAX_BODY: usize = 256 * 1024;
/// Before pairing nobody gets to send more than a code.
const MAX_PAIR_BODY: usize = 1024;
/// A phone browser opens several connections at once.
const MAX_CONNS: usize = 32;
const CODE_LIFE: Duration = Duration::from_secs(5 * 60);
const CODE_TRIES: u8 = 5;

// ---------- pairing ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    enabled: bool,
    /// The paired phone's key. Lives beside the calendar it opens.
    token: Option<String>,
}

struct Code {
    code: String,
    until: Instant,
    tries: u8,
}

/// Who may come in. Kept in `phone.json` next to the calendar.
pub struct Pairing {
    file: Option<PathBuf>,
    saved: Saved,
    code: Option<Code>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub paired: bool,
    /// The code to type on the phone, while one is waiting.
    pub code: Option<String>,
    pub port: u16,
}

impl Pairing {
    pub fn load(file: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Pairing { file: Some(file), saved, code: None }
    }

    #[cfg(test)]
    fn in_memory() -> Self {
        Pairing { file: None, saved: Saved { enabled: true, token: None }, code: None }
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let text = serde_json::to_string(&self.saved).map_err(|e| e.to_string())?;
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())
    }

    fn waiting(&self) -> Option<&Code> {
        self.code.as_ref().filter(|c| c.until > Instant::now())
    }

    pub fn status(&self) -> Status {
        Status {
            enabled: self.saved.enabled,
            paired: self.saved.token.is_some(),
            code: self.waiting().map(|c| c.code.clone()),
            port: PORT,
        }
    }

    pub fn enabled(&self) -> bool {
        self.saved.enabled
    }

    pub fn set_enabled(&mut self, on: bool) -> Result<(), String> {
        self.saved.enabled = on;
        self.code = None;
        self.save()
    }

    pub fn new_code(&mut self) -> String {
        // Six digits from a random 128-bit id.
        let code = format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000);
        self.code = Some(Code { code: code.clone(), until: Instant::now() + CODE_LIFE, tries: 0 });
        code
    }

    /// The right code, once, gives the phone its key; a phone paired before is out.
    fn pair(&mut self, given: &str) -> Result<String, String> {
        const NO: &str = "That code isn't right, or it has run out. Get a new one in Elise's Settings on the laptop.";
        if self.waiting().is_none() {
            self.code = None;
            return Err(NO.into());
        }
        let c = self.code.as_mut().unwrap();
        if !same(given.trim().as_bytes(), c.code.as_bytes()) {
            c.tries += 1;
            if c.tries >= CODE_TRIES {
                self.code = None;
            }
            return Err(NO.into());
        }
        self.code = None;
        let token = new_token();
        self.saved.token = Some(token.clone());
        self.save()?;
        Ok(token)
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        self.saved.token = None;
        self.code = None;
        self.save()
    }

    fn lets_in(&self, given: &str) -> bool {
        self.saved.enabled && self.saved.token.as_ref().is_some_and(|t| same(given.as_bytes(), t.as_bytes()))
    }
}

// ---------- commands ----------

/// What a command changed, so the laptop's windows can refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touched {
    Nothing,
    Calendar,
    Board,
    Checklist,
}

pub struct Cfg {
    pub nihil: bool,
    pub default_reminder_time: String,
    pub default_event_minutes: i64,
    pub week_starts_monday: bool,
    pub time_24h: bool,
}

impl From<&crate::settings::Settings> for Cfg {
    fn from(s: &crate::settings::Settings) -> Self {
        Cfg {
            nihil: s.nihil,
            default_reminder_time: s.default_reminder_time.clone(),
            default_event_minutes: s.default_event_minutes,
            week_starts_monday: s.week_starts_monday,
            time_24h: s.time_24h,
        }
    }
}

fn good_year(d: impl Datelike) -> bool {
    (1970..=2200).contains(&d.year())
}

fn sane_range(from: NaiveDateTime, to: NaiveDateTime) -> Result<(), String> {
    if !good_year(from) || !good_year(to) {
        return Err("That date is outside the years 1970 to 2200.".into());
    }
    if to < from || to - from > chrono::Duration::days(400) {
        return Err("That is too long a stretch to show.".into());
    }
    Ok(())
}

/// Refuses an event that the date maths, the scheduler or the screens can't handle.
fn sane_event(ev: &Event) -> Result<(), String> {
    const FAR: &str = "Dates must be between the years 1970 and 2200.";
    if ev.title.trim().is_empty() {
        return Err("Give the event a title.".into());
    }
    let long = |s: &Option<String>, max: usize| s.as_ref().is_some_and(|s| s.chars().count() > max);
    if ev.title.chars().count() > 300 || long(&ev.location, 300) || long(&ev.notes, 10_000) {
        return Err("That text is too long.".into());
    }
    if let Some(c) = &ev.color {
        if c.len() != 7 || !c.starts_with('#') || !c[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("That isn't a colour.".into());
        }
    }
    if !good_year(ev.start) || ev.end.is_some_and(|e| !good_year(e)) || ev.exdates.len() > 5000 || ev.exdates.iter().any(|d| !good_year(*d)) {
        return Err(FAR.into());
    }
    if let Some(r) = &ev.recurrence {
        if r.until.is_some_and(|d| !good_year(d)) {
            return Err(FAR.into());
        }
        let days_ok = r.by_weekday.as_ref().is_none_or(|v| v.len() <= 7 && v.iter().all(|d| *d <= 6));
        if !(1..=1000).contains(&r.interval) || r.count.is_some_and(|c| !(1..=10_000).contains(&c)) || !days_ok {
            return Err("That repeat rule doesn't work.".into());
        }
    }
    if ev.reminders.len() > 20 {
        return Err("At most 20 reminders per event.".into());
    }
    for r in &ev.reminders {
        // Up to two years before.
        let offset_ok = r.offset_min.is_none_or(|m| (0..=1_051_200).contains(&m));
        let time_ok = r.at_time.as_ref().is_none_or(|t| recur::parse_hhmm(t).is_some());
        if !offset_ok || !time_ok || r.at.is_some_and(|d| !good_year(d)) || r.created_at.is_some_and(|d| !good_year(d)) {
            return Err("That reminder doesn't work.".into());
        }
    }
    Ok(())
}

/// One typed field of the request.
fn arg<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
    serde_json::from_value(a.get(k).cloned().unwrap_or(Value::Null)).map_err(|_| format!("The phone sent a bad \"{k}\"."))
}

fn out<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Everything the phone can do: the calendar, the checklists, projects and
/// products. Not talking to Elise (owner's choice). The names are the app's own
/// command names; anything not listed doesn't exist for the phone.
pub fn call(db: &mut Db, cfg: &Cfg, name: &str, a: &Value) -> Result<(Value, Touched), String> {
    use Touched::*;
    let year = checklist::current_year();
    let id = || arg::<String>(a, "id");
    let text = |k: &str| arg::<String>(a, k);
    Ok(match name {
        "state" => (
            json!({
                "now": crate::db::now(),
                "rev": db.revision()?,
                "nihil": cfg.nihil,
                "defaultReminderTime": cfg.default_reminder_time,
                "defaultEventMinutes": cfg.default_event_minutes,
                "weekStartsMonday": cfg.week_starts_monday,
                "time24h": cfg.time_24h,
            }),
            Nothing,
        ),

        // calendar
        "list_occurrences" => {
            let (from, to) = (arg(a, "from")?, arg(a, "to")?);
            sane_range(from, to)?;
            (out(events::list_occurrences(db, from, to)?)?, Nothing)
        }
        "search_events" => {
            let q = text("query")?;
            let found = if q.trim().is_empty() || q.len() > 300 { vec![] } else { db.search(&q, 50)? };
            (out(found)?, Nothing)
        }
        "create_event" => {
            let ev: Event = arg(a, "event")?;
            sane_event(&ev)?;
            (out(events::create(db, Event { parent_id: None, created_at: None, ..ev })?.0)?, Calendar)
        }
        "update_event" => {
            let ev: Event = arg(a, "event")?;
            sane_event(&ev)?;
            let (occ, scope) = occurrence(a)?;
            (out(events::edit(db, &id()?, occ, scope, ev)?.0)?, Calendar)
        }
        "delete_event" => {
            let (occ, scope) = occurrence(a)?;
            events::remove(db, &id()?, occ, scope)?;
            (Value::Null, Calendar)
        }

        // projects, checklists, products
        "projects_get" => (out(projects::board(db)?)?, Nothing),
        "project_add" => (out(projects::add_project(db, &text("name")?)?)?, Board),
        "project_update" => {
            projects::update_project(db, &id()?, &text("name")?, &text("color")?)?;
            (Value::Null, Board)
        }
        "project_set_status" => {
            projects::set_status(db, &id()?, arg::<Option<String>>(a, "status")?.as_deref())?;
            (Value::Null, Board)
        }
        "task_add" => (out(projects::add_task(db, &text("projectId")?, &text("text")?)?)?, Board),
        "task_set_done" => {
            db.task_set_done(&id()?, arg(a, "done")?)?;
            (Value::Null, Board)
        }
        "task_set_text" => {
            projects::set_text(db, &id()?, &text("text")?)?;
            (Value::Null, Board)
        }
        "task_remove" => {
            db.task_remove(&id()?)?;
            (Value::Null, Board)
        }
        "product_add" => (out(projects::add_product(db, &text("name")?)?)?, Board),
        "product_update" => {
            projects::update_product(db, &id()?, &text("name")?, &text("status")?)?;
            (Value::Null, Board)
        }
        "product_set_note" => {
            projects::set_product_note(db, &id()?, &text("note")?)?;
            (Value::Null, Board)
        }

        // yearly checklist
        "checklist_get" => (out(checklist::view(db, arg(a, "year")?, year)?)?, Nothing),
        "checklist_years" => {
            let mut years = db.checklist_years()?;
            years.retain(|y| *y < year);
            years.insert(0, year);
            (out(years)?, Nothing)
        }
        "checklist_add" => (out(checklist::add(db, arg(a, "year")?, &text("text")?, year)?)?, Checklist),
        "checklist_set_done" => {
            checklist::set_done(db, &id()?, arg(a, "done")?, year)?;
            (Value::Null, Checklist)
        }
        "checklist_remove" => {
            checklist::remove(db, &id()?, year)?;
            (Value::Null, Checklist)
        }
        _ => return Err("The phone can't do that.".into()),
    })
}

/// Which occurrences a change is for. A repeating event's occurrence always
/// comes with a scope; it is never guessed.
fn occurrence(a: &Value) -> Result<(Option<NaiveDateTime>, Scope), String> {
    let occ: Option<NaiveDateTime> = arg(a, "occStart")?;
    if occ.is_some_and(|d| !good_year(d)) {
        return Err("Dates must be between the years 1970 and 2200.".into());
    }
    let scope: Option<Scope> = arg(a, "scope")?;
    match (occ, scope) {
        (Some(_), None) => Err("Which occurrences? The phone didn't say.".into()),
        (occ, scope) => Ok((occ, scope.unwrap_or_default())),
    }
}

// ---------- HTTP ----------

/// What the door needs from the app.
pub trait Host: Send + Sync + 'static {
    /// Run a command: Ok(result) or a sentence to show.
    fn call(&self, name: &str, args: &Value) -> Result<Value, String>;
    /// A file of the phone page.
    fn asset(&self, path: &str) -> Option<Vec<u8>>;
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn respond(s: &mut TcpStream, status: u16, kind: &str, cache: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\n\
Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
    let _ = s.flush();
}

fn answer(s: &mut TcpStream, status: u16, v: &Value) {
    respond(s, status, "application/json", "no-store", v.to_string().as_bytes());
}

fn refuse(s: &mut TcpStream, status: u16, why: &str) {
    answer(s, status, &json!({"ok": false, "error": why}));
    // Read what is still coming (a little) so the client sees the answer, not a reset.
    let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
    let mut chunk = [0u8; 4096];
    for _ in 0..(MAX_BODY / 4096 + 1) {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

/// The body, after its declared length passed the limit. Err: the status to refuse with.
fn read_body(s: &mut TcpStream, head: &Head, max: usize) -> Result<Value, u16> {
    if head.count("content-length") != 1 || head.get("transfer-encoding").is_some() {
        return Err(400);
    }
    let len = head.get("content-length").and_then(|v| v.parse::<u64>().ok()).ok_or(400u16)?;
    if len > max as u64 {
        return Err(413);
    }
    let len = len as usize;
    let mut body = head.rest.clone();
    body.truncate(len);
    let have = body.len();
    body.resize(len, 0);
    s.read_exact(&mut body[have..]).map_err(|_| 400u16)?;
    serde_json::from_slice(&body).map_err(|_| 400)
}

fn handle<H: Host>(mut s: TcpStream, port: u16, pairing: &Mutex<Pairing>, host: &H) {
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    let Some(head) = read_head(&mut s) else {
        return refuse(&mut s, 400, "bad request");
    };
    // Another website open on the phone or the laptop must not get in: its name
    // shows up in Host (rebound DNS) or in Origin (a cross-site request).
    let names = [format!("localhost:{port}"), format!("127.0.0.1:{port}")];
    let h = head.get("host").unwrap_or("").to_ascii_lowercase();
    let origin_ok = head.get("origin").is_none_or(|o| names.iter().any(|n| o.eq_ignore_ascii_case(&format!("http://{n}"))));
    if !names.contains(&h) || !origin_ok {
        return refuse(&mut s, 403, "forbidden");
    }

    let Some(name) = head.path.strip_prefix("/api/") else {
        if head.method != "GET" {
            return refuse(&mut s, 405, "method not allowed");
        }
        // The page itself holds nothing private.
        let path = match head.path.trim_start_matches('/') {
            "" => "index.html",
            p => p,
        };
        let plain = !path.contains("..") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b));
        return match plain.then(|| host.asset(path)).flatten() {
            Some(bytes) => {
                // Built files carry a hash in their name; the rest must be fresh after an update.
                let cache = if path.starts_with("assets/") { "max-age=31536000, immutable" } else { "no-cache" };
                respond(&mut s, 200, mime(path), cache, &bytes)
            }
            None => refuse(&mut s, 404, "not found"),
        };
    };
    if head.method != "POST" {
        return refuse(&mut s, 405, "method not allowed");
    }

    if name == "pair" {
        let code = match read_body(&mut s, &head, MAX_PAIR_BODY) {
            Ok(v) => v.get("code").and_then(Value::as_str).unwrap_or("").to_string(),
            Err(status) => return refuse(&mut s, status, "bad request"),
        };
        let r = pairing.lock().unwrap().pair(&code);
        return match r {
            Ok(token) => answer(&mut s, 200, &json!({"ok": true, "result": token})),
            Err(e) => answer(&mut s, 200, &json!({"ok": false, "error": e})),
        };
    }

    let given = head.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").trim();
    if !pairing.lock().unwrap().lets_in(given) {
        return refuse(&mut s, 401, "not paired");
    }
    let args = match read_body(&mut s, &head, MAX_BODY) {
        Ok(v) => v,
        Err(status) => return refuse(&mut s, status, "bad request"),
    };
    match host.call(name, &args) {
        Ok(v) => answer(&mut s, 200, &json!({"ok": true, "result": v})),
        Err(e) => answer(&mut s, 200, &json!({"ok": false, "error": e})),
    }
}

/// An open door; closes when dropped.
pub struct Door {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the listener so it notices.
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(500));
    }
}

/// Opens the door on `port` (0 = any free one, for tests).
pub fn open<H: Host>(port: u16, pairing: Arc<Mutex<Pairing>>, host: H) -> Result<Door, String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|_| format!("Something else on this PC is using port {port}, so the phone can't connect."))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let host = Arc::new(host);
    let conns = Arc::new(AtomicUsize::new(0));
    let stop2 = stop.clone();
    std::thread::Builder::new()
        .name("elise-phone".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                    conns.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (host, pairing, open) = (host.clone(), pairing.clone(), conns.clone());
                let started = std::thread::Builder::new().name("elise-phone-conn".into()).spawn(move || {
                    handle(stream, port, &pairing, &*host);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
                if started.is_err() {
                    conns.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Door { port, stop })
}

#[cfg(test)]
#[path = "phone_tests.rs"]
mod tests;
