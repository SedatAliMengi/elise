use super::*;
use crate::db::{new_id, Db};
use crate::phone_lan as lan;
use crate::phone_sync::{self, Cfg};
use crate::{checklist, projects};
use chrono::Duration as Days;
use std::net::{Ipv4Addr, UdpSocket};

fn cfg() -> Cfg {
    Cfg::from(&crate::settings::Settings::default())
}

struct Test(Arc<Mutex<Db>>);
impl Host for Test {
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        if name != "sync" {
            return Err("no".into());
        }
        phone_sync::sync(&mut self.0.lock().unwrap(), &cfg(), args).map(|r| r.0)
    }
    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        (path == "index.html").then(|| b"<title>Elise</title>".to_vec())
    }
}

fn test_host() -> Test {
    Test(Arc::new(Mutex::new(Db::memory().unwrap())))
}

fn raw(port: u16, req: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn post(port: u16, path: &str, extra: &str, body: &str) -> String {
    raw(port, &format!("POST {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()))
}

fn result(answer: &str) -> Value {
    serde_json::from_str(answer.split("\r\n\r\n").nth(1).unwrap()).unwrap()
}

fn start() -> (Door, Arc<Mutex<Pairing>>) {
    let p = Arc::new(Mutex::new(Pairing::in_memory()));
    (open(0, p.clone(), test_host()).unwrap(), p)
}

#[test]
fn only_the_paired_phone_gets_in() {
    let (door, p) = start();
    let port = door.port;
    assert!(raw(port, &format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")).contains("<title>Elise</title>"));
    assert!(post(port, "/api/sync", "", "{}").starts_with("HTTP/1.1 401"));
    assert!(post(port, "/api/sync", "Authorization: Bearer \r\n", "{}").starts_with("HTTP/1.1 401"));

    // No code was asked for: nothing to guess.
    assert_eq!(result(&post(port, "/api/pair", "", r#"{"code":"000000"}"#))["ok"], false);
    // Five wrong guesses use the code up, even for the right one afterwards.
    let code = p.lock().unwrap().new_code();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    for _ in 0..5 {
        assert_eq!(result(&post(port, "/api/pair", "", &json!({"code": wrong}).to_string()))["ok"], false);
    }
    assert_eq!(result(&post(port, "/api/pair", "", &json!({"code": code}).to_string()))["ok"], false);

    let pair = || {
        let code = p.lock().unwrap().new_code();
        let body = json!({"code": code}).to_string();
        let token = result(&post(port, "/api/pair", "", &body))["result"].as_str().unwrap().to_string();
        assert_eq!(result(&post(port, "/api/pair", "", &body))["ok"], false, "a code works once");
        format!("Authorization: Bearer {token}\r\n")
    };
    let first = pair();
    assert_eq!(result(&post(port, "/api/sync", &first, "{}"))["ok"], true);
    assert_eq!(p.lock().unwrap().status().way, Some(Way::Cable));
    assert_eq!(result(&post(port, "/api/get_settings", &first, "{}"))["ok"], false);
    // A second phone replaces the first; Disconnect and the switch shut both out.
    let second = pair();
    assert!(post(port, "/api/sync", &first, "{}").starts_with("HTTP/1.1 401"));
    assert_eq!(result(&post(port, "/api/sync", &second, "{}"))["ok"], true);
    p.lock().unwrap().set_enabled(false).unwrap();
    assert!(post(port, "/api/sync", &second, "{}").starts_with("HTTP/1.1 401"));
    p.lock().unwrap().set_enabled(true).unwrap();
    p.lock().unwrap().disconnect().unwrap();
    assert!(post(port, "/api/sync", &second, "{}").starts_with("HTTP/1.1 401"));

    drop(door);
    std::thread::sleep(Duration::from_millis(200));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "the port is closed when the switch is off");
}

#[test]
fn other_websites_and_bad_clients_are_refused() {
    let (door, p) = start();
    let port = door.port;
    let code = p.lock().unwrap().new_code();
    let token = p.lock().unwrap().pair(&code).unwrap();
    let auth = format!("Authorization: Bearer {token}\r\n");
    let req = |host: &str, extra: &str| {
        raw(port, &format!("POST /api/sync HTTP/1.1\r\nHost: {host}\r\n{auth}{extra}Content-Length: 2\r\n\r\n{{}}"))
    };
    assert!(req("evil.example", "").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), "Origin: https://evil.example\r\n").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), "Origin: null\r\n").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), &format!("Origin: http://localhost:{port}\r\n")).starts_with("HTTP/1.1 200"));

    let get = |path: &str| raw(port, &format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"));
    for path in ["/../elise.db", "/..%2felise.db", "/phone.json", "/C:/Windows/win.ini", "/a\\b"] {
        assert!(get(path).starts_with("HTTP/1.1 404"), "{path}");
    }
    assert!(get("/api/sync").starts_with("HTTP/1.1 405"));

    for len in ["1000000000000", "18446744073709551616", "-1", "abc"] {
        for (path, a) in [("/api/sync", auth.as_str()), ("/api/sync", ""), ("/api/pair", "")] {
            let r = raw(port, &format!("POST {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{a}Content-Length: {len}\r\n\r\n"));
            assert!(r.starts_with("HTTP/1.1 4"), "{path} {len}: {r}");
        }
    }
    // Before pairing, nothing bigger than a code is read.
    assert!(post(port, "/api/pair", "", &"x".repeat(MAX_PAIR_BODY + 1)).starts_with("HTTP/1.1 413"));
    assert!(raw(port, "\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert!(post(port, "/api/sync", &auth, "not json").starts_with("HTTP/1.1 400"));

    // Stalled clients hold nobody else up.
    let _stalled: Vec<_> = (0..8).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    let t = Instant::now();
    assert!(req(&format!("localhost:{port}"), "").starts_with("HTTP/1.1 200"));
    assert!(t.elapsed() < Duration::from_secs(2));
}

// ---------- the home Wi-Fi ----------

/// One exchange the way the phone does it. None: the line was closed.
fn talk(port: u16, key: &str, body: &[u8], spoil: impl Fn(&mut Vec<u8>)) -> Option<Value> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(12))).unwrap();
    let mut laptop = [0u8; 32];
    s.read_exact(&mut laptop).ok()?;
    let mine = [7u8; 32];
    let sealed = lan::seal(&lan::one_time(key, lan::ASK, &laptop, &mine), body.to_vec()).unwrap();
    let mut out = [&mine[..], &(sealed.len() as u32).to_be_bytes(), &sealed].concat();
    spoil(&mut out);
    s.write_all(&out).ok()?;
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut len = [0u8; 4];
    s.read_exact(&mut len).ok()?;
    let mut answer = vec![0u8; u32::from_be_bytes(len) as usize];
    s.read_exact(&mut answer).ok()?;
    assert!(!String::from_utf8_lossy(&answer).contains("snapshot"), "never in the clear");
    serde_json::from_slice(&lan::unseal(&lan::one_time(key, lan::ANSWER, &laptop, &mine), answer)?).ok()
}

/// Bound to 127.0.0.1 here, so that Windows doesn't ask about the test program.
fn start_lan() -> (lan::Lan, Arc<Mutex<Pairing>>, String) {
    let p = Arc::new(Mutex::new(Pairing::in_memory()));
    let code = p.lock().unwrap().new_code();
    let key = p.lock().unwrap().pair(&code).unwrap();
    (lan::open(Ipv4Addr::LOCALHOST, 0, p.clone(), test_host()).unwrap(), p, key)
}

#[test]
fn over_wifi_only_the_key_opens_it() {
    let (door, p, key) = start_lan();
    let port = door.port;
    let ops = json!({"ops": [{"op": new_id(), "at": 5, "name": "task_add", "args": {"id": new_id(), "projectId": "normal", "text": "From the bus"}}]}).to_string();
    let r = talk(port, &key, ops.as_bytes(), |_| {}).unwrap();
    assert_eq!(r["result"]["snapshot"]["board"]["normal"][0]["text"], "From the bus");
    assert_eq!(p.lock().unwrap().status().way, Some(Way::Wifi));

    assert!(talk(port, &"0".repeat(64), b"{}", |_| {}).is_none(), "another key");
    assert!(talk(port, &key, b"{}", |b| *b.last_mut().unwrap() ^= 1).is_none(), "changed on the way");
    assert!(talk(port, &key, b"{}", |b| b[0] ^= 1).is_none());
    assert!(talk(port, &key, b"not json", |_| {}).is_none());
    for len in [0u32, 15, u32::MAX, MAX_BODY as u32 + 17] {
        assert!(talk(port, &key, b"{}", |b| b[32..36].copy_from_slice(&len.to_be_bytes())).is_none(), "{len}");
    }

    // A message heard earlier is worthless: the laptop's half is new every time.
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut a = [0u8; 32];
    s.read_exact(&mut a).unwrap();
    let old = lan::seal(&lan::one_time(&key, lan::ASK, &a, &[7; 32]), b"{}".to_vec()).unwrap();
    assert!(talk(port, &key, b"{}", |b| {
        b.truncate(36);
        b.extend(&old);
    })
    .is_none());

    // Someone who only connects holds nobody up.
    let _stalled: Vec<_> = (0..8).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    let t = Instant::now();
    assert!(talk(port, &key, b"{}", |_| {}).is_some());
    assert!(t.elapsed() < Duration::from_secs(2));

    p.lock().unwrap().set_enabled(false).unwrap();
    assert!(talk(port, &key, b"{}", |_| {}).is_none(), "switched off");
    p.lock().unwrap().set_enabled(true).unwrap();
    p.lock().unwrap().disconnect().unwrap();
    assert!(talk(port, &key, b"{}", |_| {}).is_none(), "disconnected");
    drop(door);
    std::thread::sleep(Duration::from_millis(200));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    assert!(UdpSocket::bind(("127.0.0.1", port)).is_ok(), "both listeners are gone");
}

#[test]
fn it_answers_a_call_only_from_its_phone() {
    let (door, _p, key) = start_lan();
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let call = |key: &str| [&[3u8; 16][..], &lan::mac(key, &[lan::FIND.as_bytes(), &[3; 16]])].concat();
    let mut buf = [0u8; 64];
    for wrong in [vec![], vec![0; 48], vec![1; 64], b"M-SEARCH * HTTP/1.1".to_vec(), call(&"0".repeat(64)), call(&key)[..47].to_vec()] {
        s.send_to(&wrong, ("127.0.0.1", door.port)).unwrap();
        assert!(s.recv(&mut buf).is_err(), "silent for strangers");
    }
    s.send_to(&call(&key), ("127.0.0.1", door.port)).unwrap();
    let n = s.recv(&mut buf).unwrap();
    assert_eq!(buf[..n], lan::mac(&key, &[lan::HERE.as_bytes(), &[3; 16]]));
}

// ---------- trying it out ----------

struct Practice {
    db: Arc<Mutex<Db>>,
    dir: PathBuf,
}

impl Host for Practice {
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        Test(self.db.clone()).call(name, args)
    }
    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(path)).ok()
    }
}

/// The page really is inside the app, under the names `PhoneHost::asset` looks for.
/// Only an installer-like build carries pages:
/// `cargo test --lib --features tauri/custom-protocol phone_page -- --ignored`
#[test]
#[ignore]
fn phone_page_is_built_in() {
    let ctx = crate::context();
    let names: Vec<String> = ctx.assets().iter().map(|(k, _)| k.trim_start_matches('/').to_string()).collect();
    for f in ["phone/index.html", "phone/manifest.webmanifest", "phone/icon-192.png"] {
        assert!(names.iter().any(|n| n == f), "{f} is missing: {names:?}");
    }
    let html = ctx.assets().get(&"phone/index.html".into()).unwrap();
    let html = String::from_utf8(html.into_owned()).unwrap();
    let script = html.split("src=\"").nth(1).unwrap().split('"').next().unwrap();
    assert!(names.iter().any(|n| *n == format!("phone{script}")), "{script}");
}

/// The phone version on made-up data, for trying it on this PC:
/// `node phone/try.mjs`. Nothing touches the real calendar; it is gone when it stops.
#[test]
#[ignore]
fn phone_practice() {
    let mut db = Db::memory().unwrap();
    let today = crate::db::now().date();
    let at = |d: i64, t: &str| format!("{}T{t}:00", today + Days::days(d));
    for e in [
        json!({"title": "Lunch with a friend", "start": at(0, "13:00"), "end": at(0, "14:00"), "location": "Old Town", "color": "#22b8cf"}),
        json!({"title": "Gym", "start": at(-7, "18:00"), "end": at(-7, "19:30"), "color": "#d70000", "recurrence": {"freq": "weekly"}, "reminders": [{"offsetMin": 30}]}),
        json!({"title": "Dentist", "start": at(1, "10:00"), "end": at(1, "11:00"), "color": "#5b6cff", "reminders": [{"offsetMin": 1440, "atTime": "09:00"}]}),
        json!({"title": "Call the bank", "start": at(3, "11:30"), "end": at(3, "12:00")}),
        json!({"title": "Project demo", "start": at(6, "15:00"), "end": at(6, "16:00"), "color": "#f2a93b", "notes": "Bring the laptop"}),
        json!({"title": "Mom's birthday", "start": at(9, "00:00"), "allDay": true, "color": "#ff4f8b", "recurrence": {"freq": "yearly"}, "reminders": [{"offsetMin": 1440}]}),
    ] {
        crate::events::create(&mut db, serde_json::from_value(e).unwrap()).unwrap();
    }
    for t in ["Buy milk", "Renew the bus card", "Water the plants"] {
        projects::add_task(&db, "normal", t).unwrap();
    }
    projects::add_task(&db, "elise", "Try the phone version").unwrap();
    let mut ids = vec![];
    for (name, tasks) in [
        ("Lighthouse", vec![("Landing page", true), ("Dark mode", false), ("Voice notes", false)]),
        ("Atlas", vec![("Offline maps", true), ("Search box", false)]),
        ("Paper Crane", vec![("Pick a name", true), ("First sketch", true)]),
        ("Tin Robot", vec![("Order parts", false)]),
    ] {
        let p = projects::add_project(&db, name).unwrap();
        for (text, done) in tasks {
            let t = projects::add_task(&db, &p.id, text).unwrap();
            db.task_set_done(&t.id, done).unwrap();
        }
        ids.push(p.id);
    }
    projects::set_status(&db, &ids[2], Some("done")).unwrap();
    for (name, status, note) in [("Calendar skill", "live", "Listed in autumn.\nIdeas: a shorter pitch, new pictures."), ("Photo checker", "not_ready", "Still needs a name and a price.")] {
        let p = projects::add_product(&db, name).unwrap();
        projects::update_product(&db, &p.id, name, status).unwrap();
        projects::set_product_note(&db, &p.id, note).unwrap();
    }
    let y = checklist::current_year();
    for (t, done) in [("Read 12 books", true), ("Run 10 km", false), ("Learn to cook one new thing", false)] {
        let i = checklist::add(&db, y, t, y).unwrap();
        checklist::set_done(&db, &i.id, done, y).unwrap();
    }
    let g = projects::add_group(&db, "Main projects", "#ff4f6d").unwrap();
    let columns: Vec<Vec<projects::Entry>> = serde_json::from_value(json!([
        [{"id": g.id, "group": true, "items": [ids[0], ids[1]]}], [{"id": ids[2], "group": false, "items": []}], [{"id": ids[3], "group": false, "items": []}], []
    ]))
    .unwrap();
    projects::arrange(&db, &columns).unwrap();

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist/phone");
    let mut p = Pairing::in_memory();
    // Practice only: a fixed code that keeps working.
    p.code = Some(Code { code: "123456".into(), until: Instant::now() + Duration::from_secs(12 * 3600), tries: 0 });
    let (db, p) = (Arc::new(Mutex::new(db)), Arc::new(Mutex::new(p)));
    // Another port when the real Elise is using the usual one. The "Wi-Fi" door
    // is the one after it, on this PC only.
    let port = std::env::var("ELISE_PRACTICE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let _door = open(port, p.clone(), Practice { db: db.clone(), dir: dir.clone() }).unwrap();
    let _lan = lan::open(Ipv4Addr::LOCALHOST, port + 1, p, Practice { db, dir }).unwrap();
    println!("READY http://localhost:{port} (practice code 123456)");
    let _ = std::io::stdout().flush();
    std::thread::sleep(Duration::from_secs(12 * 3600));
}
