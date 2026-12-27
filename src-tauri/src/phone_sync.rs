//! What the phone and the laptop tell each other: one exchange, [`sync`].
//!
//! The phone keeps a full copy and works on it alone. When it reaches this
//! Elise it sends the changes made there (in order, each with its own id and the
//! moment it was made) and gets back the newest state of everything.
//!
//! - A change sent twice (the answer got lost) counts once: `phone_ops`.
//! - Changed on both sides: the newer change stays (`touched` in the database
//!   knows when something last changed here). Notes keep both texts.
//! - Nothing typed is lost: words for something that was removed here come back
//!   as something of their own, unless it was removed after they were written.
//! - Only what `apply()` knows exists for the phone: no files, no settings, no
//!   API key, no commands to Elise, and no removing projects or products.
//!
//! Release builds abort on panic, so everything that feeds date maths is checked
//! first (`sane_event`, `occurrence`).

use std::sync::OnceLock;

use chrono::{Datelike, Duration, Local, NaiveDateTime, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::db::{new_id, Db};
use crate::events::{self, Scope};
use crate::model::Event;
use crate::{checklist, projects, recur};

/// Reminders are handed to the phone this far ahead, the nearest first.
const AHEAD_DAYS: i64 = 400;
const MOST_REMINDERS: usize = 300;

/// What changed here, so the laptop's windows can refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touched {
    Calendar,
    Board,
    Checklist,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Cfg {
    pub nihil: bool,
    pub default_reminder_time: String,
    pub default_event_minutes: i64,
    pub week_starts_monday: bool,
    #[serde(rename = "time24h")]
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

// ---------- checks ----------

const FAR: &str = "Dates must be between the years 1970 and 2200.";

fn good_year(d: impl Datelike) -> bool {
    (1970..=2200).contains(&d.year())
}

/// Refuses an event that the date maths, the scheduler or the screens can't handle.
fn sane_event(ev: &Event) -> Result<(), String> {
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

/// One typed field of a change.
fn arg<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
    serde_json::from_value(a.get(k).cloned().unwrap_or(Value::Null)).map_err(|_| format!("The phone sent a bad \"{k}\"."))
}

/// An id the phone chose for something new.
fn fresh(a: &Value, k: &str) -> Result<String, String> {
    let id: String = arg(a, k)?;
    match uuid::Uuid::parse_str(&id) {
        Ok(u) if u.to_string() == id => Ok(id),
        _ => Err(format!("The phone sent a bad \"{k}\".")),
    }
}

/// Which occurrences a change is for. A repeating event's occurrence always
/// comes with a scope; it is never guessed.
fn occurrence(a: &Value) -> Result<(Option<NaiveDateTime>, Scope), String> {
    let occ: Option<NaiveDateTime> = arg(a, "occStart")?;
    if occ.is_some_and(|d| !good_year(d)) {
        return Err(FAR.into());
    }
    let scope: Option<Scope> = arg(a, "scope")?;
    match (occ, scope) {
        (Some(_), None) => Err("Which occurrences? The phone didn't say.".into()),
        (occ, scope) => Ok((occ, scope.unwrap_or_default())),
    }
}

// ---------- the phone's changes ----------

#[derive(Deserialize)]
struct Op {
    /// When it was made on the phone (UTC seconds).
    at: i64,
    name: String,
    #[serde(default)]
    args: Value,
}

/// Makes one change. Ok(Some(sentence)): it was left out, and the owner should know.
fn apply(db: &mut Db, op: &Op, touched: &mut Vec<Touched>) -> Result<Option<String>, String> {
    let a = &op.args;
    let id = || arg::<String>(a, "id");
    let text = |k: &str| arg::<String>(a, k);
    // Changed here after the phone's change was made: that one stays.
    let newer = |db: &Db, key: String| -> Result<bool, String> { Ok(db.touched_at(&key)?.is_some_and(|t| t > op.at)) };
    let kept = |what: &str| Ok(Some(format!("“{}” was changed on the laptop after that, so the laptop's version stays.", short(what))));
    let list = |db: &Db| -> Result<String, String> {
        // Its project was removed here: the Normal Checklist takes it.
        let l = text("projectId")?;
        Ok(if l == projects::ELISE_LIST || db.project_exists(&l)? { l } else { projects::NORMAL_LIST.into() })
    };

    match op.name.as_str() {
        // calendar
        "create_event" => {
            let mut ev: Event = arg(a, "event")?;
            sane_event(&ev)?;
            fresh(&a["event"], "id")?;
            if db.has("events", &ev.id)? {
                return Ok(None);
            }
            touched.push(Touched::Calendar);
            ev.reminders.iter_mut().for_each(|r| r.id.clear());
            db.upsert(Event { parent_id: None, created_at: None, ..ev })?;
        }
        "update_event" => {
            let mut ev: Event = arg(a, "event")?;
            sane_event(&ev)?;
            let (id, new) = (id()?, fresh(a, "newId")?);
            let (occ, scope) = occurrence(a)?;
            if db.has("events", &new)? {
                return Ok(None);
            }
            let changed_since = newer(db, format!("event:{id}"))?;
            let Some(series) = db.get_event(&id)? else {
                if changed_since {
                    return Ok(Some(format!("“{}” was deleted on the laptop after that, so it stays deleted.", short(&ev.title))));
                }
                touched.push(Touched::Calendar);
                if scope == Scope::This {
                    ev.recurrence = None;
                }
                ev.reminders.iter_mut().for_each(|r| r.id.clear());
                db.upsert(Event { id: new, parent_id: None, created_at: None, ..ev })?;
                return Ok(None);
            };
            let day = occ.unwrap_or(series.start);
            if changed_since && (events::whole(&series, day, scope) || !on_that_day(&series, day)) {
                return kept(&series.title);
            }
            touched.push(Touched::Calendar);
            for r in ev.reminders.iter_mut().filter(|r| !series.reminders.iter().any(|o| o.id == r.id)) {
                r.id.clear();
            }
            events::edit_as(db, &id, occ, scope, ev, new)?;
        }
        "delete_event" => {
            let id = id()?;
            let (occ, scope) = occurrence(a)?;
            let Some(series) = db.get_event(&id)? else { return Ok(None) };
            let day = occ.unwrap_or(series.start);
            let whole = events::whole(&series, day, scope);
            if whole && newer(db, format!("event:{id}"))? {
                return kept(&series.title);
            }
            if !whole && scope == Scope::This && !on_that_day(&series, day) {
                return Ok(None);
            }
            touched.push(Touched::Calendar);
            events::remove(db, &id, occ, scope)?;
        }

        // projects, checklists, products
        "project_add" => {
            let id = fresh(a, "id")?;
            if !db.has("projects", &id)? {
                touched.push(Touched::Board);
                projects::add_project_as(db, id, &text("name")?)?;
            }
        }
        "project_set_status" => {
            let (id, status) = (id()?, arg::<Option<String>>(a, "status")?);
            if !newer(db, format!("tag:{id}"))? {
                touched.push(Touched::Board);
                projects::set_status(db, &id, status.as_deref())?;
            }
        }
        "task_add" => {
            let id = fresh(a, "id")?;
            if !db.has("project_tasks", &id)? {
                touched.push(Touched::Board);
                projects::add_task_as(db, id, &list(db)?, &text("text")?)?;
            }
        }
        "task_set_done" => {
            let id = id()?;
            if !newer(db, format!("done:{id}"))? {
                touched.push(Touched::Board);
                db.task_set_done(&id, arg(a, "done")?)?;
            }
        }
        "task_set_text" => {
            let (id, words) = (id()?, text("text")?);
            if newer(db, format!("text:{id}"))? {
                return kept(&words);
            }
            touched.push(Touched::Board);
            if db.has("project_tasks", &id)? {
                projects::set_text(db, &id, &words)?;
            } else {
                projects::add_task_as(db, new_id(), &list(db)?, &words)?;
            }
        }
        "task_remove" => {
            let id = id()?;
            if !newer(db, format!("text:{id}"))? {
                touched.push(Touched::Board);
                db.task_remove(&id)?;
            }
        }
        "product_add" => {
            let id = fresh(a, "id")?;
            if !db.has("products", &id)? {
                touched.push(Touched::Board);
                projects::add_product_as(db, id, &text("name")?)?;
            }
        }
        "product_update" => {
            let id = id()?;
            if !newer(db, format!("tag:{id}"))? {
                touched.push(Touched::Board);
                projects::update_product(db, &id, &text("name")?, &text("status")?)?;
            }
        }
        "product_set_note" => {
            let (mut id, before, note) = (id()?, text("before")?, text("note")?);
            touched.push(Touched::Board);
            let here = match db.products()?.into_iter().find(|p| p.id == id) {
                Some(p) => p.note,
                None => {
                    let (name, status) = (text("name")?, text("status")?);
                    id = projects::add_product_as(db, new_id(), &name)?.id;
                    projects::update_product(db, &id, &name, &status)?;
                    before.clone()
                }
            };
            projects::set_product_note(db, &id, &join_notes(&before, &here, &note))?;
        }

        // yearly checklist: the rules of the year the change was made in
        "checklist_add" => {
            let id = fresh(a, "id")?;
            if !db.has("checklist_items", &id)? {
                touched.push(Touched::Checklist);
                checklist::add_as(db, id, arg(a, "year")?, &text("text")?, year_of(op.at))?;
            }
        }
        "checklist_set_done" => {
            let id = id()?;
            if db.has("checklist_items", &id)? && !newer(db, format!("done:{id}"))? {
                touched.push(Touched::Checklist);
                checklist::set_done(db, &id, arg(a, "done")?, year_of(op.at))?;
            }
        }
        "checklist_remove" => {
            touched.push(Touched::Checklist);
            checklist::remove(db, &id()?, year_of(op.at))?;
        }
        _ => return Err("The phone can't do that.".into()),
    }
    Ok(None)
}

fn on_that_day(series: &Event, day: NaiveDateTime) -> bool {
    let from = day.date().and_time(NaiveTime::MIN);
    recur::occurrence_starts(series, from, from + Duration::days(1)).iter().any(|s| s.date() == day.date())
}

fn year_of(at: i64) -> i32 {
    Local.timestamp_opt(at, 0).single().map_or_else(checklist::current_year, |d| d.year())
}

fn short(s: &str) -> String {
    let t: String = s.trim().chars().take(60).collect();
    if t.len() < s.trim().len() { format!("{t}…") } else { t }
}

/// What a note becomes if it was changed here meanwhile: both, never one over the other.
fn join_notes(before: &str, here: &str, phone: &str) -> String {
    if here == before || here == phone || here.trim().is_empty() {
        phone.into()
    } else {
        format!("{here}\n\nFrom the phone:\n{phone}")
    }
}

// ---------- the state of everything ----------

/// Changes whenever anything the phone shows does: data, settings, or the day.
fn revision(db: &Db, cfg: &Cfg, now: NaiveDateTime) -> Result<String, String> {
    static RUN: OnceLock<String> = OnceLock::new();
    Ok(format!("{}/{}/{}/{}", RUN.get_or_init(new_id), db.revision()?, now.date(), json!(cfg)))
}

/// The reminders to come, for the phone's own notifications.
fn upcoming(events: &[Event], cfg: &Cfg, now: NaiveDateTime) -> Vec<Value> {
    let default_time = recur::parse_hhmm(&cfg.default_reminder_time).unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap());
    let last = now + Duration::days(AHEAD_DAYS);
    let mut found = Vec::new();
    for ev in events.iter().filter(|e| !e.reminders.is_empty()) {
        let occs = recur::occurrence_starts(ev, now - Duration::days(1), last);
        for r in &ev.reminders {
            let one = [ev.start];
            for &occ in if r.at.is_some() { &one[..] } else { &occs[..] } {
                if let Some(fire) = recur::fire_time(r, ev.all_day, occ, default_time).filter(|f| *f > now && *f <= last) {
                    found.push((fire, occ, ev, &r.id));
                }
            }
        }
    }
    found.sort_by(|a, b| (a.0, a.1, &a.2.title, a.3).cmp(&(b.0, b.1, &b.2.title, b.3)));
    found.truncate(MOST_REMINDERS);
    let item = |(fire, occ, ev, id): (NaiveDateTime, NaiveDateTime, &Event, &String)| json!({"id": id, "fire": fire, "title": ev.title, "start": occ, "allDay": ev.all_day, "location": ev.location});
    found.into_iter().map(item).collect()
}

fn snapshot(db: &Db, cfg: &Cfg, now: NaiveDateTime) -> Result<Value, String> {
    let year = checklist::current_year();
    let mut lists = Map::new();
    let mut years = db.checklist_years()?;
    years.push(year);
    for y in years.into_iter().filter(|y| *y <= year) {
        lists.insert(y.to_string(), json!(db.checklist(y)?));
    }
    let events = db.all_events()?;
    Ok(json!({
        "prefs": cfg,
        "reminders": {"h24": cfg.time_24h, "list": upcoming(&events, cfg, now)},
        "events": events,
        "board": projects::board(db)?,
        "lists": lists,
    }))
}

/// One exchange. The phone sends `{rev, ops}` and gets
/// `{done: [ids of its changes that are dealt with], notes: [sentences], rev, snapshot}`;
/// no snapshot if it already has the newest. An error means nothing is crossed
/// off, and the phone keeps its changes.
pub fn sync(db: &mut Db, cfg: &Cfg, a: &Value) -> Result<(Value, Vec<Touched>), String> {
    let empty = vec![];
    let now = crate::db::now();
    let clock = Local::now().timestamp();
    let (mut touched, mut done, mut notes) = (vec![], vec![], vec![]);
    for raw in a.get("ops").and_then(Value::as_array).unwrap_or(&empty) {
        let Some(id) = raw.get("op").and_then(Value::as_str).filter(|s| s.len() <= 64) else { continue };
        let note = match db.phone_op(id)? {
            Some(said) => said,
            None => {
                let mark = db.touch_mark()?;
                let mut at = clock;
                let said = match serde_json::from_value::<Op>(raw.clone()) {
                    Ok(mut op) => {
                        // A phone whose clock runs ahead doesn't get to be "newer" for ever.
                        op.at = op.at.clamp(0, clock);
                        at = op.at;
                        apply(db, &op, &mut touched).unwrap_or_else(|e| Some(format!("This couldn't be saved: “{}”. {e}", words(&op.args))))
                    }
                    Err(_) => Some("A change from the phone couldn't be read.".into()),
                };
                db.touch_restamp(mark, at)?;
                db.phone_op_done(id, clock, said.as_deref())?;
                said
            }
        };
        done.push(id.to_string());
        notes.extend(note);
    }
    touched.dedup();
    let rev = revision(db, cfg, now)?;
    let news = a.get("rev").and_then(Value::as_str) != Some(rev.as_str());
    let snap = if news { snapshot(db, cfg, now)? } else { Value::Null };
    Ok((json!({"done": done, "notes": notes, "rev": rev, "snapshot": snap}), touched))
}

/// What the owner wrote in a change that was refused, so it can be typed again.
fn words(a: &Value) -> String {
    let w = ["note", "text", "name"].iter().find_map(|k| a.get(*k)).or_else(|| a.get("event").and_then(|e| e.get("title")));
    w.and_then(Value::as_str).unwrap_or("a change").chars().take(300).collect()
}

#[cfg(test)]
#[path = "phone_sync_tests.rs"]
mod tests;
