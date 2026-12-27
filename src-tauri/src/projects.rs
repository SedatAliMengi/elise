//! Projects: Elise in the middle, every project a card around her, each with a
//! task list the owner fully controls (add, tick, rename, remove, reorder).
//! Elise has a list of her own too, stored under the list id [`ELISE_LIST`], and
//! above her sits the owner's everyday to-do list, [`NORMAL_LIST`] ("Normal Checklist").
//! The owner drags the cards into [`COLUMNS`] columns (two on each side of her) and
//! can put projects into named groups. Dissolving a group never removes a project.
//! Below them stand the products: a name, a tag ([`NOT_READY`] / [`LIVE`]) and a free note.

use serde::{Deserialize, Serialize};

use crate::db::{new_id, Db};

/// The id of Elise's own list (not a project).
pub const ELISE_LIST: &str = "elise";
/// The id of the "Normal Checklist" above Elise (everyday to-dos, not a project).
pub const NORMAL_LIST: &str = "normal";
pub const MAX_PROJECTS: usize = 24;
pub const MAX_GROUPS: usize = 8;
/// 0 = far left, 1 = left of Elise, 2 = right of Elise, 3 = far right.
pub const COLUMNS: usize = 4;
pub const MAX_PRODUCTS: usize = 24;
/// A product's tag: always one of the two, "Not Ready" to begin with.
pub const NOT_READY: &str = "not_ready";
pub const LIVE: &str = "live";
const MAX_NOTE: usize = 20_000;
const MAX_NAME: usize = 40;
const MAX_TEXT: usize = 300;
/// Tag: "Finished for now".
pub const FOR_NOW: &str = "for_now";
/// Tag: "Fully finished".
pub const DONE: &str = "done";
/// Card colours, handed out in turn to new projects.
pub const COLORS: [&str; 8] = ["#b44cff", "#ff4f6d", "#22b8cf", "#f2a93b", "#4cd6a0", "#5b6cff", "#ff4f8b", "#c9c6d8"];

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTask {
    pub id: String,
    pub project_id: String,
    pub text: String,
    pub done: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub color: String,
    /// A tag the owner sets and clears at will: [`FOR_NOW`], [`DONE`], or none.
    pub status: Option<String>,
    /// The group it is in, if any.
    pub group_id: Option<String>,
    /// Its column when it is not in a group; none until the owner first moves something.
    pub col: Option<i64>,
    pub position: i64,
    pub tasks: Vec<ProjectTask>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    /// Folded: only its name shows.
    pub folded: bool,
    pub col: Option<i64>,
    pub position: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub id: String,
    pub name: String,
    /// [`NOT_READY`] or [`LIVE`].
    pub status: String,
    /// Whatever the owner writes about it.
    pub note: String,
}

/// One thing in a column: a project, or a group with its projects in order.
#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub group: bool,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsBoard {
    pub elise: Vec<ProjectTask>,
    pub normal: Vec<ProjectTask>,
    pub projects: Vec<Project>,
    pub groups: Vec<ProjectGroup>,
    pub products: Vec<Product>,
}

fn clean(text: &str, max: usize, empty: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(empty.into());
    }
    Ok(t.chars().take(max).collect())
}

fn is_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

fn check_list(db: &Db, list: &str) -> Result<(), String> {
    if list == ELISE_LIST || list == NORMAL_LIST || db.project_exists(list)? {
        Ok(())
    } else {
        Err("That project no longer exists.".into())
    }
}

pub fn board(db: &Db) -> Result<ProjectsBoard, String> {
    Ok(ProjectsBoard { elise: db.project_tasks(ELISE_LIST)?, normal: db.project_tasks(NORMAL_LIST)?, projects: db.projects()?, groups: db.project_groups()?, products: db.products()? })
}

pub fn add_project(db: &Db, name: &str) -> Result<Project, String> {
    add_project_as(db, new_id(), name)
}

/// The same under an id the phone chose (so are the other `_as` ones).
pub fn add_project_as(db: &Db, id: String, name: &str) -> Result<Project, String> {
    let name = clean(name, MAX_NAME, "Give the project a name.")?;
    let n = db.project_count()?;
    if n >= MAX_PROJECTS {
        return Err(format!("At most {MAX_PROJECTS} projects fit around Elise."));
    }
    db.project_add(id, &name, COLORS[n % COLORS.len()])
}

pub fn update_project(db: &Db, id: &str, name: &str, color: &str) -> Result<(), String> {
    let name = clean(name, MAX_NAME, "Give the project a name.")?;
    if !is_color(color) {
        return Err("That is not a colour.".into());
    }
    db.project_update(id, &name, color)
}

/// Tag a project as finished for now / fully finished, or clear the tag (`None`).
pub fn set_status(db: &Db, id: &str, status: Option<&str>) -> Result<(), String> {
    match status {
        None | Some(FOR_NOW) | Some(DONE) => db.project_set_status(id, status),
        Some(_) => Err("Unknown tag.".into()),
    }
}

pub fn add_group(db: &Db, name: &str, color: &str) -> Result<ProjectGroup, String> {
    let name = clean(name, MAX_NAME, "Give the group a name.")?;
    if !is_color(color) {
        return Err("That is not a colour.".into());
    }
    if db.project_groups()?.len() >= MAX_GROUPS {
        return Err(format!("At most {MAX_GROUPS} groups."));
    }
    db.project_group_add(&name, color)
}

pub fn update_group(db: &Db, id: &str, name: &str, color: &str, folded: bool) -> Result<(), String> {
    let name = clean(name, MAX_NAME, "Give the group a name.")?;
    if !is_color(color) {
        return Err("That is not a colour.".into());
    }
    db.project_group_update(id, &name, color, folded)
}

pub fn arrange(db: &Db, columns: &[Vec<Entry>]) -> Result<(), String> {
    if columns.len() != COLUMNS {
        return Err("The columns don't add up.".into());
    }
    db.projects_arrange(columns)
}

pub fn add_product(db: &Db, name: &str) -> Result<Product, String> {
    add_product_as(db, new_id(), name)
}

pub fn add_product_as(db: &Db, id: String, name: &str) -> Result<Product, String> {
    let name = clean(name, MAX_NAME, "Give the product a name.")?;
    if db.products()?.len() >= MAX_PRODUCTS {
        return Err(format!("At most {MAX_PRODUCTS} products."));
    }
    db.product_add(id, &name, NOT_READY)
}

pub fn update_product(db: &Db, id: &str, name: &str, status: &str) -> Result<(), String> {
    let name = clean(name, MAX_NAME, "Give the product a name.")?;
    if status != NOT_READY && status != LIVE {
        return Err("Unknown tag.".into());
    }
    db.product_update(id, &name, status)
}

/// The note is kept exactly as written (line breaks, spaces, or empty).
pub fn set_product_note(db: &Db, id: &str, note: &str) -> Result<(), String> {
    let note: String = note.chars().take(MAX_NOTE).collect();
    db.product_set_note(id, &note)
}

/// How much of a note is shown when all products are listed.
const NOTE_PREVIEW: usize = 300;

/// The products as text for the connector and the command engine (read only). All of them: tags and the start of
/// each note. With `name` (part of a product's name, either way round): those, notes in full.
/// Kept apart from the task lists: a product and a project may share a name.
pub fn products_text(db: &Db, name: Option<&str>) -> Result<String, String> {
    let q = name.map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty());
    let products = db.products()?;
    if products.is_empty() {
        return Ok("There are no products yet.".into());
    }
    let live = products.iter().filter(|p| p.status == LIVE).count();
    let mut lines = vec![format!("Products (read only), in the owner's order: {} in all, {live} live, {} not ready.", products.len(), products.len() - live)];
    let mut found = false;
    for p in &products {
        let n = p.name.to_lowercase();
        if q.as_ref().is_some_and(|q| !n.contains(q.as_str()) && !q.contains(n.as_str())) {
            continue;
        }
        found = true;
        lines.push(format!("Product \"{}\" ({})", p.name, if p.status == LIVE { "live" } else { "not ready" }));
        let note = p.note.trim();
        if note.is_empty() {
            lines.push("  (no note)".into());
            continue;
        }
        let cut = q.is_none() && note.chars().count() > NOTE_PREVIEW;
        let shown: String = if cut { note.chars().take(NOTE_PREVIEW).collect() } else { note.to_string() };
        lines.push("  Note:".into());
        lines.extend(shown.lines().map(|l| format!("  | {l}")));
        if cut {
            lines.push("  (the note goes on; ask for this product by name to read all of it)".into());
        }
    }
    if !found {
        let names: Vec<&str> = products.iter().map(|p| p.name.as_str()).collect();
        lines.push(format!("No product matches. Products: {}.", names.join(", ")));
    }
    Ok(lines.join("\n"))
}

/// What a project is called in the text lists: `active, in the group "Games"`.
fn tag_of(p: &Project, group: Option<&str>) -> String {
    let tag = match p.status.as_deref() {
        Some(FOR_NOW) => "finished for now",
        Some(DONE) => "fully finished",
        _ => "active",
    };
    match group {
        Some(g) => format!("{tag}, in the group \"{g}\""),
        None => tag.to_string(),
    }
}

/// The name of the group a project is in.
fn group_of<'a>(p: &Project, groups: &'a [ProjectGroup]) -> Option<&'a str> {
    let id = p.group_id.as_deref()?;
    groups.iter().find(|g| g.id == id).map(|g| g.name.as_str())
}

pub fn add_task(db: &Db, list: &str, text: &str) -> Result<ProjectTask, String> {
    add_task_as(db, new_id(), list, text)
}

pub fn add_task_as(db: &Db, id: String, list: &str, text: &str) -> Result<ProjectTask, String> {
    check_list(db, list)?;
    let text = clean(text, MAX_TEXT, "Write something to add.")?;
    db.task_add(id, list, &text)
}

pub fn set_text(db: &Db, id: &str, text: &str) -> Result<(), String> {
    let text = clean(text, MAX_TEXT, "A task cannot be empty.")?;
    db.task_set_text(id, &text)
}

/// Put a list's tasks in the given order. Ids that are not in the list are
/// ignored; tasks that are not mentioned keep their place after the others.
pub fn reorder(db: &Db, list: &str, ids: &[String]) -> Result<(), String> {
    check_list(db, list)?;
    db.tasks_reorder(list, ids)
}

/// The task lists as text for the command engine's planner (read only:
/// Elise never changes the owner's lists from a command). `name` narrows it to
/// the projects whose name contains it, either way round, ignoring case.
pub fn planner_text(db: &Db, name: Option<&str>) -> Result<String, String> {
    let q = name.map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty());
    let hit = |n: &str| q.as_ref().map_or(true, |q| {
        let n = n.to_lowercase();
        n.contains(q.as_str()) || q.contains(n.as_str())
    });
    let mut lines = vec!["Task lists, each in the owner's order (the first open task matters most):".to_string()];
    let mut list = |label: String, tasks: &[ProjectTask]| {
        let open: Vec<String> = tasks.iter().filter(|t| !t.done).enumerate().map(|(i, t)| format!("{}. {}", i + 1, t.text)).collect();
        let done = tasks.iter().filter(|t| t.done).count();
        lines.push(format!(
            "- {label}: {}{}",
            if open.is_empty() { "no open tasks".to_string() } else { format!("open tasks: {}", open.join(" ")) },
            if done > 0 { format!(" ({done} done)") } else { String::new() }
        ));
    };
    let groups = db.project_groups()?;
    for p in &db.projects()? {
        let group = group_of(p, &groups);
        if hit(&p.name) || group.is_some_and(&hit) {
            list(format!("Project \"{}\" ({})", p.name, tag_of(p, group)), &p.tasks);
        }
    }
    if hit("elise") {
        list("Elise's own list".into(), &db.project_tasks(ELISE_LIST)?);
    }
    if hit("normal checklist") {
        list("Normal Checklist (everyday to-dos)".into(), &db.project_tasks(NORMAL_LIST)?);
    }
    if lines.len() == 1 {
        let names: Vec<String> = db.projects()?.into_iter().map(|p| p.name).collect();
        lines.push(format!("No project matches. Projects: {}.", if names.is_empty() { "none".into() } else { names.join(", ") }));
    }
    Ok(lines.join("\n"))
}

/// The task lists as text for the connector (read only, like [`planner_text`]):
/// per list the open tasks and the done ones, each marked, with counts.
/// `name` narrows it the same way as in [`planner_text`].
pub fn checklist_text(db: &Db, name: Option<&str>) -> Result<String, String> {
    let q = name.map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty());
    let hit = |n: &str| q.as_ref().map_or(true, |q| {
        let n = n.to_lowercase();
        n.contains(q.as_str()) || q.contains(n.as_str())
    });
    let mut lines = vec!["Task lists (read only), each in the owner's order. [ ] is open, [x] is done.".to_string()];
    let mut found = false;
    let mut list = |label: String, tasks: &[ProjectTask]| {
        found = true;
        let open: Vec<&ProjectTask> = tasks.iter().filter(|t| !t.done).collect();
        let done: Vec<&ProjectTask> = tasks.iter().filter(|t| t.done).collect();
        lines.push(format!("{label}: {} open, {} done", open.len(), done.len()));
        if !open.is_empty() {
            lines.push("  Open:".into());
            lines.extend(open.iter().enumerate().map(|(i, t)| format!("  {}. [ ] {}", i + 1, t.text)));
        }
        if !done.is_empty() {
            lines.push("  Done:".into());
            lines.extend(done.iter().map(|t| format!("  - [x] {}", t.text)));
        }
        if tasks.is_empty() {
            lines.push("  (empty)".into());
        }
    };
    let projects = db.projects()?;
    let groups = db.project_groups()?;
    for p in &projects {
        let group = group_of(p, &groups);
        if hit(&p.name) || group.is_some_and(&hit) {
            list(format!("Project \"{}\" ({})", p.name, tag_of(p, group)), &p.tasks);
        }
    }
    if hit("elise") {
        list("Elise's own list".into(), &db.project_tasks(ELISE_LIST)?);
    }
    if hit("normal checklist") {
        list("Normal Checklist (everyday to-dos)".into(), &db.project_tasks(NORMAL_LIST)?);
    }
    if !found {
        let names: Vec<String> = projects.into_iter().map(|p| p.name).collect();
        lines.push(format!(
            "No list matches. Projects: {}. Other lists: Elise, Normal Checklist.",
            if names.is_empty() { "none".into() } else { names.join(", ") }
        ));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(tasks: &[ProjectTask]) -> Vec<&str> {
        tasks.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn projects_and_their_lists() {
        let db = Db::memory().unwrap();
        assert!(board(&db).unwrap().projects.is_empty());

        let a = add_project(&db, "  Cipher  ").unwrap();
        let b = add_project(&db, "Iris").unwrap();
        assert_eq!(a.name, "Cipher");
        assert_eq!((a.color.as_str(), b.color.as_str()), (COLORS[0], COLORS[1]));
        assert!(add_project(&db, "   ").is_err());

        add_task(&db, &a.id, "one").unwrap();
        let two = add_task(&db, &a.id, " two ").unwrap();
        add_task(&db, &a.id, "three").unwrap();
        add_task(&db, ELISE_LIST, "mine").unwrap();
        add_task(&db, NORMAL_LIST, "buy milk").unwrap();
        assert_eq!(texts(&board(&db).unwrap().normal), ["buy milk"]);
        assert!(add_task(&db, "nope", "x").is_err());
        assert!(add_task(&db, &a.id, "  ").is_err());

        db.task_set_done(&two.id, true).unwrap();
        set_text(&db, &two.id, "second").unwrap();
        assert!(set_text(&db, &two.id, " ").is_err());

        let v = board(&db).unwrap();
        assert_eq!(texts(&v.elise), ["mine"]);
        assert_eq!(texts(&v.projects[0].tasks), ["one", "second", "three"]);
        assert!(v.projects[0].tasks[1].done);
        assert!(v.projects[1].tasks.is_empty());

        // Reorder: last first; an unknown id is ignored.
        let ids: Vec<String> = vec![v.projects[0].tasks[2].id.clone(), "ghost".into(), v.projects[0].tasks[0].id.clone()];
        reorder(&db, &a.id, &ids).unwrap();
        assert_eq!(texts(&db.project_tasks(&a.id).unwrap()), ["three", "one", "second"]);

        db.tasks_clear_done(&a.id).unwrap();
        assert_eq!(texts(&db.project_tasks(&a.id).unwrap()), ["three", "one"]);

        update_project(&db, &b.id, "Iris 2", "#112233").unwrap();
        assert!(update_project(&db, &b.id, "Iris", "red").is_err());
        assert_eq!(db.projects().unwrap()[1].name, "Iris 2");

        // Tags come and go freely; only the two known ones are accepted.
        assert_eq!(db.projects().unwrap()[1].status, None);
        set_status(&db, &b.id, Some(FOR_NOW)).unwrap();
        assert_eq!(db.projects().unwrap()[1].status.as_deref(), Some(FOR_NOW));
        set_status(&db, &b.id, Some(DONE)).unwrap();
        assert_eq!(db.projects().unwrap()[1].status.as_deref(), Some(DONE));
        assert!(set_status(&db, &b.id, Some("whatever")).is_err());
        set_status(&db, &b.id, None).unwrap();
        assert_eq!(db.projects().unwrap()[1].status, None);

        // Removing a project takes its tasks with it, and nothing else.
        db.project_remove(&a.id).unwrap();
        let v = board(&db).unwrap();
        assert_eq!(v.projects.len(), 1);
        assert!(db.project_tasks(&a.id).unwrap().is_empty());
        assert_eq!(texts(&v.elise), ["mine"]);
    }

    #[test]
    fn planner_view() {
        let db = Db::memory().unwrap();
        let a = add_project(&db, "Barusu").unwrap();
        let b = add_project(&db, "Dietia").unwrap();
        add_task(&db, &a.id, "Fix the archive filter").unwrap();
        let t = add_task(&db, &a.id, "Write README").unwrap();
        add_task(&db, &a.id, "Test on Android").unwrap();
        db.task_set_done(&t.id, true).unwrap();
        set_status(&db, &b.id, Some(FOR_NOW)).unwrap();
        let all = planner_text(&db, None).unwrap();
        assert!(all.contains("Project \"Barusu\" (active): open tasks: 1. Fix the archive filter 2. Test on Android (1 done)"), "{all}");
        assert!(all.contains("Project \"Dietia\" (finished for now): no open tasks"), "{all}");
        assert!(all.contains("Elise's own list"));
        let one = planner_text(&db, Some("barusu'nun")).unwrap();
        assert!(one.contains("Barusu") && !one.contains("Dietia"), "{one}");
        assert!(planner_text(&db, Some("nope")).unwrap().contains("No project matches. Projects: Barusu, Dietia."));
    }

    #[test]
    fn moving_and_grouping() {
        let db = Db::memory().unwrap();
        let ids: Vec<String> = ["Atlas", "Birch", "Cedar", "Dune"].iter().map(|n| add_project(&db, n).unwrap().id).collect();
        add_task(&db, &ids[1], "keep me").unwrap();
        let g = add_group(&db, " Games ", COLORS[0]).unwrap();
        assert_eq!(g.name, "Games");
        assert!(add_group(&db, " ", COLORS[0]).is_err());
        assert!(add_group(&db, "x", "red").is_err());

        let one = |id: &str| Entry { id: id.into(), group: false, items: vec![] };
        let grp = |id: &str, items: &[&String]| Entry { id: id.into(), group: true, items: items.iter().map(|s| s.to_string()).collect() };
        // D | group(C, B) | A | -   with an unknown project and an unknown group thrown in
        let cols = vec![vec![one(&ids[3]), one("ghost")], vec![grp(&g.id, &[&ids[2], &ids[1]])], vec![one(&ids[0]), grp("nope", &[&ids[0]])], vec![]];
        arrange(&db, &cols).unwrap();
        assert!(arrange(&db, &cols[..2]).is_err());

        let v = board(&db).unwrap();
        assert_eq!(v.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Dune", "Cedar", "Birch", "Atlas"]);
        assert_eq!(v.projects.iter().map(|p| p.col).collect::<Vec<_>>(), [Some(0), None, None, Some(2)]);
        assert_eq!(v.projects[1].group_id.as_deref(), Some(g.id.as_str()));
        assert_eq!(v.projects[3].group_id, None);
        assert_eq!(v.groups[0].col, Some(1));

        // Claude and the planner see the group, and can ask for it by name.
        let t = checklist_text(&db, Some("games")).unwrap();
        assert!(t.contains("Project \"Birch\" (active, in the group \"Games\"): 1 open") && !t.contains("Project \"Atlas\""), "{t}");

        update_group(&db, &g.id, "Play", "#112233", true).unwrap();
        let v = board(&db).unwrap();
        assert_eq!((v.groups[0].name.as_str(), v.groups[0].folded), ("Play", true));

        // Dissolving a group keeps its projects, their tasks and their place.
        db.project_group_remove(&g.id).unwrap();
        let v = board(&db).unwrap();
        assert!(v.groups.is_empty());
        assert_eq!(v.projects.iter().map(|p| (p.name.as_str(), p.col)).collect::<Vec<_>>(), [("Dune", Some(0)), ("Cedar", Some(1)), ("Birch", Some(1)), ("Atlas", Some(2))]);
        assert_eq!(texts(&v.projects[2].tasks), ["keep me"]);
    }

    #[test]
    fn products_with_tags_and_notes() {
        let db = Db::memory().unwrap();
        let a = add_product(&db, "  Skill pack ").unwrap();
        let b = add_product(&db, "Desktop app").unwrap();
        assert_eq!((a.name.as_str(), a.status.as_str(), a.note.as_str()), ("Skill pack", NOT_READY, ""));
        assert!(add_product(&db, " ").is_err());

        update_product(&db, &a.id, "Skill pack 2", LIVE).unwrap();
        assert!(update_product(&db, &a.id, "x", "done").is_err());
        assert!(update_product(&db, &a.id, " ", LIVE).is_err());
        let note = "Price: 5\n\n  - ask for a demo, \u{131}\u{15f}\u{11f} 'quotes' \n";
        set_product_note(&db, &a.id, note).unwrap();
        db.products_reorder(&[b.id.clone(), "ghost".into(), a.id.clone()]).unwrap();

        let v = board(&db).unwrap().products;
        assert_eq!(v.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Desktop app", "Skill pack 2"]);
        assert_eq!((v[1].status.as_str(), v[1].note.as_str()), (LIVE, note));
        set_product_note(&db, &a.id, &"\u{15f}".repeat(MAX_NOTE + 5)).unwrap();
        assert_eq!(db.products().unwrap()[1].note.chars().count(), MAX_NOTE);

        // The task lists leave products out: they have a text of their own.
        assert!(!checklist_text(&db, None).unwrap().contains("Skill pack") && !planner_text(&db, None).unwrap().contains("Skill pack"));

        // Claude's text: a long note is cut in the full list and whole when asked for by name.
        let all = products_text(&db, None).unwrap();
        assert!(all.contains("2 in all, 1 live, 1 not ready") && all.contains("Product \"Desktop app\" (not ready)\n  (no note)"), "{all}");
        assert!(all.contains("the note goes on") && all.chars().count() < 1000, "{all}");
        let one = products_text(&db, Some("SKILL")).unwrap();
        assert!(one.matches('\u{15f}').count() == MAX_NOTE && !one.contains("Desktop app") && !one.contains("goes on"));
        assert!(products_text(&db, Some("nope")).unwrap().contains("No product matches. Products: Desktop app, Skill pack 2."));

        db.product_remove(&a.id).unwrap();
        assert_eq!(db.products().unwrap().len(), 1);
        for i in 1..MAX_PRODUCTS {
            add_product(&db, &format!("P{i}")).unwrap();
        }
        assert!(add_product(&db, "one too many").is_err());
    }

    #[test]
    fn group_limit() {
        let db = Db::memory().unwrap();
        for i in 0..MAX_GROUPS {
            add_group(&db, &format!("G{i}"), COLORS[0]).unwrap();
        }
        assert!(add_group(&db, "one too many", COLORS[0]).is_err());
    }

    #[test]
    fn project_limit() {
        let db = Db::memory().unwrap();
        for i in 0..MAX_PROJECTS {
            add_project(&db, &format!("P{i}")).unwrap();
        }
        assert!(add_project(&db, "one too many").is_err());
    }
}
