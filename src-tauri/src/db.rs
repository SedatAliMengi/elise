//! SQLite storage. Events keep recurrence/exdates as JSON columns; reminders
//! live in their own table. The whole API works on full `Event` values.

use std::path::Path;

use chrono::{Local, NaiveDateTime};
use rusqlite::{params, Connection, OptionalExtension};

use crate::checklist::ChecklistItem;
use crate::model::{Change, Event, Reminder};
use crate::projects::{Entry, Product, Project, ProjectGroup, ProjectTask};

pub type DbResult<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

pub fn now() -> NaiveDateTime {
    // Second precision keeps stored values tidy.
    let n = Local::now().naive_local();
    n - chrono::Duration::nanoseconds(n.and_utc().timestamp_subsec_nanos() as i64)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> DbResult<Self> {
        let conn = Connection::open(path).map_err(e)?;
        Self::init(conn)
    }

    /// Goes up with every change made through this connection (the phone asks
    /// for it to know when to reload).
    pub fn revision(&self) -> DbResult<i64> {
        self.conn.query_row("SELECT total_changes()", [], |r| r.get(0)).map_err(e)
    }

    #[cfg(test)]
    pub fn memory() -> DbResult<Self> {
        Self::init(Connection::open_in_memory().map_err(e)?)
    }

    fn init(conn: Connection) -> DbResult<Self> {
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS events (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                start TEXT NOT NULL,
                end TEXT,
                all_day INTEGER NOT NULL DEFAULT 0,
                location TEXT,
                notes TEXT,
                color TEXT,
                recurrence TEXT,
                exdates TEXT NOT NULL DEFAULT '[]',
                parent_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS events_start ON events(start);
            CREATE TABLE IF NOT EXISTS reminders (
                id TEXT PRIMARY KEY,
                event_id TEXT NOT NULL REFERENCES events(id) ON DELETE CASCADE,
                offset_min INTEGER,
                at_time TEXT,
                at TEXT,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS reminders_event ON reminders(event_id);
            CREATE TABLE IF NOT EXISTS reminder_log (
                reminder_id TEXT NOT NULL,
                occ_key TEXT NOT NULL,
                status TEXT NOT NULL,
                snooze_until TEXT,
                PRIMARY KEY (reminder_id, occ_key)
            );
            CREATE TABLE IF NOT EXISTS command_history (
                id TEXT PRIMARY KEY,
                text TEXT NOT NULL,
                created_at TEXT NOT NULL,
                changes TEXT NOT NULL,
                undone INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS checklist_items (
                id TEXT PRIMARY KEY,
                year INTEGER NOT NULL,
                text TEXT NOT NULL,
                done INTEGER NOT NULL DEFAULT 0,
                position INTEGER NOT NULL,
                created_at TEXT NOT NULL,
                done_at TEXT
            );
            CREATE INDEX IF NOT EXISTS checklist_year ON checklist_items(year, position);
            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                color TEXT NOT NULL,
                position INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS project_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                color TEXT NOT NULL,
                folded INTEGER NOT NULL DEFAULT 0,
                col INTEGER,
                position INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS products (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                status TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                position INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS project_tasks (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                text TEXT NOT NULL,
                done INTEGER NOT NULL DEFAULT 0,
                position INTEGER NOT NULL,
                created_at TEXT NOT NULL,
                done_at TEXT
            );
            CREATE INDEX IF NOT EXISTS project_tasks_list ON project_tasks(project_id, position);
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            -- When something last changed (UTC seconds), so that a change waiting on
            -- the phone doesn't overwrite a newer one made here (phone_sync.rs).
            CREATE TABLE IF NOT EXISTS touched (
                n INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL UNIQUE,
                at INTEGER NOT NULL
            );
            -- The phone's changes already made here: one sent twice counts once.
            CREATE TABLE IF NOT EXISTS phone_ops (
                op TEXT PRIMARY KEY,
                at INTEGER NOT NULL,
                note TEXT
            );
            CREATE TRIGGER IF NOT EXISTS touch_event_new AFTER INSERT ON events BEGIN
                DELETE FROM touched WHERE key = 'event:' || new.id;
                INSERT INTO touched (key, at) VALUES ('event:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_event AFTER UPDATE ON events BEGIN
                DELETE FROM touched WHERE key = 'event:' || new.id;
                INSERT INTO touched (key, at) VALUES ('event:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_event_gone AFTER DELETE ON events BEGIN
                DELETE FROM touched WHERE key = 'event:' || old.id;
                INSERT INTO touched (key, at) VALUES ('event:' || old.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_task_text AFTER UPDATE OF text ON project_tasks WHEN new.text IS NOT old.text BEGIN
                DELETE FROM touched WHERE key = 'text:' || new.id;
                INSERT INTO touched (key, at) VALUES ('text:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_task_done AFTER UPDATE OF done ON project_tasks WHEN new.done IS NOT old.done BEGIN
                DELETE FROM touched WHERE key = 'done:' || new.id;
                INSERT INTO touched (key, at) VALUES ('done:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_task_gone AFTER DELETE ON project_tasks BEGIN
                DELETE FROM touched WHERE key = 'text:' || old.id;
                INSERT INTO touched (key, at) VALUES ('text:' || old.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_year_done AFTER UPDATE OF done ON checklist_items WHEN new.done IS NOT old.done BEGIN
                DELETE FROM touched WHERE key = 'done:' || new.id;
                INSERT INTO touched (key, at) VALUES ('done:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_project_tag AFTER UPDATE OF status ON projects WHEN new.status IS NOT old.status BEGIN
                DELETE FROM touched WHERE key = 'tag:' || new.id;
                INSERT INTO touched (key, at) VALUES ('tag:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            CREATE TRIGGER IF NOT EXISTS touch_product AFTER UPDATE OF name, status ON products WHEN new.name IS NOT old.name OR new.status IS NOT old.status BEGIN
                DELETE FROM touched WHERE key = 'tag:' || new.id;
                INSERT INTO touched (key, at) VALUES ('tag:' || new.id, CAST(strftime('%s','now') AS INTEGER));
            END;
            "#,
        )
        .map_err(e)?;
        // Added after the first Projects build: older databases lack the column.
        let has_status = conn.prepare("SELECT status FROM projects LIMIT 0").is_ok();
        if !has_status {
            conn.execute("ALTER TABLE projects ADD COLUMN status TEXT", []).map_err(e)?;
        }
        // Added with moving and grouping (2026-12-23).
        if conn.prepare("SELECT group_id FROM projects LIMIT 0").is_err() {
            conn.execute("ALTER TABLE projects ADD COLUMN group_id TEXT", []).map_err(e)?;
        }
        if conn.prepare("SELECT col FROM projects LIMIT 0").is_err() {
            conn.execute("ALTER TABLE projects ADD COLUMN col INTEGER", []).map_err(e)?;
        }
        Ok(Self { conn })
    }

    fn row_to_event(row: &rusqlite::Row) -> rusqlite::Result<Event> {
        let rec: Option<String> = row.get("recurrence")?;
        let ex: String = row.get("exdates")?;
        Ok(Event {
            id: row.get("id")?,
            title: row.get("title")?,
            start: row.get("start")?,
            end: row.get("end")?,
            all_day: row.get::<_, i64>("all_day")? != 0,
            location: row.get("location")?,
            notes: row.get("notes")?,
            color: row.get("color")?,
            recurrence: rec.and_then(|s| serde_json::from_str(&s).ok()),
            exdates: serde_json::from_str(&ex).unwrap_or_default(),
            parent_id: row.get("parent_id")?,
            reminders: vec![],
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }

    fn attach_reminders(&self, events: &mut [Event]) -> DbResult<()> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, offset_min, at_time, at, created_at FROM reminders WHERE event_id = ?1 ORDER BY offset_min DESC, at")
            .map_err(e)?;
        for ev in events.iter_mut() {
            ev.reminders = stmt
                .query_map([&ev.id], |r| {
                    Ok(Reminder {
                        id: r.get(0)?,
                        offset_min: r.get(1)?,
                        at_time: r.get(2)?,
                        at: r.get(3)?,
                        created_at: r.get(4)?,
                    })
                })
                .map_err(e)?
                .collect::<Result<_, _>>()
                .map_err(e)?;
        }
        Ok(())
    }

    fn query_events(&self, sql: &str, p: impl rusqlite::Params) -> DbResult<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(sql).map_err(e)?;
        let mut v: Vec<Event> = stmt
            .query_map(p, Self::row_to_event)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        self.attach_reminders(&mut v)?;
        Ok(v)
    }

    pub fn get_event(&self, id: &str) -> DbResult<Option<Event>> {
        Ok(self.query_events("SELECT * FROM events WHERE id = ?1", [id])?.pop())
    }

    /// Every event (series, one-offs and changed occurrences), oldest first.
    pub fn all_events(&self) -> DbResult<Vec<Event>> {
        self.query_events("SELECT * FROM events ORDER BY start", [])
    }

    /// Events that may have an occurrence overlapping `[from, to)`.
    pub fn events_in_range(&self, from: NaiveDateTime, to: NaiveDateTime) -> DbResult<Vec<Event>> {
        // Non-recurring: overlap check with a 1-day slack for all-day events.
        let slack = from - chrono::Duration::days(1);
        self.query_events(
            "SELECT * FROM events WHERE recurrence IS NOT NULL
               OR (start < ?2 AND COALESCE(end, start) >= ?1)
             ORDER BY start",
            params![slack, to],
        )
    }

    pub fn events_with_reminders(&self) -> DbResult<Vec<Event>> {
        self.query_events(
            "SELECT * FROM events WHERE id IN (SELECT DISTINCT event_id FROM reminders)",
            [],
        )
    }

    pub fn search(&self, q: &str, limit: i64) -> DbResult<Vec<Event>> {
        let like = format!("%{}%", q.trim().replace('%', "").replace('_', ""));
        self.query_events(
            "SELECT * FROM events WHERE title LIKE ?1 OR notes LIKE ?1 OR location LIKE ?1
             ORDER BY start DESC LIMIT ?2",
            params![like, limit],
        )
    }

    /// Insert or replace an event (and its reminders). Returns the stored event
    /// plus a before/after change record.
    pub fn upsert(&mut self, mut ev: Event) -> DbResult<(Event, Change)> {
        let before = if ev.id.is_empty() { None } else { self.get_event(&ev.id)? };
        let n = now();
        if ev.id.is_empty() {
            ev.id = uuid::Uuid::new_v4().to_string();
        }
        ev.title = ev.title.trim().to_string();
        if ev.title.is_empty() {
            ev.title = "Untitled".into();
        }
        if let Some(end) = ev.end {
            if end < ev.start {
                ev.end = None;
            }
        }
        ev.created_at = before.as_ref().and_then(|b| b.created_at).or(ev.created_at).or(Some(n));
        ev.updated_at = Some(n);
        for r in ev.reminders.iter_mut() {
            if r.id.is_empty() {
                r.id = uuid::Uuid::new_v4().to_string();
            }
            // Keep the original creation time of unchanged reminders so the
            // scheduler doesn't treat an edit as a brand-new reminder.
            let same = before.as_ref().and_then(|b| {
                b.reminders.iter().find(|o| {
                    o.id == r.id && o.offset_min == r.offset_min && o.at_time == r.at_time && o.at == r.at
                })
            });
            r.created_at = same.and_then(|o| o.created_at).or(Some(n));
        }

        let tx = self.conn.transaction().map_err(e)?;
        tx.execute(
            "INSERT OR REPLACE INTO events
              (id, title, start, end, all_day, location, notes, color, recurrence, exdates, parent_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                ev.id,
                ev.title,
                ev.start,
                ev.end,
                ev.all_day as i64,
                ev.location,
                ev.notes,
                ev.color,
                ev.recurrence.as_ref().map(|r| serde_json::to_string(r).unwrap()),
                serde_json::to_string(&ev.exdates).unwrap(),
                ev.parent_id,
                ev.created_at,
                ev.updated_at,
            ],
        )
        .map_err(e)?;
        // INSERT OR REPLACE deletes the old row, cascading its reminders.
        tx.execute("DELETE FROM reminders WHERE event_id = ?1", [&ev.id]).map_err(e)?;
        for r in &ev.reminders {
            tx.execute(
                "INSERT INTO reminders (id, event_id, offset_min, at_time, at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![r.id, ev.id, r.offset_min, r.at_time, r.at, r.created_at],
            )
            .map_err(e)?;
        }
        tx.commit().map_err(e)?;
        let change = Change { before, after: Some(ev.clone()) };
        Ok((ev, change))
    }

    pub fn delete(&mut self, id: &str) -> DbResult<Option<Change>> {
        let Some(before) = self.get_event(id)? else { return Ok(None) };
        self.conn.execute("DELETE FROM events WHERE id = ?1", [id]).map_err(e)?;
        Ok(Some(Change { before: Some(before), after: None }))
    }

    /// Revert a list of changes (newest first).
    pub fn revert(&mut self, changes: &[Change]) -> DbResult<()> {
        for c in changes.iter().rev() {
            match (&c.before, &c.after) {
                (None, Some(after)) => {
                    self.delete(&after.id)?;
                }
                (Some(before), _) => {
                    self.upsert(before.clone())?;
                }
                (None, None) => {}
            }
        }
        Ok(())
    }

    // ----- reminder log -----

    pub fn log_status(&self, reminder_id: &str, occ_key: &str) -> DbResult<Option<(String, Option<NaiveDateTime>)>> {
        self.conn
            .query_row(
                "SELECT status, snooze_until FROM reminder_log WHERE reminder_id = ?1 AND occ_key = ?2",
                [reminder_id, occ_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(e)
    }

    pub fn set_log(&self, reminder_id: &str, occ_key: &str, status: &str, snooze_until: Option<NaiveDateTime>) -> DbResult<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO reminder_log (reminder_id, occ_key, status, snooze_until) VALUES (?1, ?2, ?3, ?4)",
                params![reminder_id, occ_key, status, snooze_until],
            )
            .map(|_| ())
            .map_err(e)
    }

    pub fn snoozed(&self) -> DbResult<Vec<(String, String, NaiveDateTime)>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT reminder_id, occ_key, snooze_until FROM reminder_log WHERE status = 'snoozed' AND snooze_until IS NOT NULL")
            .map_err(e)?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    // ----- command history -----

    pub fn record_command(&self, text: &str, changes: &[Change]) -> DbResult<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.conn
            .execute(
                "INSERT INTO command_history (id, text, created_at, changes) VALUES (?1, ?2, ?3, ?4)",
                params![id, text, now(), serde_json::to_string(changes).map_err(e)?],
            )
            .map_err(e)?;
        Ok(id)
    }

    pub fn last_undoable_command(&self) -> DbResult<Option<(String, String)>> {
        self.conn
            .query_row(
                // created_at has whole seconds; rowid breaks ties, so several
                // changes within one second (the connector) undo in the right order.
                "SELECT id, text FROM command_history WHERE undone = 0 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(e)
    }

    pub fn undo_command(&mut self, id: &str) -> DbResult<()> {
        let (changes, undone): (String, i64) = self
            .conn
            .query_row("SELECT changes, undone FROM command_history WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?;
        if undone != 0 {
            return Err("That command was already undone.".into());
        }
        let changes: Vec<Change> = serde_json::from_str(&changes).map_err(e)?;
        self.revert(&changes)?;
        self.conn.execute("UPDATE command_history SET undone = 1 WHERE id = ?1", [id]).map_err(e)?;
        Ok(())
    }

    // ---------- yearly checklist ----------

    pub fn checklist(&self, year: i32) -> DbResult<Vec<ChecklistItem>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, year, text, done, done_at FROM checklist_items WHERE year = ?1 ORDER BY position, created_at")
            .map_err(e)?;
        let rows = stmt
            .query_map([year], |r| {
                Ok(ChecklistItem {
                    id: r.get(0)?,
                    year: r.get(1)?,
                    text: r.get(2)?,
                    done: r.get::<_, i64>(3)? != 0,
                    done_at: r.get(4)?,
                })
            })
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    pub fn checklist_item(&self, id: &str) -> DbResult<Option<ChecklistItem>> {
        let year: Option<i32> = self
            .conn
            .query_row("SELECT year FROM checklist_items WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(e)?;
        Ok(match year {
            Some(y) => self.checklist(y)?.into_iter().find(|i| i.id == id),
            None => None,
        })
    }

    pub fn checklist_add(&self, id: String, year: i32, text: &str) -> DbResult<ChecklistItem> {
        self.conn
            .execute(
                "INSERT INTO checklist_items (id, year, text, done, position, created_at)
                 VALUES (?1, ?2, ?3, 0, (SELECT COALESCE(MAX(position), 0) + 1 FROM checklist_items WHERE year = ?2), ?4)",
                params![id, year, text, now()],
            )
            .map_err(e)?;
        Ok(ChecklistItem { id, year, text: text.to_string(), done: false, done_at: None })
    }

    pub fn checklist_set_done(&self, id: &str, done: bool) -> DbResult<()> {
        let at = if done { Some(now()) } else { None };
        self.conn
            .execute("UPDATE checklist_items SET done = ?2, done_at = ?3 WHERE id = ?1", params![id, done as i64, at])
            .map_err(e)?;
        Ok(())
    }

    pub fn checklist_remove(&self, id: &str) -> DbResult<()> {
        self.conn.execute("DELETE FROM checklist_items WHERE id = ?1", [id]).map_err(e)?;
        Ok(())
    }

    /// Years that have at least one item, newest first.
    pub fn checklist_years(&self) -> DbResult<Vec<i32>> {
        let mut stmt = self.conn.prepare_cached("SELECT DISTINCT year FROM checklist_items ORDER BY year DESC").map_err(e)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    // ---------- projects and their task lists ----------

    /// The tasks of one list: a project's id, or Elise's own list.
    pub fn project_tasks(&self, list: &str) -> DbResult<Vec<ProjectTask>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, project_id, text, done FROM project_tasks WHERE project_id = ?1 ORDER BY position, created_at")
            .map_err(e)?;
        let rows = stmt
            .query_map([list], |r| Ok(ProjectTask { id: r.get(0)?, project_id: r.get(1)?, text: r.get(2)?, done: r.get::<_, i64>(3)? != 0 }))
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    pub fn projects(&self) -> DbResult<Vec<Project>> {
        let mut projects: Vec<Project> = {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT id, name, color, status, group_id, col, position FROM projects ORDER BY position, created_at")
                .map_err(e)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(Project {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        color: r.get(2)?,
                        status: r.get(3)?,
                        group_id: r.get(4)?,
                        col: r.get(5)?,
                        position: r.get(6)?,
                        tasks: Vec::new(),
                    })
                })
                .map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        for p in &mut projects {
            p.tasks = self.project_tasks(&p.id)?;
        }
        Ok(projects)
    }

    pub fn project_groups(&self) -> DbResult<Vec<ProjectGroup>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, name, color, folded, col, position FROM project_groups ORDER BY position, created_at")
            .map_err(e)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProjectGroup { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, folded: r.get::<_, i64>(3)? != 0, col: r.get(4)?, position: r.get(5)? })
            })
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    /// The next free place at the end, shared by projects and groups.
    fn next_position(&self) -> DbResult<i64> {
        self.conn
            .query_row(
                "SELECT MAX(COALESCE((SELECT MAX(position) FROM projects), 0), COALESCE((SELECT MAX(position) FROM project_groups), 0)) + 1",
                [],
                |r| r.get(0),
            )
            .map_err(e)
    }

    pub fn project_group_add(&self, name: &str, color: &str) -> DbResult<ProjectGroup> {
        let id = uuid::Uuid::new_v4().to_string();
        let position = self.next_position()?;
        self.conn
            .execute(
                "INSERT INTO project_groups (id, name, color, position, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, color, position, now()],
            )
            .map_err(e)?;
        Ok(ProjectGroup { id, name: name.to_string(), color: color.to_string(), folded: false, col: None, position })
    }

    pub fn project_group_update(&self, id: &str, name: &str, color: &str, folded: bool) -> DbResult<()> {
        self.conn
            .execute("UPDATE project_groups SET name = ?2, color = ?3, folded = ?4 WHERE id = ?1", params![id, name, color, folded as i64])
            .map_err(e)?;
        Ok(())
    }

    /// Dissolve a group. Its projects (and their tasks) stay, in the group's place.
    pub fn project_group_remove(&self, id: &str) -> DbResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(e)?;
        tx.execute(
            "UPDATE projects SET group_id = NULL, col = (SELECT col FROM project_groups WHERE id = ?1) WHERE group_id = ?1",
            [id],
        )
        .map_err(e)?;
        tx.execute("DELETE FROM project_groups WHERE id = ?1", [id]).map_err(e)?;
        tx.commit().map_err(e)
    }

    /// Save where everything stands: per column, top to bottom. Positions count
    /// on across the columns, a group's projects right after the group. Unknown
    /// ids are ignored; anything not mentioned stays as it was.
    pub fn projects_arrange(&self, columns: &[Vec<Entry>]) -> DbResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(e)?;
        let mut pos = 0i64;
        for (col, entries) in columns.iter().enumerate() {
            for en in entries {
                pos += 1;
                if !en.group {
                    tx.execute("UPDATE projects SET col = ?2, position = ?3, group_id = NULL WHERE id = ?1", params![en.id, col as i64, pos]).map_err(e)?;
                    continue;
                }
                let known = tx.execute("UPDATE project_groups SET col = ?2, position = ?3 WHERE id = ?1", params![en.id, col as i64, pos]).map_err(e)?;
                if known == 0 {
                    continue;
                }
                for id in &en.items {
                    pos += 1;
                    tx.execute("UPDATE projects SET col = NULL, position = ?3, group_id = ?2 WHERE id = ?1", params![id, en.id, pos]).map_err(e)?;
                }
            }
        }
        tx.commit().map_err(e)
    }

    pub fn project_exists(&self, id: &str) -> DbResult<bool> {
        self.conn.query_row("SELECT 1 FROM projects WHERE id = ?1", [id], |_| Ok(())).optional().map(|r| r.is_some()).map_err(e)
    }

    pub fn project_count(&self) -> DbResult<usize> {
        self.conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get::<_, i64>(0)).map(|n| n as usize).map_err(e)
    }

    pub fn project_add(&self, id: String, name: &str, color: &str) -> DbResult<Project> {
        let position = self.next_position()?;
        self.conn
            .execute(
                "INSERT INTO projects (id, name, color, position, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, color, position, now()],
            )
            .map_err(e)?;
        Ok(Project { id, name: name.to_string(), color: color.to_string(), status: None, group_id: None, col: None, position, tasks: Vec::new() })
    }

    pub fn project_update(&self, id: &str, name: &str, color: &str) -> DbResult<()> {
        self.conn.execute("UPDATE projects SET name = ?2, color = ?3 WHERE id = ?1", params![id, name, color]).map_err(e)?;
        Ok(())
    }

    pub fn project_set_status(&self, id: &str, status: Option<&str>) -> DbResult<()> {
        self.conn.execute("UPDATE projects SET status = ?2 WHERE id = ?1", params![id, status]).map_err(e)?;
        Ok(())
    }

    /// Remove a project and its tasks.
    pub fn project_remove(&self, id: &str) -> DbResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(e)?;
        tx.execute("DELETE FROM project_tasks WHERE project_id = ?1", [id]).map_err(e)?;
        tx.execute("DELETE FROM projects WHERE id = ?1", [id]).map_err(e)?;
        tx.commit().map_err(e)
    }

    // ---------- products ----------

    pub fn products(&self) -> DbResult<Vec<Product>> {
        let mut stmt = self.conn.prepare_cached("SELECT id, name, status, note FROM products ORDER BY position, created_at").map_err(e)?;
        let rows = stmt
            .query_map([], |r| Ok(Product { id: r.get(0)?, name: r.get(1)?, status: r.get(2)?, note: r.get(3)? }))
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    pub fn product_add(&self, id: String, name: &str, status: &str) -> DbResult<Product> {
        self.conn
            .execute(
                "INSERT INTO products (id, name, status, position, created_at)
                 VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(position), 0) + 1 FROM products), ?4)",
                params![id, name, status, now()],
            )
            .map_err(e)?;
        Ok(Product { id, name: name.to_string(), status: status.to_string(), note: String::new() })
    }

    pub fn product_update(&self, id: &str, name: &str, status: &str) -> DbResult<()> {
        self.conn.execute("UPDATE products SET name = ?2, status = ?3 WHERE id = ?1", params![id, name, status]).map_err(e)?;
        Ok(())
    }

    pub fn product_set_note(&self, id: &str, note: &str) -> DbResult<()> {
        self.conn.execute("UPDATE products SET note = ?2 WHERE id = ?1", params![id, note]).map_err(e)?;
        Ok(())
    }

    pub fn product_remove(&self, id: &str) -> DbResult<()> {
        self.conn.execute("DELETE FROM products WHERE id = ?1", [id]).map_err(e)?;
        Ok(())
    }

    /// Ids that don't exist are ignored; products not mentioned come after the others.
    pub fn products_reorder(&self, ids: &[String]) -> DbResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(e)?;
        tx.execute("UPDATE products SET position = position + ?1", params![ids.len() as i64 + 1]).map_err(e)?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute("UPDATE products SET position = ?2 WHERE id = ?1", params![id, i as i64 + 1]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn task_add(&self, id: String, list: &str, text: &str) -> DbResult<ProjectTask> {
        self.conn
            .execute(
                "INSERT INTO project_tasks (id, project_id, text, done, position, created_at)
                 VALUES (?1, ?2, ?3, 0, (SELECT COALESCE(MAX(position), 0) + 1 FROM project_tasks WHERE project_id = ?2), ?4)",
                params![id, list, text, now()],
            )
            .map_err(e)?;
        Ok(ProjectTask { id, project_id: list.to_string(), text: text.to_string(), done: false })
    }

    pub fn task_set_done(&self, id: &str, done: bool) -> DbResult<()> {
        let at = if done { Some(now()) } else { None };
        self.conn.execute("UPDATE project_tasks SET done = ?2, done_at = ?3 WHERE id = ?1", params![id, done as i64, at]).map_err(e)?;
        Ok(())
    }

    pub fn task_set_text(&self, id: &str, text: &str) -> DbResult<()> {
        self.conn.execute("UPDATE project_tasks SET text = ?2 WHERE id = ?1", params![id, text]).map_err(e)?;
        Ok(())
    }

    pub fn task_remove(&self, id: &str) -> DbResult<()> {
        self.conn.execute("DELETE FROM project_tasks WHERE id = ?1", [id]).map_err(e)?;
        Ok(())
    }

    /// Reorder one list. Tasks not named in `ids` are pushed after the named ones, in their old order.
    pub fn tasks_reorder(&self, list: &str, ids: &[String]) -> DbResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(e)?;
        tx.execute("UPDATE project_tasks SET position = position + ?2 WHERE project_id = ?1", params![list, ids.len() as i64 + 1])
            .map_err(e)?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute("UPDATE project_tasks SET position = ?3 WHERE id = ?1 AND project_id = ?2", params![id, list, i as i64 + 1]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn tasks_clear_done(&self, list: &str) -> DbResult<()> {
        self.conn.execute("DELETE FROM project_tasks WHERE project_id = ?1 AND done = 1", [list]).map_err(e)?;
        Ok(())
    }

    // ---------- the phone's changes (phone_sync.rs) ----------

    /// Is there a row with this id? `table` is always one of our own names.
    pub fn has(&self, table: &'static str, id: &str) -> DbResult<bool> {
        self.conn.query_row(&format!("SELECT 1 FROM {table} WHERE id = ?1"), [id], |_| Ok(())).optional().map(|r| r.is_some()).map_err(e)
    }

    /// When this last changed, in UTC seconds; None: not since Elise keeps track.
    pub fn touched_at(&self, key: &str) -> DbResult<Option<i64>> {
        self.conn.query_row("SELECT at FROM touched WHERE key = ?1", [key], |r| r.get(0)).optional().map_err(e)
    }

    pub fn touch_mark(&self) -> DbResult<i64> {
        self.conn.query_row("SELECT COALESCE(MAX(n), 0) FROM touched", [], |r| r.get(0)).map_err(e)
    }

    /// Everything touched since the mark really changed at `at`, on the phone.
    pub fn touch_restamp(&self, mark: i64, at: i64) -> DbResult<()> {
        self.conn.execute("UPDATE touched SET at = ?2 WHERE n > ?1", params![mark, at]).map(|_| ()).map_err(e)
    }

    /// Some: this change of the phone's was made already, with what was said about it.
    pub fn phone_op(&self, op: &str) -> DbResult<Option<Option<String>>> {
        self.conn.query_row("SELECT note FROM phone_ops WHERE op = ?1", [op], |r| r.get(0)).optional().map_err(e)
    }

    pub fn phone_op_done(&self, op: &str, at: i64, note: Option<&str>) -> DbResult<()> {
        self.conn.execute("INSERT OR REPLACE INTO phone_ops (op, at, note) VALUES (?1, ?2, ?3)", params![op, at, note]).map(|_| ()).map_err(e)
    }

    pub fn meta_get(&self, key: &str) -> DbResult<Option<String>> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(e)
    }

    pub fn meta_set(&self, key: &str, value: &str) -> DbResult<()> {
        self.conn
            .execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])
            .map_err(e)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Event {
        serde_json::from_value(serde_json::json!({
            "title": "Doctor",
            "start": "2027-07-05T22:00:00",
            "reminders": [{"offsetMin": 2880, "atTime": "09:00"}, {"offsetMin": 1440, "atTime": "09:00"}]
        }))
        .unwrap()
    }

    #[test]
    fn crud_and_undo() {
        let mut db = Db::memory().unwrap();
        let (ev, c1) = db.upsert(sample()).unwrap();
        assert!(!ev.id.is_empty());
        assert_eq!(db.get_event(&ev.id).unwrap().unwrap().reminders.len(), 2);

        let mut moved = ev.clone();
        moved.start = moved.start + chrono::Duration::days(1);
        let (_, c2) = db.upsert(moved).unwrap();
        let cid = db.record_command("move it", &[c1, c2]).unwrap();
        db.undo_command(&cid).unwrap();
        assert!(db.get_event(&ev.id).unwrap().is_none());
        assert!(db.undo_command(&cid).is_err());
    }

    #[test]
    fn range_and_search() {
        let mut db = Db::memory().unwrap();
        db.upsert(sample()).unwrap();
        let from = NaiveDateTime::parse_from_str("2027-07-01 00:00", "%Y-%m-%d %H:%M").unwrap();
        let to = NaiveDateTime::parse_from_str("2027-08-01 00:00", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(db.events_in_range(from, to).unwrap().len(), 1);
        assert_eq!(db.search("doc", 10).unwrap().len(), 1);
        assert_eq!(db.events_with_reminders().unwrap().len(), 1);
    }
}
