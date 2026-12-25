use super::*;
use chrono::Duration as Days;

fn cfg() -> Cfg {
    Cfg::from(&crate::settings::Settings::default())
}

struct Test(Mutex<Db>);
impl Host for Test {
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        super::call(&mut self.0.lock().unwrap(), &cfg(), name, args).map(|r| r.0)
    }
    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        (path == "index.html").then(|| b"<title>Elise</title>".to_vec())
    }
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
    (open(0, p.clone(), Test(Mutex::new(Db::memory().unwrap()))).unwrap(), p)
}

#[test]
fn only_the_paired_phone_gets_in() {
    let (door, p) = start();
    let port = door.port;
    assert!(raw(port, &format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")).contains("<title>Elise</title>"));
    assert!(post(port, "/api/state", "", "{}").starts_with("HTTP/1.1 401"));
    assert!(post(port, "/api/state", "Authorization: Bearer \r\n", "{}").starts_with("HTTP/1.1 401"));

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
    assert_eq!(result(&post(port, "/api/state", &first, "{}"))["ok"], true);
    // A second phone replaces the first; Disconnect and the switch shut both out.
    let second = pair();
    assert!(post(port, "/api/state", &first, "{}").starts_with("HTTP/1.1 401"));
    assert_eq!(result(&post(port, "/api/state", &second, "{}"))["ok"], true);
    p.lock().unwrap().set_enabled(false).unwrap();
    assert!(post(port, "/api/state", &second, "{}").starts_with("HTTP/1.1 401"));
    p.lock().unwrap().set_enabled(true).unwrap();
    p.lock().unwrap().disconnect().unwrap();
    assert!(post(port, "/api/state", &second, "{}").starts_with("HTTP/1.1 401"));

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
        raw(port, &format!("POST /api/state HTTP/1.1\r\nHost: {host}\r\n{auth}{extra}Content-Length: 2\r\n\r\n{{}}"))
    };
    assert!(req("evil.example", "").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), "Origin: https://evil.example\r\n").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), "Origin: null\r\n").starts_with("HTTP/1.1 403"));
    assert!(req(&format!("localhost:{port}"), &format!("Origin: http://localhost:{port}\r\n")).starts_with("HTTP/1.1 200"));

    let get = |path: &str| raw(port, &format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"));
    for path in ["/../elise.db", "/..%2felise.db", "/phone.json", "/C:/Windows/win.ini", "/a\\b"] {
        assert!(get(path).starts_with("HTTP/1.1 404"), "{path}");
    }
    assert!(get("/api/state").starts_with("HTTP/1.1 405"));

    for len in ["1000000000000", "18446744073709551616", "-1", "abc"] {
        for (path, a) in [("/api/state", auth.as_str()), ("/api/state", ""), ("/api/pair", "")] {
            let r = raw(port, &format!("POST {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{a}Content-Length: {len}\r\n\r\n"));
            assert!(r.starts_with("HTTP/1.1 4"), "{path} {len}: {r}");
        }
    }
    // Before pairing, nothing bigger than a code is read.
    assert!(post(port, "/api/pair", "", &"x".repeat(MAX_PAIR_BODY + 1)).starts_with("HTTP/1.1 413"));
    assert!(raw(port, "\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert!(post(port, "/api/state", &auth, "not json").starts_with("HTTP/1.1 400"));

    // Stalled clients hold nobody else up.
    let _stalled: Vec<_> = (0..8).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    let t = Instant::now();
    assert!(req(&format!("localhost:{port}"), "").starts_with("HTTP/1.1 200"));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn the_phone_does_the_owners_everyday_things_and_nothing_else() {
    let mut db = Db::memory().unwrap();
    let mut go = |name: &str, a: Value| super::call(&mut db, &cfg(), name, &a);

    let ev = go("create_event", json!({"event": {"title": "Gym", "start": "2031-05-05T18:00:00", "end": "2031-05-05T19:00:00",
        "recurrence": {"freq": "weekly"}, "reminders": [{"offsetMin": 30}]}})).unwrap();
    assert_eq!(ev.1, Touched::Calendar);
    let (id, series) = (ev.0["id"].clone(), ev.0.clone());
    let month = json!({"from": "2031-05-01T00:00:00", "to": "2031-06-01T00:00:00"});
    assert_eq!(go("list_occurrences", month.clone()).unwrap().0.as_array().unwrap().len(), 4);

    // One occurrence: the scope must be said.
    let one = json!({"id": id, "occStart": "2031-05-12T18:00:00"});
    assert!(go("delete_event", one.clone()).is_err());
    let mut with = one.clone();
    with["scope"] = json!("this");
    go("delete_event", with).unwrap();
    assert_eq!(go("list_occurrences", month.clone()).unwrap().0.as_array().unwrap().len(), 3);
    let mut moved = series.clone();
    moved["start"] = json!("2031-05-19T20:00:00");
    moved["end"] = json!("2031-05-19T21:00:00");
    go("update_event", json!({"id": id, "event": moved, "occStart": "2031-05-19T18:00:00", "scope": "this"})).unwrap();
    let list = go("list_occurrences", month).unwrap().0;
    assert!(list.as_array().unwrap().iter().any(|o| o["start"] == "2031-05-19T20:00:00"), "{list}");

    let p = go("project_add", json!({"name": "Lighthouse"})).unwrap().0;
    let t = go("task_add", json!({"projectId": p["id"], "text": "Dark mode"})).unwrap();
    assert_eq!(t.1, Touched::Board);
    go("task_add", json!({"projectId": "normal", "text": "Buy milk"})).unwrap();
    go("task_set_done", json!({"id": t.0["id"], "done": true})).unwrap();
    go("project_set_status", json!({"id": p["id"], "status": null})).unwrap();
    let prod = go("product_add", json!({"name": "Planner"})).unwrap().0;
    go("product_set_note", json!({"id": prod["id"], "note": "Price: 9"})).unwrap();
    let board = go("projects_get", json!({})).unwrap().0;
    assert_eq!((&board["projects"][0]["tasks"][0]["done"], &board["normal"][0]["text"], &board["products"][0]["note"]), (&json!(true), &json!("Buy milk"), &json!("Price: 9")));

    let y = checklist::current_year();
    let item = go("checklist_add", json!({"year": y, "text": "Read more"})).unwrap().0;
    go("checklist_set_done", json!({"id": item["id"], "done": true})).unwrap();
    assert!(go("checklist_get", json!({"year": y + 1})).is_err(), "next year is locked");

    let r = go("state", json!({})).unwrap().0["rev"].as_i64().unwrap();
    go("task_add", json!({"projectId": "normal", "text": "x"})).unwrap();
    assert!(go("state", json!({})).unwrap().0["rev"].as_i64().unwrap() > r);

    for name in ["get_settings", "set_settings", "set_api_key", "has_api_key", "storage_scan", "storage_show", "ics_export", "ics_import", "project_remove", "product_remove", "run_command", "undo_command", "quit", "phone_code", ""] {
        assert!(go(name, json!({})).is_err(), "{name} must not exist for the phone");
    }
}

/// Anything here that reached the date maths could close the app.
#[test]
fn hostile_dates_are_refused() {
    let mut db = Db::memory().unwrap();
    let good = json!({"title": "x", "start": "2031-05-05T18:00:00"});
    let with = |k: &str, v: Value| {
        let mut e = good.clone();
        e[k] = v;
        e
    };
    let bad = [
        with("title", json!("  ")),
        with("title", json!("x".repeat(301))),
        with("start", json!("+262142-12-31T23:59:59")),
        with("end", json!("9999-01-01T00:00:00")),
        with("color", json!("url(x)")),
        with("exdates", json!(["-262143-01-01"])),
        with("recurrence", json!({"freq": "daily", "interval": 0})),
        with("recurrence", json!({"freq": "yearly", "interval": 4_000_000_000u32})),
        with("recurrence", json!({"freq": "daily", "count": 4_000_000_000u32})),
        with("recurrence", json!({"freq": "daily", "until": "+262142-01-01"})),
        with("recurrence", json!({"freq": "weekly", "byWeekday": [200]})),
        with("reminders", json!([{"offsetMin": i64::MAX}])),
        with("reminders", json!([{"offsetMin": -5}])),
        with("reminders", json!([{"atTime": "99:99"}])),
        with("reminders", json!([{"at": "+262142-01-01T00:00:00"}])),
        json!(null),
        json!([1, 2]),
    ];
    for e in &bad {
        assert!(super::call(&mut db, &cfg(), "create_event", &json!({"event": e})).is_err(), "{e}");
    }
    let id = super::call(&mut db, &cfg(), "create_event", &json!({"event": good})).unwrap().0["id"].clone();
    for e in &bad {
        assert!(super::call(&mut db, &cfg(), "update_event", &json!({"id": id, "event": e})).is_err(), "{e}");
    }
    for (a, b) in [("+262142-01-01T00:00:00", "+262142-12-31T00:00:00"), ("2031-01-01T00:00:00", "2199-01-01T00:00:00"), ("2031-02-01T00:00:00", "2031-01-01T00:00:00")] {
        assert!(super::call(&mut db, &cfg(), "list_occurrences", &json!({"from": a, "to": b})).is_err());
    }
    assert!(super::call(&mut db, &cfg(), "delete_event", &json!({"id": id, "occStart": "+262142-01-01T00:00:00", "scope": "following"})).is_err());
    assert!(super::call(&mut db, &cfg(), "checklist_get", &json!({"year": i64::MAX})).is_err());
    assert_eq!(db.all_events().unwrap().len(), 1);
}

// ---------- trying it out ----------

struct Practice {
    db: Mutex<Db>,
    dir: PathBuf,
}

impl Host for Practice {
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        super::call(&mut self.db.lock().unwrap(), &cfg(), name, args).map(|r| r.0)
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
    let mut go = |name: &str, a: Value| super::call(&mut db, &cfg(), name, &a).unwrap().0;
    for e in [
        json!({"title": "Lunch with a friend", "start": at(0, "13:00"), "end": at(0, "14:00"), "location": "Old Town", "color": "#22b8cf"}),
        json!({"title": "Gym", "start": at(-7, "18:00"), "end": at(-7, "19:30"), "color": "#d70000", "recurrence": {"freq": "weekly"}, "reminders": [{"offsetMin": 30}]}),
        json!({"title": "Dentist", "start": at(1, "10:00"), "end": at(1, "11:00"), "color": "#5b6cff", "reminders": [{"offsetMin": 1440, "atTime": "09:00"}]}),
        json!({"title": "Call the bank", "start": at(3, "11:30"), "end": at(3, "12:00")}),
        json!({"title": "Project demo", "start": at(6, "15:00"), "end": at(6, "16:00"), "color": "#f2a93b", "notes": "Bring the laptop"}),
        json!({"title": "Mom's birthday", "start": at(9, "00:00"), "allDay": true, "color": "#ff4f8b", "recurrence": {"freq": "yearly"}}),
    ] {
        go("create_event", json!({"event": e}));
    }
    for t in ["Buy milk", "Renew the bus card", "Water the plants"] {
        go("task_add", json!({"projectId": "normal", "text": t}));
    }
    go("task_add", json!({"projectId": "elise", "text": "Try the phone version"}));
    let mut ids = vec![];
    for (name, tasks) in [
        ("Lighthouse", vec![("Landing page", true), ("Dark mode", false), ("Voice notes", false)]),
        ("Atlas", vec![("Offline maps", true), ("Search box", false)]),
        ("Paper Crane", vec![("Pick a name", true), ("First sketch", true)]),
        ("Tin Robot", vec![("Order parts", false)]),
    ] {
        let p = go("project_add", json!({"name": name}));
        for (text, done) in tasks {
            let t = go("task_add", json!({"projectId": p["id"], "text": text}));
            go("task_set_done", json!({"id": t["id"], "done": done}));
        }
        ids.push(p["id"].as_str().unwrap().to_string());
    }
    go("project_set_status", json!({"id": ids[2], "status": "done"}));
    for (name, status, note) in [("Calendar skill", "live", "Listed in autumn.\nIdeas: a shorter pitch, new pictures."), ("Photo checker", "not_ready", "Still needs a name and a price.")] {
        let p = go("product_add", json!({"name": name}));
        go("product_update", json!({"id": p["id"], "name": name, "status": status}));
        go("product_set_note", json!({"id": p["id"], "note": note}));
    }
    let y = checklist::current_year();
    for (t, done) in [("Read 12 books", true), ("Run 10 km", false), ("Learn to cook one new thing", false)] {
        let i = go("checklist_add", json!({"year": y, "text": t}));
        go("checklist_set_done", json!({"id": i["id"], "done": done}));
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
    let host = Practice { db: Mutex::new(db), dir };
    // Another port when the real Elise is using the usual one.
    let port = std::env::var("ELISE_PRACTICE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let _door = open(port, Arc::new(Mutex::new(p)), host).unwrap();
    println!("READY http://localhost:{port} (practice code 123456)");
    let _ = std::io::stdout().flush();
    std::thread::sleep(Duration::from_secs(12 * 3600));
}
