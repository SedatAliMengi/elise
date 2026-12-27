//! The phone's door over the cable, and who is allowed in at all.
//!
//! - Listens on 127.0.0.1 only; the phone reaches it through a USB cable
//!   (`adb reverse`). Pairing happens here and nowhere else. The home Wi-Fi has a
//!   door of its own that knows only the paired phone: phone_lan.rs.
//! - Off until the owner turns it on in Settings. One phone at a time, paired
//!   with a six-digit code shown on the laptop; "Disconnect" forgets it.
//! - After pairing there is one thing to ask for, `sync`: phone_sync.rs has
//!   everything the phone can do.
//! - Separate from the connector (Claude), whose rules are stricter: here it is
//!   the owner tapping, so task lists and products can be changed.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::connector::{new_token, read_head, same, Head, IO_TIMEOUT};

/// Fixed, so the phone's home-screen icon keeps working.
pub const PORT: u16 = 14780;
/// The phone sends its changes in parts well below this.
pub(crate) const MAX_BODY: usize = 1024 * 1024;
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
    /// When the phone was last here, and how it came. Since Elise started.
    last: Option<(NaiveDateTime, Way)>,
    /// Why the Wi-Fi way isn't open, if it should be.
    pub trouble: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Cable,
    Wifi,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub paired: bool,
    /// The code to type on the phone, while one is waiting.
    pub code: Option<String>,
    pub last: Option<NaiveDateTime>,
    pub way: Option<Way>,
    pub trouble: Option<String>,
}

impl Pairing {
    pub fn load(file: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Pairing { file: Some(file), saved, code: None, last: None, trouble: None }
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Pairing { file: None, saved: Saved { enabled: true, token: None }, code: None, last: None, trouble: None }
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
            last: self.last.map(|l| l.0),
            way: self.last.map(|l| l.1),
            trouble: self.trouble.clone(),
        }
    }

    pub fn seen(&mut self, way: Way) {
        self.last = Some((crate::db::now(), way));
    }

    /// What the paired phone knows and nobody else; none while the switch is off.
    pub fn key(&self) -> Option<String> {
        self.saved.token.clone().filter(|_| self.saved.enabled)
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
    pub(crate) fn pair(&mut self, given: &str) -> Result<String, String> {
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
        self.last = None;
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
    let r = host.call(name, &args);
    pairing.lock().unwrap().seen(Way::Cable);
    match r {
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
