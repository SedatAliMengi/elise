//! Calendar operations shared by the UI and the command engine.

use chrono::{Duration, NaiveDateTime};
use serde::Deserialize;

use crate::db::{Db, DbResult};
use crate::model::{Change, Event, Occurrence};
use crate::recur;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    This,
    Following,
    #[default]
    All,
}

pub fn list_occurrences(db: &Db, from: NaiveDateTime, to: NaiveDateTime) -> DbResult<Vec<Occurrence>> {
    let mut out = Vec::new();
    for ev in db.events_in_range(from, to)? {
        let dur = recur::duration(&ev);
        for s in recur::occurrence_starts(&ev, from, to) {
            out.push(Occurrence { event: ev.clone(), start: s, end: s + dur });
        }
    }
    out.sort_by(|a, b| (!a.event.all_day, a.start).cmp(&(!b.event.all_day, b.start)));
    Ok(out)
}

fn load(db: &Db, id: &str) -> DbResult<Event> {
    db.get_event(id)?.ok_or_else(|| "That event no longer exists.".to_string())
}

/// Number of occurrences strictly before `date` (for splitting counted series).
fn count_before(ev: &Event, before: NaiveDateTime) -> u32 {
    let mut probe = ev.clone();
    probe.exdates.clear();
    recur::occurrence_starts(&probe, ev.start - Duration::days(1), before).len() as u32
}

/// Create a brand-new event.
pub fn create(db: &mut Db, mut ev: Event) -> DbResult<(Event, Vec<Change>)> {
    ev.id.clear();
    let (saved, c) = db.upsert(ev)?;
    Ok((saved, vec![c]))
}

/// Does this change concern the event as a whole, not a part of a series? "This and
/// following" from the first occurrence on does: cutting there would leave an empty series.
pub fn whole(series: &Event, occ: NaiveDateTime, scope: Scope) -> bool {
    series.recurrence.is_none() || scope == Scope::All || (scope == Scope::Following && count_before(series, occ) == 0)
}

/// Edit an event. `edited.start/end` describe the edited *occurrence*;
/// `occ_start` is the original start of that occurrence (None = the series start).
pub fn edit(db: &mut Db, id: &str, occ_start: Option<NaiveDateTime>, scope: Scope, edited: Event) -> DbResult<(Event, Vec<Change>)> {
    edit_as(db, id, occ_start, scope, edited, String::new())
}

/// The same; an occurrence split off a series gets `new_id` (empty: a fresh one).
pub fn edit_as(db: &mut Db, id: &str, occ_start: Option<NaiveDateTime>, scope: Scope, mut edited: Event, new_id: String) -> DbResult<(Event, Vec<Change>)> {
    let series = load(db, id)?;
    let occ_start = occ_start.unwrap_or(series.start);
    let is_series = series.recurrence.is_some();
    let len = edited.end.map(|e| e - edited.start);

    if whole(&series, occ_start, scope) {
        let mut next = edited.clone();
        next.id = series.id.clone();
        next.parent_id = series.parent_id.clone();
        next.created_at = series.created_at;
        if is_series {
            let delta = edited.start - occ_start;
            next.start = series.start + delta;
            next.end = len.map(|l| next.start + l);
            if next.recurrence.is_some() {
                next.exdates = series.exdates.clone();
            }
        }
        let (saved, c) = db.upsert(next)?;
        return Ok((saved, vec![c]));
    }

    let mut changes = Vec::new();
    let mut old = series.clone();
    match scope {
        Scope::This => {
            old.exdates.push(occ_start.date());
            edited.recurrence = None;
            edited.parent_id = Some(series.id.clone());
        }
        Scope::Following => {
            let rec = old.recurrence.as_mut().unwrap();
            let split = occ_start.date() - Duration::days(1);
            if let Some(c) = rec.count {
                let n = count_before(&series, occ_start);
                rec.count = Some(n);
                if let Some(r) = edited.recurrence.as_mut() {
                    r.count = Some(c.saturating_sub(n).max(1));
                }
            } else {
                rec.until = Some(rec.until.map_or(split, |u| u.min(split)));
            }
            edited.exdates = series.exdates.iter().copied().filter(|d| *d >= edited.start.date()).collect();
            edited.parent_id = None;
        }
        Scope::All => unreachable!(),
    }
    changes.push(db.upsert(old)?.1);
    // A new event of its own, with reminders of its own: the series keeps the
    // old ones. (With the old ids the save failed after the occurrence had
    // already been taken out of the series.)
    edited.id = new_id;
    for r in edited.reminders.iter_mut() {
        r.id.clear();
    }
    let (saved, c) = db.upsert(edited)?;
    changes.push(c);
    Ok((saved, changes))
}

/// Delete an event, one occurrence, or this-and-following.
pub fn remove(db: &mut Db, id: &str, occ_start: Option<NaiveDateTime>, scope: Scope) -> DbResult<Vec<Change>> {
    let series = load(db, id)?;
    let occ = occ_start.unwrap_or(series.start);
    if whole(&series, occ, scope) {
        return Ok(db.delete(id)?.into_iter().collect());
    }
    let mut next = series.clone();
    match scope {
        Scope::This => next.exdates.push(occ.date()),
        Scope::Following => {
            let rec = next.recurrence.as_mut().unwrap();
            if rec.count.is_some() {
                rec.count = Some(count_before(&series, occ));
            } else {
                let split = occ.date() - Duration::days(1);
                rec.until = Some(rec.until.map_or(split, |u| u.min(split)));
            }
        }
        Scope::All => unreachable!(),
    }
    Ok(vec![db.upsert(next)?.1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn weekly() -> Event {
        serde_json::from_value(serde_json::json!({
            "title": "Gym",
            "start": "2026-10-05T18:00:00",
            "end": "2026-10-05T19:00:00",
            "recurrence": {"freq": "weekly"}
        }))
        .unwrap()
    }

    #[test]
    fn splitting_a_series_that_has_reminders() {
        use crate::model::Reminder;
        for scope in [Scope::This, Scope::Following] {
            let mut db = Db::memory().unwrap();
            let ev: Event = serde_json::from_value(serde_json::json!({
                "title": "Gym", "start": "2031-05-05T18:00:00", "end": "2031-05-05T19:00:00",
                "recurrence": {"freq": "weekly"}, "reminders": [{"offsetMin": 30}]
            }))
            .unwrap();
            let series = create(&mut db, ev).unwrap().0;
            let occ = series.start + Duration::days(14);
            let moved = Event { start: occ + Duration::hours(2), end: Some(occ + Duration::hours(3)), ..series.clone() };
            let (one, changes) = edit(&mut db, &series.id, Some(occ), scope, moved).unwrap();
            let old = db.get_event(&series.id).unwrap().unwrap();
            let offsets = |e: &Event| e.reminders.iter().map(|r: &Reminder| r.offset_min).collect::<Vec<_>>();
            assert_eq!((offsets(&old), offsets(&one)), (vec![Some(30)], vec![Some(30)]));
            assert_ne!(old.reminders[0].id, one.reminders[0].id);
            let (a, b) = (series.start, series.start + Duration::days(28));
            assert_eq!(list_occurrences(&db, a, b).unwrap().len(), 4, "no evening went missing");
            db.revert(&changes).unwrap();
            assert_eq!(db.all_events().unwrap().len(), 1);
        }
    }

    #[test]
    fn edit_this_occurrence_splits_out() {
        let mut db = Db::memory().unwrap();
        let (s, _) = create(&mut db, weekly()).unwrap();
        let mut e = s.clone();
        e.start = dt("2026-10-13 20:00");
        e.end = Some(dt("2026-10-13 21:00"));
        let (single, ch) = edit(&mut db, &s.id, Some(dt("2026-10-12 18:00")), Scope::This, e).unwrap();
        assert_eq!(ch.len(), 2);
        assert!(single.recurrence.is_none());
        let occ = list_occurrences(&db, dt("2026-10-12 00:00"), dt("2026-10-19 00:00")).unwrap();
        assert_eq!(occ.len(), 1);
        assert_eq!(occ[0].start, dt("2026-10-13 20:00"));
    }

    #[test]
    fn move_all_shifts_series() {
        let mut db = Db::memory().unwrap();
        let (s, _) = create(&mut db, weekly()).unwrap();
        let mut e = s.clone();
        e.start = dt("2026-10-12 19:00"); // second occurrence, one hour later
        e.end = Some(dt("2026-10-12 20:00"));
        let (saved, _) = edit(&mut db, &s.id, Some(dt("2026-10-12 18:00")), Scope::All, e).unwrap();
        assert_eq!(saved.start, dt("2026-10-05 19:00"));
    }

    #[test]
    fn cutting_at_the_first_occurrence_leaves_no_empty_series() {
        // Starts on a Monday, but only repeats on Wednesdays: the 7th is the first.
        for rec in [serde_json::json!({"freq": "weekly", "byWeekday": [2], "count": 4}), serde_json::json!({"freq": "weekly", "byWeekday": [2]})] {
            let mut db = Db::memory().unwrap();
            let (s, _) = create(&mut db, Event { recurrence: serde_json::from_value(rec).unwrap(), ..weekly() }).unwrap();
            remove(&mut db, &s.id, Some(dt("2026-10-07 18:00")), Scope::Following).unwrap();
            assert!(db.all_events().unwrap().is_empty());
        }
    }

    #[test]
    fn delete_following() {
        let mut db = Db::memory().unwrap();
        let (s, _) = create(&mut db, weekly()).unwrap();
        remove(&mut db, &s.id, Some(dt("2026-10-19 18:00")), Scope::Following).unwrap();
        let occ = list_occurrences(&db, dt("2026-10-01 00:00"), dt("2027-01-01 00:00")).unwrap();
        assert_eq!(occ.len(), 2);
    }
}

#[cfg(test)]
mod dump {
    /// Diagnostic: `ELISE_DB=path cargo test dump_occurrences -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dump_occurrences() {
        let path = std::env::var("ELISE_DB").expect("ELISE_DB");
        let db = crate::db::Db::open(std::path::Path::new(&path)).unwrap();
        let p = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        for (a, b) in [("2026-09-28 00:00", "2026-11-09 00:00"), ("2026-10-01 00:00", "2026-10-02 00:00"), ("2026-01-01 00:00", "2027-01-01 00:00")] {
            let occ = super::list_occurrences(&db, p(a), p(b)).unwrap();
            println!("RANGE {a} {b} {}", serde_json::to_string(&occ).unwrap());
        }
    }
}
