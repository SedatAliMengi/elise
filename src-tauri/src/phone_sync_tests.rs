use super::*;

fn cfg() -> Cfg {
    Cfg::from(&crate::settings::Settings::default())
}

fn clock() -> i64 {
    Local::now().timestamp()
}

/// The phone: a batch of changes, all made `ago` seconds ago.
fn send(db: &mut Db, ago: i64, ops: &[(&str, Value)]) -> Value {
    let ops: Vec<Value> = ops.iter().map(|(name, args)| json!({"op": new_id(), "at": clock() - ago, "name": name, "args": args})).collect();
    sync(db, &cfg(), &json!({"rev": null, "ops": ops})).unwrap().0
}

fn quiet(r: &Value) {
    assert_eq!(r["notes"], json!([]), "{r}");
}

fn gym(id: &str) -> Value {
    json!({"id": id, "title": "Gym", "start": "2031-05-05T18:00:00", "end": "2031-05-05T19:00:00",
        "recurrence": {"freq": "weekly"}, "reminders": [{"id": new_id(), "offsetMin": 30}]})
}

#[test]
fn a_whole_day_away_arrives_in_one_go() {
    let mut db = Db::memory().unwrap();
    let (ev, split, p, t, prod, item) = (new_id(), new_id(), new_id(), new_id(), new_id(), new_id());
    let y = checklist::current_year();
    let mut moved = gym(&ev);
    moved["start"] = json!("2031-05-19T20:00:00");
    moved["end"] = json!("2031-05-19T21:00:00");
    let mut renamed = moved.clone();
    renamed["id"] = json!(split);
    renamed["recurrence"] = Value::Null;
    renamed["title"] = json!("Long gym");
    let r = send(&mut db, 60, &[
        ("create_event", json!({"event": gym(&ev)})),
        ("delete_event", json!({"id": ev, "occStart": "2031-05-12T18:00:00", "scope": "this"})),
        ("update_event", json!({"id": ev, "newId": split, "event": moved, "occStart": "2031-05-19T18:00:00", "scope": "this"})),
        // Later changes to something that was new itself.
        ("update_event", json!({"id": split, "newId": new_id(), "event": renamed, "occStart": null, "scope": "all"})),
        ("project_add", json!({"id": p, "name": "Lighthouse"})),
        ("task_add", json!({"id": t, "projectId": p, "text": "Dark mode"})),
        ("task_set_text", json!({"id": t, "projectId": p, "text": "Darker mode"})),
        ("task_set_done", json!({"id": t, "done": true})),
        ("project_set_status", json!({"id": p, "status": "for_now"})),
        ("task_add", json!({"id": new_id(), "projectId": "normal", "text": "Buy milk"})),
        ("product_add", json!({"id": prod, "name": "Planner"})),
        ("product_update", json!({"id": prod, "name": "Planner 2", "status": "live"})),
        ("product_set_note", json!({"id": prod, "name": "Planner 2", "status": "live", "before": "", "note": "Price: 9"})),
        ("checklist_add", json!({"id": item, "year": y, "text": "Read more"})),
        ("checklist_set_done", json!({"id": item, "done": true})),
    ]);
    quiet(&r);
    assert_eq!(r["done"].as_array().unwrap().len(), 15);
    let s = &r["snapshot"];
    let events = s["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    let one = events.iter().find(|e| e["id"] == json!(split)).unwrap();
    assert_eq!((&one["title"], &one["start"]), (&json!("Long gym"), &json!("2031-05-19T20:00:00")));
    let b = &s["board"];
    assert_eq!((&b["projects"][0]["tasks"][0]["text"], &b["projects"][0]["tasks"][0]["done"], &b["projects"][0]["status"]), (&json!("Darker mode"), &json!(true), &json!("for_now")));
    assert_eq!((&b["normal"][0]["text"], &b["products"][0]["name"], &b["products"][0]["note"]), (&json!("Buy milk"), &json!("Planner 2"), &json!("Price: 9")));
    assert_eq!(s["lists"][y.to_string()][0]["done"], true);

    // Nothing new: no second copy of everything.
    let again = sync(&mut db, &cfg(), &json!({"rev": r["rev"], "ops": []})).unwrap().0;
    assert_eq!((&again["snapshot"], &again["rev"]), (&Value::Null, &r["rev"]));
}

#[test]
fn a_lost_answer_changes_nothing_twice() {
    let mut db = Db::memory().unwrap();
    let ev = new_id();
    let mut moved = gym(&ev);
    moved["start"] = json!("2031-05-19T20:00:00");
    moved["end"] = Value::Null;
    let mut ops: Vec<Value> = [
        ("create_event", json!({"event": gym(&ev)})),
        ("update_event", json!({"id": ev, "newId": new_id(), "event": moved, "occStart": "2031-05-19T18:00:00", "scope": "following"})),
        ("task_add", json!({"id": new_id(), "projectId": "elise", "text": "Once"})),
        ("task_add", json!({"id": new_id(), "projectId": "elise", "text": "  "})),
    ]
    .iter()
    .map(|(n, a)| json!({"op": new_id(), "at": clock(), "name": n, "args": a}))
    .collect();
    let first = sync(&mut db, &cfg(), &json!({"ops": ops})).unwrap().0;
    assert_eq!(first["notes"].as_array().unwrap().len(), 1, "an empty line is refused, and said so");
    let (second, touched) = sync(&mut db, &cfg(), &json!({"ops": ops})).unwrap();
    assert_eq!((&second["done"], &second["notes"], touched.len()), (&first["done"], &first["notes"], 0));
    // Even if Elise stopped before she could write down that it was done.
    for o in &mut ops {
        o["op"] = json!(new_id());
    }
    let third = sync(&mut db, &cfg(), &json!({"ops": ops})).unwrap().0;
    assert_eq!(third["snapshot"]["events"], first["snapshot"]["events"]);
    assert_eq!(third["snapshot"]["board"], first["snapshot"]["board"]);
}

#[test]
fn the_newer_change_stays() {
    let mut db = Db::memory().unwrap();
    let ev = new_id();
    let (t, gone, tagged) = (new_id(), new_id(), new_id());
    let single = |title: &str| json!({"id": ev, "title": title, "start": "2031-05-05T18:00:00"});
    send(&mut db, 1000, &[
        ("create_event", json!({"event": single("Dentist")})),
        ("task_add", json!({"id": t, "projectId": "normal", "text": "Milk"})),
        ("task_add", json!({"id": gone, "projectId": "normal", "text": "Bread"})),
        ("project_add", json!({"id": tagged, "name": "Lighthouse"})),
    ]);
    // On the laptop, 500 seconds ago.
    let mark = db.touch_mark().unwrap();
    let mut e = db.get_event(&ev).unwrap().unwrap();
    e.title = "Dentist, moved".into();
    db.upsert(e).unwrap();
    db.task_set_text(&t, "Oat milk").unwrap();
    db.task_remove(&gone).unwrap();
    db.project_set_status(&tagged, Some("done")).unwrap();
    db.touch_restamp(mark, clock() - 500).unwrap();

    // The phone's changes from before that lose, and the owner hears about the words.
    let r = send(&mut db, 800, &[
        ("update_event", json!({"id": ev, "newId": new_id(), "event": single("Doctor"), "occStart": null, "scope": "all"})),
        ("delete_event", json!({"id": ev, "occStart": null, "scope": null})),
        ("task_set_text", json!({"id": t, "projectId": "normal", "text": "Soy milk"})),
        ("task_set_done", json!({"id": t, "done": true})),
        ("task_set_text", json!({"id": gone, "projectId": "normal", "text": "Rye bread"})),
        ("project_set_status", json!({"id": tagged, "status": null})),
    ]);
    assert_eq!(r["notes"].as_array().unwrap().len(), 4, "{r}");
    let b = &r["snapshot"]["board"];
    assert_eq!(r["snapshot"]["events"][0]["title"], "Dentist, moved");
    // Ticking and renaming don't get in each other's way.
    assert_eq!((&b["normal"][0]["text"], &b["normal"][0]["done"], b["normal"].as_array().unwrap().len()), (&json!("Oat milk"), &json!(true), 1));
    assert_eq!(b["projects"][0]["status"], "done");

    // The ones from after it win; words for something removed come back.
    let r = send(&mut db, 100, &[
        ("update_event", json!({"id": ev, "newId": new_id(), "event": single("Doctor"), "occStart": null, "scope": "all"})),
        ("task_set_text", json!({"id": gone, "projectId": "normal", "text": "Rye bread"})),
        ("task_add", json!({"id": new_id(), "projectId": new_id(), "text": "For a project that is gone"})),
    ]);
    quiet(&r);
    assert_eq!(r["snapshot"]["events"][0]["title"], "Doctor");
    let normal: Vec<&str> = r["snapshot"]["board"]["normal"].as_array().unwrap().iter().map(|t| t["text"].as_str().unwrap()).collect();
    assert_eq!(normal, ["Oat milk", "Rye bread", "For a project that is gone"]);

    // Deleted on the laptop, then written on the phone: it comes back as its own event.
    let mark = db.touch_mark().unwrap();
    db.delete(&ev).unwrap();
    db.touch_restamp(mark, clock() - 50).unwrap();
    let older = send(&mut db, 60, &[("update_event", json!({"id": ev, "newId": new_id(), "event": single("Old"), "occStart": null, "scope": "all"}))]);
    assert_eq!((older["notes"].as_array().unwrap().len(), older["snapshot"]["events"].as_array().unwrap().len()), (1, 0));
    let later = send(&mut db, 40, &[("update_event", json!({"id": ev, "newId": new_id(), "event": single("New"), "occStart": null, "scope": "all"}))]);
    assert_eq!(later["snapshot"]["events"][0]["title"], "New");
}

#[test]
fn notes_keep_both_texts() {
    let mut db = Db::memory().unwrap();
    let id = new_id();
    let note = |before: &str, note: &str| ("product_set_note", json!({"id": id, "name": "Planner", "status": "live", "before": before, "note": note}));
    send(&mut db, 500, &[("product_add", json!({"id": id, "name": "Planner"})), note("", "One")]);
    db.product_set_note(&id, "One, laptop").unwrap();
    let r = send(&mut db, 400, &[note("One", "One, phone")]);
    assert_eq!(r["snapshot"]["board"]["products"][0]["note"], "One, laptop\n\nFrom the phone:\nOne, phone");
    db.product_remove(&id).unwrap();
    let r = send(&mut db, 300, &[note("One", "Still here")]);
    let p = &r["snapshot"]["board"]["products"][0];
    assert_eq!((&p["name"], &p["status"], &p["note"]), (&json!("Planner"), &json!("live"), &json!("Still here")));
}

#[test]
fn an_evening_the_laptop_took_out_stays_out() {
    let mut db = Db::memory().unwrap();
    let ev = new_id();
    send(&mut db, 1000, &[("create_event", json!({"event": gym(&ev)}))]);
    let occ = NaiveDateTime::parse_from_str("2031-05-12T18:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
    events::remove(&mut db, &ev, Some(occ), Scope::This).unwrap();
    let mut moved = gym(&ev);
    moved["start"] = json!("2031-05-12T20:00:00");
    moved["end"] = json!("2031-05-12T21:00:00");
    let change = |day: &str| ("update_event", json!({"id": ev, "newId": new_id(), "event": moved, "occStart": day, "scope": "this"}));
    let r = send(&mut db, 500, &[change("2031-05-12T18:00:00")]);
    assert_eq!((r["notes"].as_array().unwrap().len(), r["snapshot"]["events"].as_array().unwrap().len()), (1, 1));
    // Another evening of the same series is not affected.
    quiet(&send(&mut db, 500, &[change("2031-05-19T18:00:00")]));
    assert_eq!(db.all_events().unwrap().len(), 2);
}

#[test]
fn reminders_to_come() {
    let now = NaiveDateTime::parse_from_str("2031-05-05T17:45:00", "%Y-%m-%dT%H:%M:%S").unwrap();
    let ev = |v: Value| serde_json::from_value::<Event>(v).unwrap();
    let mut cut = gym("g");
    cut["exdates"] = json!(["2031-05-19"]);
    let list = upcoming(&[
        ev(cut),
        ev(json!({"title": "Birthday", "start": "2031-05-10T00:00:00", "allDay": true, "reminders": [{"id": "b", "offsetMin": 1440}]})),
        ev(json!({"title": "Fixed", "start": "2031-05-08T10:00:00", "reminders": [{"id": "f", "at": "2031-05-07T08:00:00"}, {"id": "p", "at": "2031-05-01T08:00:00"}]})),
        ev(json!({"title": "Quiet", "start": "2031-05-08T10:00:00"})),
    ], &cfg(), now);
    let first: Vec<(&str, &str)> = list.iter().take(4).map(|r| (r["title"].as_str().unwrap(), r["fire"].as_str().unwrap())).collect();
    // Today's gym reminder (17:30) is over; the 19th was taken out.
    assert_eq!(first, [("Fixed", "2031-05-07T08:00:00"), ("Birthday", "2031-05-09T09:00:00"), ("Gym", "2031-05-12T17:30:00"), ("Gym", "2031-05-26T17:30:00")]);
    let daily = ev(json!({"title": "Pills", "start": "2020-01-01T08:00:00", "recurrence": {"freq": "daily"}, "reminders": [{"id": "d", "offsetMin": 0}]}));
    assert_eq!(upcoming(&[daily], &cfg(), now).len(), MOST_REMINDERS);
}

/// Anything here that reached the date maths could close the app.
#[test]
fn hostile_changes_are_refused() {
    let mut db = Db::memory().unwrap();
    let good = json!({"id": new_id(), "title": "x", "start": "2031-05-05T18:00:00"});
    let with = |k: &str, v: Value| {
        let mut e = good.clone();
        e[k] = v;
        e
    };
    send(&mut db, 0, &[("create_event", json!({"event": good}))]);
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
        let mut new = e.clone();
        if new.is_object() {
            new["id"] = json!(new_id());
        }
        let r = send(&mut db, 0, &[
            ("create_event", json!({"event": new})),
            ("update_event", json!({"id": good["id"], "newId": new_id(), "event": e, "occStart": null, "scope": "all"})),
        ]);
        assert_eq!(r["notes"].as_array().unwrap().len(), 2, "{e}");
    }
    let id = &good["id"];
    let y = checklist::current_year();
    let refused = [
        ("create_event", json!({"event": with("id", json!("../x"))})),
        ("create_event", json!({"event": with("id", json!(""))})),
        ("update_event", json!({"id": id, "newId": "x", "event": good, "occStart": null, "scope": "all"})),
        ("delete_event", json!({"id": id, "occStart": "+262142-01-01T00:00:00", "scope": "following"})),
        ("delete_event", json!({"id": id, "occStart": "2031-05-05T18:00:00"})),
        ("checklist_add", json!({"id": new_id(), "year": i64::MAX, "text": "x"})),
        ("checklist_add", json!({"id": new_id(), "year": y + 1, "text": "x"})),
        ("checklist_add", json!({"id": new_id(), "year": y - 1, "text": "x"})),
        ("project_remove", json!({"id": "x"})),
        ("product_remove", json!({"id": "x"})),
        ("run_command", json!({"text": "x"})),
        ("undo_command", json!({})),
        ("get_settings", json!({})),
        ("set_api_key", json!({"key": "x"})),
        ("storage_scan", json!({})),
        ("ics_export", json!({})),
        ("", json!(null)),
    ];
    for (name, args) in &refused {
        assert_eq!(send(&mut db, 0, &[(name, args.clone())])["notes"].as_array().unwrap().len(), 1, "{name} {args}");
    }
    assert_eq!(db.all_events().unwrap().len(), 1);

    // Odd envelopes: no crash, and what has an id is dealt with.
    for a in [json!(null), json!([]), json!({"ops": 5}), json!({"rev": 7, "ops": [null, 1, {}, {"op": 5}, {"op": "x".repeat(65)}]})] {
        assert_eq!(sync(&mut db, &cfg(), &a).unwrap().0["done"], json!([]));
    }
    let r = sync(&mut db, &cfg(), &json!({"ops": [{"op": "a"}, {"op": "b", "at": "x", "name": "task_add"}, {"op": "c", "at": i64::MIN, "name": "checklist_remove", "args": {"id": "x"}}, {"op": "d", "at": i64::MAX, "name": "checklist_remove", "args": {"id": "x"}}]})).unwrap().0;
    assert_eq!((&r["done"], r["notes"].as_array().unwrap().len()), (&json!(["a", "b", "c", "d"]), 2));
}

/// A phone whose clock runs ahead must not win against every later change here.
#[test]
fn a_clock_running_ahead_is_not_newer_for_ever() {
    let mut db = Db::memory().unwrap();
    let id = new_id();
    send(&mut db, -1_000_000, &[("task_add", json!({"id": id, "projectId": "normal", "text": "a"})), ("task_set_text", json!({"id": id, "projectId": "normal", "text": "b"}))]);
    assert!(db.touched_at(&format!("text:{id}")).unwrap().unwrap() <= clock());
}
