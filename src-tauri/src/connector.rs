//! The connector's door: lets Claude (through the MCP program in `connector/`)
//! read and change the running Elise on this PC.
//!
//! Two layers: [`call`] is the pure core (one tool call against the database,
//! testable without the app), [`serve`] is a tiny HTTP server on 127.0.0.1 that
//! hands authenticated requests to a handler.
//!
//! What the door can do is deliberately small: read the calendar, the briefing,
//! free time and the task lists; create, change and delete events; undo. It
//! never writes to the task lists, never touches files, settings or the API key.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use crate::db::Db;
use crate::llm::{self, ToolOutcome};

/// Requests with a larger body are refused (413).
const MAX_BODY: usize = 256 * 1024;
/// Marks commands made through the connector in the command history.
const HISTORY_PREFIX: &str = "<Claude> ";

/// What a tool call needs besides the database.
pub struct Cfg {
    pub default_reminder_time: String,
    pub default_event_minutes: i64,
    pub now: NaiveDateTime,
}

/// The answer to one tool call.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub ok: bool,
    /// Plain text for the model.
    pub text: String,
    /// One line per calendar change ("Added: ...", "Removed: ..."); empty for reads.
    pub changes: Vec<String>,
    /// The calendar changed: the caller must run `notify_changed`.
    pub changed: bool,
    pub error: Option<String>,
}

impl Reply {
    fn read(text: String) -> Self {
        Reply { ok: true, text, changes: vec![], changed: false, error: None }
    }

    fn fail(msg: impl Into<String>) -> Self {
        Reply { ok: false, text: String::new(), changes: vec![], changed: false, error: Some(msg.into()) }
    }

    fn from_read(r: Result<String, String>) -> Self {
        match r {
            Ok(text) => Reply::read(text),
            Err(e) => Reply::fail(e),
        }
    }

    /// The body of the HTTP answer.
    fn to_json(&self) -> Value {
        if self.ok {
            json!({"ok": true, "text": self.text, "changes": self.changes})
        } else {
            json!({"ok": false, "error": self.error.as_deref().unwrap_or("Something went wrong.")})
        }
    }
}

// ---------- core ----------

/// Fields that, when given, must be readable: the tools behind this would
/// otherwise quietly fall back to a default (today, 08:00) and answer about
/// something else than what was asked.
fn check_input(input: &Value, date_times: &[&str], dates: &[&str], times: &[&str]) -> Result<(), String> {
    let given = |k: &&str| input.get(*k).filter(|v| !v.is_null());
    for k in date_times {
        if let Some(v) = given(k) {
            llm::parse_dt(v).ok_or(format!("{k} is not a valid date-time (YYYY-MM-DDTHH:MM:SS)."))?;
        }
    }
    for k in dates {
        if let Some(v) = given(k) {
            llm::parse_date(v).ok_or(format!("{k} is not a valid date (YYYY-MM-DD)."))?;
        }
    }
    for k in times {
        if let Some(v) = given(k) {
            v.as_str().and_then(crate::recur::parse_hhmm).ok_or(format!("{k} is not a valid time (HH:MM)."))?;
        }
    }
    Ok(())
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// Stricter than Elise's own command engine, which forgives a sloppy model by
/// falling back to defaults. Through the door a fallback would do something
/// else than what was asked and still answer "ok": a missing scope would delete
/// a whole series, a misspelt repeat rule would quietly not repeat.
fn check_event_input(tool: &str, input: &Value) -> Result<(), String> {
    let scope = input.get("scope").filter(|v| !v.is_null());
    if let Some(sc) = scope {
        if !matches!(sc.as_str(), Some("this") | Some("following") | Some("all")) {
            return Err("scope must be \"this\", \"following\" or \"all\".".into());
        }
    }
    if tool != "create_event" && input.get("occurrence_start").is_some_and(|v| !v.is_null()) && scope.is_none() {
        return Err("With occurrence_start, say which scope you mean: \"this\" (only that occurrence), \"following\" (that one and later) or \"all\" (the whole series).".into());
    }
    if let Some(r) = input.get("recurrence").filter(|v| !v.is_null()) {
        let Some(o) = r.as_object() else { return Err("recurrence must be an object, or null to stop repeating.".into()) };
        if !matches!(o.get("freq").and_then(Value::as_str), Some("daily") | Some("weekly") | Some("monthly") | Some("yearly")) {
            return Err("recurrence.freq must be daily, weekly, monthly or yearly.".into());
        }
        if let Some(u) = o.get("until").filter(|v| !v.is_null()) {
            llm::parse_date(u).ok_or("recurrence.until is not a valid date (YYYY-MM-DD).")?;
        }
        if let Some(days) = o.get("by_weekday").filter(|v| !v.is_null()) {
            let ok = days.as_array().is_some_and(|a| a.iter().all(|d| d.as_str().is_some_and(|d| WEEKDAYS.contains(&d))));
            if !ok {
                return Err("recurrence.by_weekday must be a list of mon, tue, wed, thu, fri, sat, sun.".into());
            }
        }
        for k in ["interval", "count"] {
            if o.get(k).is_some_and(|v| !v.is_null() && v.as_i64().is_none()) {
                return Err(format!("recurrence.{k} must be a whole number."));
            }
        }
    }
    if let Some(rs) = input.get("reminders").filter(|v| !v.is_null()) {
        let Some(list) = rs.as_array() else { return Err("reminders must be a list.".into()) };
        for r in list {
            let Some(o) = r.as_object() else { return Err("each reminder must be an object.".into()) };
            for k in ["days_before", "hours_before", "minutes_before"] {
                if o.get(k).is_some_and(|v| !v.is_null() && v.as_i64().is_none()) {
                    return Err(format!("reminders: {k} must be a whole number."));
                }
            }
            if let Some(t) = o.get("at_time").filter(|v| !v.is_null()) {
                t.as_str().and_then(crate::recur::parse_hhmm).ok_or("reminders: at_time is not a valid time (HH:MM).")?;
            }
            if let Some(at) = o.get("at").filter(|v| !v.is_null()) {
                llm::parse_dt(at).ok_or("reminders: at is not a valid date-time (YYYY-MM-DDTHH:MM:SS).")?;
            }
        }
    }
    Ok(())
}

/// One tool call. Every tool of the contract; anything else is an error.
pub fn call(db: &mut Db, cfg: &Cfg, tool: &str, input: &Value) -> Reply {
    let empty = json!({});
    let input = if input.is_null() { &empty } else { input };
    if !input.is_object() {
        return Reply::fail("input must be a JSON object.");
    }
    // Years far out of range overflow the date maths further in.
    if let Err(e) = llm::sane_input(input) {
        return Reply::fail(e);
    }
    match tool {
        "context" => Reply::from_read(llm::context_text(db, &cfg.default_reminder_time, cfg.default_event_minutes, cfg.now)),
        "briefing" => {
            let period = input.get("period").filter(|v| !v.is_null());
            if !matches!(period.and_then(Value::as_str), Some("day") | Some("week")) {
                return Reply::fail("period must be \"day\" or \"week\".");
            }
            if let Err(e) = check_input(input, &[], &["date"], &[]) {
                return Reply::fail(e);
            }
            Reply::from_read(llm::briefing_for(db, cfg.now, input).map(|b| b.facts))
        }
        "free_time" => {
            if !input.get("minutes").and_then(Value::as_i64).is_some_and(|m| (1..=1440).contains(&m)) {
                return Reply::fail("minutes must be a whole number from 1 to 1440.");
            }
            if let Err(e) = check_input(input, &[], &["from", "to"], &["earliest", "latest"]) {
                return Reply::fail(e);
            }
            Reply::from_read(llm::free_time_text(db, cfg.default_event_minutes, cfg.now, input))
        }
        "projects" | "products" => {
            let name = match input.get("name") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.as_str()),
                Some(_) => return Reply::fail("name must be text."),
            };
            Reply::from_read(if tool == "products" {
                crate::projects::products_text(db, name)
            } else {
                crate::projects::checklist_text(db, name)
            })
        }
        "find_events" => match check_input(input, &[], &["from", "to"], &[]) {
            Ok(()) => event_tool(db, cfg, tool, input),
            Err(e) => Reply::fail(e),
        },
        "create_event" | "update_event" | "delete_event" => {
            match check_input(input, &["start", "end", "occurrence_start"], &[], &[]).and_then(|()| check_event_input(tool, input)) {
                Ok(()) => event_tool(db, cfg, tool, input),
                Err(e) => Reply::fail(e),
            }
        }
        "undo" => undo(db),
        other => Reply::fail(format!("Unknown tool \"{other}\".")),
    }
}

/// The calendar tools, run by the command engine's own `exec_tool`. Changes go
/// into the command history so Elise's Undo and the `undo` tool can revert them.
fn event_tool(db: &mut Db, cfg: &Cfg, tool: &str, input: &Value) -> Reply {
    let mut changes = Vec::new();
    let outcome = llm::exec_tool(db, &cfg.default_reminder_time, cfg.default_event_minutes, cfg.now.date(), tool, input, &mut changes);
    let lines: Vec<String> = changes.iter().map(llm::summarize).filter(|s| !s.is_empty()).collect();
    let changed = !changes.is_empty();
    let mut unrecorded = None;
    if changed {
        let what = if lines.is_empty() { tool.to_string() } else { lines.join("; ") };
        unrecorded = db.record_command(&format!("{HISTORY_PREFIX}{what}"), &changes).err();
    }
    match outcome {
        Ok(ToolOutcome::Result(mut text)) => {
            if let Some(e) = unrecorded {
                text.push_str(&format!(" (This change could not be added to the undo history: {e})"));
            }
            Reply { ok: true, text, changes: lines, changed, error: None }
        }
        // Can't happen for these tools; there is nobody to ask through the door.
        Ok(ToolOutcome::Clarify(_)) => Reply { changed, ..Reply::fail("That tool is not available here.") },
        Err(e) => Reply { changed, ..Reply::fail(e) },
    }
}

fn undo(db: &mut Db) -> Reply {
    let last = match db.last_undoable_command() {
        Ok(l) => l,
        Err(e) => return Reply::fail(e),
    };
    let Some((id, text)) = last else {
        return Reply::read("Nothing to undo.".into());
    };
    match db.undo_command(&id) {
        // Say whose change it was: the last command may be one the owner typed to Elise.
        Ok(()) => Reply {
            changed: true,
            ..Reply::read(match text.strip_prefix(HISTORY_PREFIX) {
                Some(t) => format!("Undone (a change made through Claude): {t}"),
                None => format!("Undone (the owner's own command in Elise): {text}"),
            })
        },
        Err(e) => Reply::fail(e),
    }
}

// ---------- HTTP ----------

/// Where both halves look for the port and token: `ELISE_CONNECTOR_FILE`, else
/// `%USERPROFILE%\.elise\connector.json` (not AppData: that is virtualised for
/// the programs Claude Desktop starts).
pub fn discovery_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ELISE_CONNECTOR_FILE").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".elise")
        .join("connector.json")
}

/// 32 random bytes as 64 lowercase hex characters. A v4 uuid has 6 fixed bits
/// (in bytes 6 and 8), so only its 14 fully random bytes are used.
pub(crate) fn new_token() -> String {
    let mut bytes = Vec::with_capacity(42);
    while bytes.len() < 32 {
        let u = uuid::Uuid::new_v4();
        bytes.extend(u.as_bytes().iter().enumerate().filter(|(i, _)| *i != 6 && *i != 8).map(|(_, b)| *b));
    }
    bytes[..32].iter().map(|b| format!("{b:02x}")).collect()
}

/// Compares without stopping at the first difference.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}

// The HTTP server is written by hand on purpose. A general-purpose library
// (tiny_http was tried) sized a buffer from the Content-Length header before
// any check, so one request without the token could take the whole app down,
// and it had no timeouts. This one reads at most MAX_HEAD + MAX_BODY bytes per
// connection, never trusts a length it hasn't checked, gives every socket a
// timeout, answers one request per connection and caps the open connections.

/// The request line and headers may not be longer than this.
const MAX_HEAD: usize = 8 * 1024;
/// A client that sends or reads nothing for this long is dropped.
pub(crate) const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// More connections than this at once are refused (the MCP program uses one).
const MAX_CONNS: usize = 16;

pub(crate) struct Head {
    pub(crate) method: String,
    pub(crate) path: String,
    headers: Vec<(String, String)>,
    /// Body bytes that arrived in the same read as the head.
    pub(crate) rest: Vec<u8>,
}

impl Head {
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub(crate) fn count(&self, name: &str) -> usize {
        self.headers.iter().filter(|(k, _)| k == name).count()
    }
}

/// Reads up to the blank line. None: too long, malformed, or the client stalled.
pub(crate) fn read_head(s: &mut TcpStream) -> Option<Head> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return None;
        }
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    if end > MAX_HEAD {
        return None;
    }
    let text = std::str::from_utf8(&buf[..end]).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !version.starts_with("HTTP/1.") {
        return None;
    }
    let mut headers = Vec::new();
    for l in lines {
        let (k, v) = l.split_once(':')?;
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    Some(Head {
        method: method.to_string(),
        path: target.split('?').next().unwrap_or("").to_string(),
        headers,
        rest: buf[end + 4..].to_vec(),
    })
}

fn write_json(s: &mut TcpStream, status: u16, body: &Value) {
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
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body.as_bytes());
    let _ = s.flush();
}

/// Refuse, then read (and throw away) what the client is still sending, within
/// the body limit and the timeout, so it gets the answer instead of a reset.
fn refuse(s: &mut TcpStream, head: &Head, status: u16, error: &str) {
    write_json(s, status, &json!({"ok": false, "error": error}));
    let declared = head.get("content-length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let mut left = (declared.min(MAX_BODY as u64) as usize).saturating_sub(head.rest.len());
    let mut chunk = [0u8; 4096];
    while left > 0 {
        match s.read(&mut chunk[..left.min(4096)]) {
            Ok(0) | Err(_) => break,
            Ok(n) => left -= n,
        }
    }
}

fn handle_conn<F: Fn(&str, &Value) -> Reply>(mut s: TcpStream, port: u16, token: &str, handler: &F) {
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    let Some(head) = read_head(&mut s) else {
        return write_json(&mut s, 400, &json!({"ok": false, "error": "bad request"}));
    };
    // A browser always sends Origin on cross-site requests, and a rebound DNS
    // name shows up in Host. The MCP program does neither.
    if head.get("origin").is_some() {
        return refuse(&mut s, &head, 403, "forbidden");
    }
    let host = head.get("host").unwrap_or("").to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return refuse(&mut s, &head, 403, "forbidden");
    }
    let given = head.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").trim();
    if !same(given.as_bytes(), token.as_bytes()) {
        return refuse(&mut s, &head, 401, "unauthorized");
    }

    match head.path.as_str() {
        "/v1/ping" => {
            if head.method != "GET" {
                return refuse(&mut s, &head, 405, "method not allowed");
            }
            write_json(&mut s, 200, &json!({"ok": true, "app": "elise", "version": env!("CARGO_PKG_VERSION")}));
        }
        "/v1/call" => {
            if head.method != "POST" {
                return refuse(&mut s, &head, 405, "method not allowed");
            }
            // Exactly one plain Content-Length; no chunked bodies.
            if head.count("content-length") != 1 || head.get("transfer-encoding").is_some() {
                return refuse(&mut s, &head, 400, "bad request");
            }
            let Some(len) = head.get("content-length").and_then(|v| v.parse::<u64>().ok()) else {
                return refuse(&mut s, &head, 400, "bad request");
            };
            if len > MAX_BODY as u64 {
                return refuse(&mut s, &head, 413, "request too large");
            }
            let len = len as usize;
            let mut body = head.rest.clone();
            body.truncate(len);
            let have = body.len();
            body.resize(len, 0);
            if s.read_exact(&mut body[have..]).is_err() {
                return write_json(&mut s, 400, &json!({"ok": false, "error": "bad request"}));
            }
            let Ok(v) = serde_json::from_slice::<Value>(&body) else {
                return write_json(&mut s, 400, &json!({"ok": false, "error": "The request is not valid JSON."}));
            };
            let Some(tool) = v.get("tool").and_then(Value::as_str) else {
                return write_json(&mut s, 400, &json!({"ok": false, "error": "The request names no tool."}));
            };
            let reply = handler(tool, v.get("input").unwrap_or(&Value::Null));
            write_json(&mut s, 200, &reply.to_json());
        }
        _ => refuse(&mut s, &head, 404, "not found"),
    }
}

/// Starts the door: binds a free port on 127.0.0.1, makes a new token, writes
/// the discovery file and serves on threads of its own for as long as the app
/// lives. Returns the port. The token is never logged.
pub fn serve<F>(handler: F, discovery_path: PathBuf) -> Result<u16, String>
where
    F: Fn(&str, &Value) -> Reply + Send + Sync + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("couldn't open the connector's port: {e}"))?;
    let port = listener.local_addr().map_err(|e| format!("the connector has no port: {e}"))?.port();
    let token = new_token();

    if let Some(dir) = discovery_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    }
    // Written beside the real file and renamed, so a reader never sees half of it.
    let file = json!({"port": port, "token": token, "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION")});
    let tmp = discovery_path.with_extension("json.tmp");
    std::fs::write(&tmp, file.to_string()).map_err(|e| format!("couldn't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &discovery_path).map_err(|e| format!("couldn't write {}: {e}", discovery_path.display()))?;

    let handler = Arc::new(handler);
    let token = Arc::new(token);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("elise-connector".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue; // dropped: too many at once
                }
                let (handler, token, open2) = (handler.clone(), token.clone(), open.clone());
                let spawned = std::thread::Builder::new().name("elise-connector-conn".into()).spawn(move || {
                    handle_conn(stream, port, &token, &*handler);
                    open2.fetch_sub(1, Ordering::SeqCst);
                });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })
        .map_err(|e| format!("couldn't start the connector thread: {e}"))?;
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects;
    use std::io::Write;
    use std::net::TcpStream;
    use std::sync::Mutex;

    fn cfg(now: &str) -> Cfg {
        Cfg {
            default_reminder_time: "09:00".into(),
            default_event_minutes: 60,
            now: NaiveDateTime::parse_from_str(now, "%Y-%m-%dT%H:%M").unwrap(),
        }
    }

    fn id_of(text: &str) -> String {
        text.split("id=").nth(1).and_then(|s| s.split(" |").next()).expect("an id in the text").to_string()
    }

    /// The command history orders by a timestamp with second precision, so two
    /// commands in the same second have no defined "last". Step past it.
    fn next_second() {
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }

    #[test]
    fn create_find_update_delete_undo() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T09:00");

        let r = call(&mut db, &c, "create_event", &json!({"title": "Dentist", "start": "2027-03-10T15:00:00"}));
        assert!(r.ok && r.changed, "{r:?}");
        assert_eq!(r.changes, ["Added: Dentist · Wed 10 Mar 2027 15:00"]);
        let id = id_of(&r.text);
        assert_eq!(db.last_undoable_command().unwrap().unwrap().1, "<Claude> Added: Dentist · Wed 10 Mar 2027 15:00");

        let found = call(&mut db, &c, "find_events", &json!({"query": "dent"}));
        assert!(found.ok && !found.changed && found.changes.is_empty(), "{found:?}");
        assert!(found.text.contains(&id) && found.text.contains("Dentist"), "{}", found.text);
        let ctx = call(&mut db, &c, "context", &json!({}));
        assert!(ctx.text.contains("Now: 2027-03-01T09:00:00 (Monday") && ctx.text.contains(&id), "{}", ctx.text);
        assert!(ctx.text.contains("Mon 2027-03-01 (today)"), "{}", ctx.text);

        next_second();
        let r = call(&mut db, &c, "update_event", &json!({"event_id": id, "start": "2027-03-10T16:00:00"}));
        assert!(r.ok && r.changed, "{r:?}");
        assert_eq!(r.changes, ["Updated: Dentist · Wed 10 Mar 2027 16:00"]);
        assert_eq!(db.get_event(&id).unwrap().unwrap().end.unwrap().format("%H:%M").to_string(), "17:00");

        next_second();
        let r = call(&mut db, &c, "delete_event", &json!({"event_id": id}));
        assert!(r.ok && r.changed, "{r:?}");
        assert_eq!(r.changes, ["Removed: Dentist · Wed 10 Mar 2027 16:00"]);
        assert!(db.get_event(&id).unwrap().is_none());
        assert_eq!(call(&mut db, &c, "find_events", &json!({"query": "dent"})).text, "No matching events.");

        // Undo brings back the deleted event, then the move, then the creation.
        let r = call(&mut db, &c, "undo", &json!({}));
        assert!(r.ok && r.changed, "{r:?}");
        assert_eq!(r.text, "Undone (a change made through Claude): Removed: Dentist · Wed 10 Mar 2027 16:00");
        assert_eq!(db.get_event(&id).unwrap().unwrap().start.format("%H:%M").to_string(), "16:00");
        call(&mut db, &c, "undo", &json!({}));
        assert_eq!(db.get_event(&id).unwrap().unwrap().start.format("%H:%M").to_string(), "15:00");
        call(&mut db, &c, "undo", &json!({}));
        assert!(db.get_event(&id).unwrap().is_none());
        let r = call(&mut db, &c, "undo", &json!({}));
        assert!(r.ok && !r.changed, "{r:?}");
        assert_eq!(r.text, "Nothing to undo.");
    }

    #[test]
    fn briefing_and_free_time() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T20:00");
        call(&mut db, &c, "create_event", &json!({"title": "Project", "start": "2027-03-02T11:00:00"}));
        call(&mut db, &c, "create_event", &json!({"title": "Dentist", "start": "2027-03-02T15:00:00"}));

        let b = call(&mut db, &c, "briefing", &json!({"period": "day", "date": "2027-03-02"}));
        assert!(b.ok && !b.changed && b.changes.is_empty(), "{b:?}");
        assert!(b.text.contains("Briefing for Tomorrow (Tue 2027-03-02).") && b.text.contains("11:00-12:00 Project"), "{}", b.text);
        let w = call(&mut db, &c, "briefing", &json!({"period": "week"}));
        assert!(w.text.contains("2 events in total."), "{}", w.text);

        let f = call(&mut db, &c, "free_time", &json!({"minutes": 120, "from": "2027-03-02"}));
        assert!(f.ok && !f.changed, "{f:?}");
        assert!(f.text.contains("Tue 2027-03-02: free 08:00-11:00, 12:00-15:00, 16:00-22:00"), "{}", f.text);
        let f = call(&mut db, &c, "free_time", &json!({"minutes": 90, "from": "2027-03-02", "earliest": "17:00"}));
        assert!(f.text.contains("free 17:00-22:00"), "{}", f.text);
    }

    #[test]
    fn projects_are_listed_open_and_done_and_never_changed() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T09:00");
        let a = projects::add_project(&db, "Barusu").unwrap();
        projects::add_project(&db, "Dietia").unwrap();
        projects::add_task(&db, &a.id, "Fix the archive filter").unwrap();
        let t = projects::add_task(&db, &a.id, "Write README").unwrap();
        db.task_set_done(&t.id, true).unwrap();
        projects::add_task(&db, projects::ELISE_LIST, "Learn to whistle").unwrap();
        projects::add_task(&db, projects::NORMAL_LIST, "Buy milk").unwrap();
        let t = projects::add_task(&db, projects::NORMAL_LIST, "Call the bank").unwrap();
        db.task_set_done(&t.id, true).unwrap();
        let before = projects::board(&db).unwrap();

        let all = call(&mut db, &c, "projects", &json!({}));
        assert!(all.ok && !all.changed && all.changes.is_empty(), "{all:?}");
        let t = &all.text;
        assert!(t.contains("Project \"Barusu\" (active): 1 open, 1 done\n  Open:\n  1. [ ] Fix the archive filter\n  Done:\n  - [x] Write README"), "{t}");
        assert!(t.contains("Project \"Dietia\" (active): 0 open, 0 done\n  (empty)"), "{t}");
        assert!(t.contains("Elise's own list: 1 open, 0 done\n  Open:\n  1. [ ] Learn to whistle"), "{t}");
        assert!(t.contains("Normal Checklist (everyday to-dos): 1 open, 1 done\n  Open:\n  1. [ ] Buy milk\n  Done:\n  - [x] Call the bank"), "{t}");

        let one = call(&mut db, &c, "projects", &json!({"name": "BARUSU"})).text;
        assert!(one.contains("Barusu") && !one.contains("Dietia") && !one.contains("Normal Checklist"), "{one}");
        let normal = call(&mut db, &c, "projects", &json!({"name": "normal"})).text;
        assert!(normal.contains("Buy milk") && !normal.contains("Barusu"), "{normal}");
        let none = call(&mut db, &c, "projects", &json!({"name": "nope"})).text;
        assert!(none.contains("No list matches. Projects: Barusu, Dietia."), "{none}");

        // Read only: the lists are as they were, and there is no tool that writes them.
        let after = projects::board(&db).unwrap();
        assert_eq!((before.elise, before.normal, before.projects), (after.elise, after.normal, after.projects));
        for tool in ["get_projects", "get_products", "add_task", "task_set_done", "ask_clarification", "set_settings"] {
            assert!(!call(&mut db, &c, tool, &json!({})).ok, "{tool}");
        }
    }

    #[test]
    fn products_are_read_and_never_changed() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T09:00");
        assert_eq!(call(&mut db, &c, "products", &json!({})).text, "There are no products yet.");
        let a = projects::add_product(&db, "Skill pack").unwrap();
        projects::add_product(&db, "Desktop app").unwrap();
        projects::update_product(&db, &a.id, "Skill pack", projects::LIVE).unwrap();
        projects::set_product_note(&db, &a.id, "Price: 5\n\nAsk for a demo").unwrap();
        let before = db.products().unwrap();

        let all = call(&mut db, &c, "products", &json!({}));
        assert!(all.ok && !all.changed && all.changes.is_empty(), "{all:?}");
        assert!(all.text.contains("Product \"Skill pack\" (live)\n  Note:\n  | Price: 5\n  | \n  | Ask for a demo"), "{}", all.text);
        assert!(all.text.contains("Product \"Desktop app\" (not ready)"), "{}", all.text);
        assert!(!call(&mut db, &c, "products", &json!({"name": 5})).ok);
        // Asking for the projects doesn't bring the products along.
        assert!(!call(&mut db, &c, "projects", &json!({})).text.contains("Skill pack"));

        for tool in ["product_add", "product_update", "product_set_note", "product_remove", "products_reorder"] {
            assert!(!call(&mut db, &c, tool, &json!({"id": a.id, "name": "X", "note": "X", "status": "live"})).ok, "{tool}");
        }
        assert_eq!(db.products().unwrap(), before);
    }

    #[test]
    fn unknown_tools_and_bad_input_are_errors() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T09:00");
        let err = |r: Reply| {
            assert!(!r.ok && !r.changed && r.changes.is_empty(), "{r:?}");
            r.error.unwrap()
        };
        assert_eq!(err(call(&mut db, &c, "launch_rocket", &json!({}))), "Unknown tool \"launch_rocket\".");
        assert_eq!(err(call(&mut db, &c, "context", &json!([1, 2]))), "input must be a JSON object.");
        assert!(err(call(&mut db, &c, "create_event", &json!({"title": "X", "start": "next friday"}))).contains("start is not a valid date-time"));
        assert!(err(call(&mut db, &c, "create_event", &json!({"title": "X"}))).contains("start"));
        assert_eq!(err(call(&mut db, &c, "update_event", &json!({"event_id": "nope", "title": "Y"}))), "No event with that id");
        assert!(err(call(&mut db, &c, "delete_event", &json!({}))).contains("event_id"));
        assert!(err(call(&mut db, &c, "find_events", &json!({"from": "soon"}))).contains("from is not a valid date"));
        assert!(err(call(&mut db, &c, "briefing", &json!({"period": "month"}))).contains("period"));
        assert!(err(call(&mut db, &c, "briefing", &json!({"period": "day", "date": "03/02"}))).contains("date"));
        assert!(err(call(&mut db, &c, "free_time", &json!({}))).contains("minutes"));
        assert!(err(call(&mut db, &c, "free_time", &json!({"minutes": 60, "earliest": "8am"}))).contains("earliest"));
        assert!(err(call(&mut db, &c, "projects", &json!({"name": 5}))).contains("name"));
        // Nothing was written, so nothing can be undone.
        assert!(db.last_undoable_command().unwrap().is_none());
        // A missing input is an empty one.
        assert!(call(&mut db, &c, "context", &Value::Null).ok);
    }

    #[test]
    fn token_and_compare() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)), "{a}");
        assert_ne!(a, b);
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd") && !same(b"abc", b"abcd") && !same(b"", b"a"));
    }

    // ---------- HTTP ----------

    struct Door {
        port: u16,
        token: String,
        file: PathBuf,
    }

    impl Drop for Door {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    fn open_door(db: Db, file: PathBuf) -> Door {
        let db = Mutex::new(db);
        let port = serve(
            move |tool, input| {
                let c = Cfg { default_reminder_time: "09:00".into(), default_event_minutes: 60, now: crate::db::now() };
                call(&mut db.lock().unwrap(), &c, tool, input)
            },
            file.clone(),
        )
        .unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["port"], port);
        assert_eq!(v["pid"], std::process::id());
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        let token = v["token"].as_str().unwrap().to_string();
        assert_eq!(token.len(), 64);
        Door { port, token, file }
    }

    fn temp_file() -> PathBuf {
        std::env::temp_dir().join(format!("elise-connector-test-{}", uuid::Uuid::new_v4().simple())).join("connector.json")
    }

    /// One raw HTTP/1.1 request; returns (status, body as JSON).
    fn http(port: u16, method: &str, path: &str, headers: &[String], body: &str) -> (u16, Value) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        for h in headers {
            req.push_str(h);
            req.push_str("\r\n");
        }
        if !body.is_empty() {
            req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).unwrap();

        // Read the head, then exactly Content-Length bytes.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            let n = s.read(&mut chunk).unwrap();
            assert!(n > 0, "connection closed before the answer: {:?}", String::from_utf8_lossy(&buf));
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let status: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        let len: usize = head
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
            .expect("a Content-Length");
        while buf.len() < head_end + len {
            let n = s.read(&mut chunk).unwrap();
            assert!(n > 0, "connection closed inside the body");
            buf.extend_from_slice(&chunk[..n]);
        }
        (status, serde_json::from_slice(&buf[head_end..head_end + len]).unwrap())
    }

    fn good(d: &Door) -> Vec<String> {
        vec![format!("Host: 127.0.0.1:{}", d.port), format!("Authorization: Bearer {}", d.token)]
    }

    #[test]
    fn http_rules() {
        let d = open_door(Db::memory().unwrap(), temp_file());
        let host = format!("Host: 127.0.0.1:{}", d.port);
        let auth = format!("Authorization: Bearer {}", d.token);
        let unauthorized = json!({"ok": false, "error": "unauthorized"});

        let (st, body) = http(d.port, "GET", "/v1/ping", &good(&d), "");
        assert_eq!(st, 200);
        assert_eq!(body, json!({"ok": true, "app": "elise", "version": env!("CARGO_PKG_VERSION")}));
        // localhost is the same door.
        assert_eq!(http(d.port, "GET", "/v1/ping", &[format!("Host: localhost:{}", d.port), auth.clone()], "").0, 200);

        // No token, a wrong token, a token that is only the beginning.
        assert_eq!(http(d.port, "GET", "/v1/ping", &[host.clone()], ""), (401, unauthorized.clone()));
        assert_eq!(http(d.port, "GET", "/v1/ping", &[host.clone(), format!("Authorization: Bearer {}", "0".repeat(64))], ""), (401, unauthorized.clone()));
        assert_eq!(http(d.port, "GET", "/v1/ping", &[host.clone(), format!("Authorization: Bearer {}", &d.token[..63])], "").0, 401);
        assert_eq!(http(d.port, "POST", "/v1/call", &[host.clone()], r#"{"tool":"context","input":{}}"#), (401, unauthorized));

        // A rebound name or the wrong port: refused even with the token.
        assert_eq!(http(d.port, "GET", "/v1/ping", &["Host: evil.example".into(), auth.clone()], "").0, 403);
        assert_eq!(http(d.port, "GET", "/v1/ping", &[format!("Host: evil.example:{}", d.port), auth.clone()], "").0, 403);
        assert_eq!(http(d.port, "GET", "/v1/ping", &["Host: 127.0.0.1:1".into(), auth.clone()], "").0, 403);
        // Browsers send Origin; the door refuses it even with the token.
        let mut with_origin = good(&d);
        with_origin.push(format!("Origin: http://127.0.0.1:{}", d.port));
        assert_eq!(http(d.port, "GET", "/v1/ping", &with_origin, "").0, 403);
        assert_eq!(http(d.port, "POST", "/v1/call", &with_origin, r#"{"tool":"context","input":{}}"#).0, 403);

        assert_eq!(http(d.port, "GET", "/v1/nope", &good(&d), "").0, 404);
        assert_eq!(http(d.port, "GET", "/", &good(&d), "").0, 404);
        assert_eq!(http(d.port, "POST", "/v1/ping", &good(&d), "{}").0, 405);
        assert_eq!(http(d.port, "GET", "/v1/call", &good(&d), "").0, 405);
        assert_eq!(http(d.port, "POST", "/v1/call", &good(&d), "not json").0, 400);
        assert_eq!(http(d.port, "POST", "/v1/call", &good(&d), r#"{"input":{}}"#).0, 400);

        // Too large: announced by the header (nothing is read)...
        let mut big = good(&d);
        big.push(format!("Content-Length: {}", MAX_BODY + 1));
        assert_eq!(http(d.port, "POST", "/v1/call", &big, "").0, 413);
        // ...while a body just under the limit is read and answered.
        let pad = "x".repeat(MAX_BODY - 100);
        let (st, body) = http(d.port, "POST", "/v1/call", &good(&d), &format!(r#"{{"tool":"context","input":{{}},"pad":"{pad}"}}"#));
        assert_eq!((st, body["ok"].as_bool()), (200, Some(true)));
    }

    #[test]
    fn http_call_round_trip() {
        let d = open_door(Db::memory().unwrap(), temp_file());
        let post = |body: Value| {
            let (st, v) = http(d.port, "POST", "/v1/call", &good(&d), &body.to_string());
            assert_eq!(st, 200, "{v}");
            v
        };
        let made = post(json!({"tool": "create_event", "input": {"title": "Café ☕", "start": "2031-05-06T10:00:00"}}));
        assert_eq!(made["ok"], true);
        assert_eq!(made["changes"], json!(["Added: Café ☕ · Tue 6 May 2031 10:00"]));
        let id = id_of(made["text"].as_str().unwrap());

        let found = post(json!({"tool": "find_events", "input": {"from": "2031-05-06"}}));
        assert_eq!(found["changes"], json!([]));
        assert!(found["text"].as_str().unwrap().contains(&id), "{found}");

        // Tool-level failures are a 200 with ok:false and a message.
        let bad = post(json!({"tool": "delete_event", "input": {"event_id": "nope"}}));
        assert_eq!(bad["ok"], false);
        assert!(bad["error"].is_string() && bad.get("text").is_none(), "{bad}");
        assert_eq!(post(json!({"tool": "nope"})), json!({"ok": false, "error": "Unknown tool \"nope\"."}));

        assert_eq!(post(json!({"tool": "undo"}))["text"], "Undone (a change made through Claude): Added: Café ☕ · Tue 6 May 2031 10:00");
        assert_eq!(post(json!({"tool": "find_events", "input": {"from": "2031-05-06"}}))["text"], "No matching events.");
        assert_eq!(post(json!({"tool": "undo", "input": {}}))["text"], "Nothing to undo.");
    }

    /// A real door for testing the MCP program against:
    /// `ELISE_CONNECTOR_FILE=<file> cargo test --lib connector_e2e_server -- --ignored --nocapture`
    /// Serves until `<file>.stop` exists (at most 120 s).
    #[test]
    #[ignore]
    fn connector_e2e_server() {
        let file = PathBuf::from(std::env::var_os("ELISE_CONNECTOR_FILE").expect("set ELISE_CONNECTOR_FILE to the discovery file to write"));
        let mut stop = file.clone().into_os_string();
        stop.push(".stop");
        let stop = PathBuf::from(stop);
        let _ = std::fs::remove_file(&stop);

        let mut db = Db::memory().unwrap();
        let now = crate::db::now();
        let c = Cfg { default_reminder_time: "09:00".into(), default_event_minutes: 60, now };
        let day = |n: i64| (now.date() + chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
        assert!(call(&mut db, &c, "create_event", &json!({"title": "Dentist", "start": format!("{}T10:00:00", day(1)), "location": "Main St"})).ok);
        assert!(call(&mut db, &c, "create_event", &json!({"title": "Gym", "start": format!("{}T18:00:00", day(2)), "end": format!("{}T19:30:00", day(2))})).ok);
        let p = projects::add_project(&db, "Barusu").unwrap();
        projects::add_task(&db, &p.id, "Fix the archive filter").unwrap();
        let t = projects::add_task(&db, &p.id, "Write README").unwrap();
        db.task_set_done(&t.id, true).unwrap();
        projects::add_task(&db, &p.id, "Test on Android").unwrap();
        projects::add_task(&db, projects::NORMAL_LIST, "Buy milk").unwrap();

        let d = open_door(db, file);
        println!("READY");
        let _ = std::io::stdout().flush();
        for _ in 0..600 {
            if stop.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let _ = std::fs::remove_file(&stop);
        drop(d);
    }

    /// What the review found: inputs that used to crash the app or quietly do
    /// something else than what was asked.
    #[test]
    fn hostile_and_sloppy_input_is_refused() {
        let mut db = Db::memory().unwrap();
        let c = cfg("2027-03-01T09:00");
        let bad = |db: &mut Db, tool: &str, input: Value| {
            let r = call(db, &c, tool, &input);
            assert!(!r.ok && !r.changed, "{tool} {input} should be refused: {r:?}");
            r.error.unwrap()
        };
        // Years that overflow the date maths.
        bad(&mut db, "create_event", json!({"title": "x", "start": "+262142-12-31T23:59:59"}));
        bad(&mut db, "find_events", json!({"from": "9999-01-01"}));
        bad(&mut db, "briefing", json!({"period": "day", "date": "0001-01-01"}));
        // Reminders that would overflow the scheduler on every start.
        bad(&mut db, "create_event", json!({"title": "x", "start": "2027-03-02T10:00:00", "reminders": [{"minutes_before": 9_000_000_000_000_000_000u64}]}));
        bad(&mut db, "create_event", json!({"title": "x", "start": "2027-03-02T10:00:00", "reminders": [{"days_before": 100000}]}));
        bad(&mut db, "create_event", json!({"title": "x", "start": "2027-03-02T10:00:00", "reminders": [{"at": "soon"}]}));
        // A repeat rule that would quietly not repeat.
        bad(&mut db, "create_event", json!({"title": "x", "start": "2027-03-02T10:00:00", "recurrence": {"freq": "weekdays"}}));
        bad(&mut db, "create_event", json!({"title": "x", "start": "2027-03-02T10:00:00", "recurrence": {"freq": "weekly", "until": "someday"}}));
        bad(&mut db, "free_time", json!({"minutes": 100000}));
        assert!(db.all_events().unwrap().is_empty(), "nothing was stored");

        // One occurrence of a series: the scope must be said, never guessed.
        let r = call(&mut db, &c, "create_event", &json!({"title": "Gym", "start": "2027-03-02T18:00:00", "recurrence": {"freq": "weekly"}}));
        assert!(r.ok, "{r:?}");
        let id = id_of(&r.text);
        let e = bad(&mut db, "delete_event", json!({"event_id": id, "occurrence_start": "2027-03-09T18:00:00"}));
        assert!(e.contains("scope"), "{e}");
        bad(&mut db, "delete_event", json!({"event_id": id, "occurrence_start": "2027-03-09T18:00:00", "scope": "This"}));
        bad(&mut db, "update_event", json!({"event_id": id, "occurrence_start": "2027-03-09T18:00:00", "title": "Gym 2"}));
        assert!(db.get_event(&id).unwrap().unwrap().recurrence.is_some(), "the series is untouched");
        let r = call(&mut db, &c, "delete_event", &json!({"event_id": id, "occurrence_start": "2027-03-09T18:00:00", "scope": "this"}));
        assert!(r.ok && db.get_event(&id).unwrap().is_some(), "{r:?}");
    }

    /// One request without the token used to be able to end the whole app, and a
    /// stalled client used to block everyone else.
    #[test]
    fn the_door_survives_bad_clients() {
        let db = Mutex::new(Db::memory().unwrap());
        let file = std::env::temp_dir().join(format!("elise-door-{}-{}.json", std::process::id(), new_token()));
        let c = cfg("2027-03-01T09:00");
        let port = serve(move |tool, input| call(&mut db.lock().unwrap(), &c, tool, input), file.clone()).unwrap();
        let token = serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap()["token"].as_str().unwrap().to_string();
        let raw = |req: String| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        let ping = || raw(format!("GET /v1/ping HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n"));
        assert!(ping().starts_with("HTTP/1.1 200"));

        // Absurd lengths, with and without the token: refused, nothing allocated, still alive.
        for len in ["1000000000000", "18446744073709551615", "99999999999999999999999", "-1", "abc"] {
            let r = raw(format!("POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {len}\r\n\r\n"));
            assert!(r.starts_with("HTTP/1.1 401"), "{len}: {r}");
            let r = raw(format!("POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: {len}\r\n\r\n"));
            assert!(r.starts_with("HTTP/1.1 413") || r.starts_with("HTTP/1.1 400"), "{len}: {r}");
        }
        // Chunked bodies and endless headers are refused.
        let r = raw(format!("POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nTransfer-Encoding: chunked\r\n\r\n"));
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        let r = raw(format!("GET /v1/ping HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000)));
        assert!(r.starts_with("HTTP/1.1 400"), "{}", &r[..r.len().min(80)]);

        // Clients that connect and say nothing, or promise a body and never send it,
        // don't hold anyone else up.
        let silent: Vec<TcpStream> = (0..5).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        let mut stalled = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stalled
            .write_all(format!("POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: 5000\r\n\r\n").as_bytes())
            .unwrap();
        let t = std::time::Instant::now();
        assert!(ping().starts_with("HTTP/1.1 200"));
        assert!(t.elapsed() < Duration::from_secs(2), "a stalled client blocked the door for {:?}", t.elapsed());
        drop(silent);
        drop(stalled);
        assert!(ping().starts_with("HTTP/1.1 200"));
        let _ = std::fs::remove_file(file);
    }
}
