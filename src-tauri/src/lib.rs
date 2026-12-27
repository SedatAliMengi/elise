mod briefing;
mod checklist;
mod connector;
mod db;
mod events;
mod ics;
mod llm;
mod model;
mod overlay;
mod phone;
mod phone_lan;
mod phone_sync;
mod projects;
mod recur;
mod scheduler;
mod settings;
mod storage;
mod stage;
mod tray;
mod voice;
mod webview;

#[cfg(test)]
mod eval;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use chrono::NaiveDateTime;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, ShortcutState};
use tauri_plugin_notification::NotificationExt;

use db::Db;
use events::Scope;
use model::{Event, Occurrence};
use overlay::Mode;
use scheduler::ReminderPayload;
use settings::Settings;

pub struct AppState {
    pub db: Mutex<Db>,
    pub settings: Mutex<Settings>,
    pub data_dir: PathBuf,
    pub sched: Mutex<Option<Sender<()>>>,
    pub overlay_mode: Mutex<Mode>,
    pub pending_reminders: Mutex<Vec<ReminderPayload>>,
    pub pending_year_prompt: Mutex<Option<checklist::YearPrompt>>,
    pub tray: Mutex<Option<tray::TrayChecks>>,
    pub sessions: Mutex<HashMap<String, llm::Session>>,
    pub move_counter: AtomicU64,
    pub ignore_moves: AtomicBool,
    pub stage_on: AtomicBool,
    pub pairing: Arc<Mutex<phone::Pairing>>,
    /// Open while the phone is allowed in.
    pub phone_door: Mutex<Option<phone::Door>>,
    pub phone_lan: Mutex<Option<phone_lan::Lan>>,
}

type CmdResult<T> = Result<T, String>;

/// Tell every window that events changed and wake the scheduler.
pub fn notify_changed(app: &AppHandle) {
    let _ = app.emit("events-changed", ());
    if let Some(tx) = app.state::<AppState>().sched.lock().unwrap().as_ref() {
        let _ = tx.send(());
    }
}

pub fn show_main(app: &AppHandle, open_settings: bool) {
    if let Some(w) = app.get_webview_window("main") {
        webview::set_active(&w, true);
        let _ = app.emit_to("main", "main-visible", true);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        if open_settings {
            let _ = app.emit_to("main", "open-settings", ());
        }
    }
}

/// Hide the calendar to the tray. The page is told so it can stop all
/// rendering (WebView2 doesn't report hidden windows as hidden).
pub fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = app.emit_to("main", "main-visible", false);
        let _ = w.hide();
        webview::set_active(&w, false);
    }
}

fn register_hotkey(app: &AppHandle, hotkey: &str) -> CmdResult<()> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if hotkey.trim().is_empty() {
        return Ok(());
    }
    let r = gs.register(hotkey).map_err(|e| format!("Couldn't register hotkey \"{hotkey}\": {e}"));
    if stage::is_on(app) {
        let _ = gs.register("Escape");
    }
    r
}

fn apply_autostart(app: &AppHandle, on: bool) {
    // Only the installed (release) build registers itself with Windows.
    if cfg!(debug_assertions) {
        return;
    }
    let al = app.autolaunch();
    let _ = if on { al.enable() } else { al.disable() };
}

/// Persist settings and apply their side effects everywhere.
pub fn apply_settings(app: &AppHandle, next: Settings) -> CmdResult<Settings> {
    let state = app.state::<AppState>();
    let prev = state.settings.lock().unwrap().clone();
    let mut next = next;
    // The hover position is owned by the backend (drags); windows may hold a stale copy.
    next.hover_pos = prev.hover_pos;
    *state.settings.lock().unwrap() = next.clone();
    settings::save(&state.data_dir, &next)?;

    if prev.hotkey != next.hotkey {
        if let Err(e) = register_hotkey(app, &next.hotkey) {
            let _ = register_hotkey(app, &prev.hotkey);
            state.settings.lock().unwrap().hotkey = prev.hotkey.clone();
            return Err(e);
        }
    }
    if prev.autostart != next.autostart {
        apply_autostart(app, next.autostart);
    }
    if prev.hover_mode != next.hover_mode && overlay::mode(app) != Mode::Expanded {
        overlay::set_mode(app, overlay::resting_mode(app));
    }
    if prev.user_name != next.user_name || prev.voice_rate != next.voice_rate {
        voice::prewarm(app);
    }
    if prev.wake_word != next.wake_word {
        voice::set_wake(app, next.wake_word);
    }
    if prev.default_reminder_time != next.default_reminder_time {
        notify_changed(app);
    }
    if let Some(t) = state.tray.lock().unwrap().as_ref() {
        t.sync(&next);
    }
    let _ = app.emit("settings-changed", &next);
    Ok(next)
}

// ---------------- commands: calendar ----------------

// ---------- File sizes (Settings → Custom functions) ----------

static SCAN_CANCEL: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = std::sync::Mutex::new(None);

#[tauri::command]
fn storage_drives() -> Vec<storage::Drive> {
    storage::drives()
}

#[tauri::command]
fn storage_last(state: tauri::State<AppState>) -> Option<storage::ScanResult> {
    storage::load(&state.data_dir)
}

/// Starts a scan in the background: "storage-progress" while it runs, then
/// "storage-done" with { result } or { error }.
#[tauri::command]
fn storage_scan(app: AppHandle, drives: Vec<String>) -> CmdResult<()> {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let mut c = SCAN_CANCEL.lock().unwrap();
        if let Some(old) = c.as_ref() {
            old.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        *c = Some(cancel.clone());
    }
    std::thread::spawn(move || {
        let a = app.clone();
        let r = storage::scan(&drives, cancel, move |p| {
            let _ = a.emit("storage-progress", p);
        });
        let dir = app.state::<AppState>().data_dir.clone();
        let payload = match r {
            Ok(res) => {
                let _ = storage::save(&dir, &res);
                serde_json::json!({ "result": res })
            }
            Err(e) => serde_json::json!({ "error": e }),
        };
        let _ = app.emit("storage-done", payload);
    });
    Ok(())
}

#[tauri::command]
fn storage_cancel() {
    if let Some(c) = SCAN_CANCEL.lock().unwrap().as_ref() {
        c.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[tauri::command]
fn storage_show(path: String) -> CmdResult<()> {
    storage::show(&path)
}

/// Settings → Calendar file: save the whole calendar as .ics in Downloads.
#[tauri::command]
fn ics_export(app: AppHandle, state: tauri::State<AppState>) -> CmdResult<String> {
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = ics::export_to(&state.db.lock().unwrap(), &dir)?;
    Ok(path.display().to_string())
}

/// Settings → Calendar file: add the events of an .ics file (text read by the page).
#[tauri::command]
fn ics_import(app: AppHandle, state: tauri::State<AppState>, text: String) -> CmdResult<ics::ImportReport> {
    let rep = ics::import(&mut state.db.lock().unwrap(), &text)?;
    if rep.added > 0 {
        notify_changed(&app);
    }
    Ok(rep)
}

#[tauri::command]
fn list_occurrences(state: tauri::State<AppState>, from: NaiveDateTime, to: NaiveDateTime) -> CmdResult<Vec<Occurrence>> {
    events::list_occurrences(&state.db.lock().unwrap(), from, to)
}

#[tauri::command]
fn get_event(state: tauri::State<AppState>, id: String) -> CmdResult<Option<Event>> {
    state.db.lock().unwrap().get_event(&id)
}

#[tauri::command]
fn create_event(app: AppHandle, state: tauri::State<AppState>, event: Event) -> CmdResult<Event> {
    let (ev, _) = events::create(&mut state.db.lock().unwrap(), event)?;
    notify_changed(&app);
    Ok(ev)
}

#[tauri::command]
fn update_event(
    app: AppHandle,
    state: tauri::State<AppState>,
    id: String,
    occ_start: Option<NaiveDateTime>,
    scope: Option<Scope>,
    event: Event,
) -> CmdResult<Event> {
    let (ev, _) = events::edit(&mut state.db.lock().unwrap(), &id, occ_start, scope.unwrap_or_default(), event)?;
    notify_changed(&app);
    Ok(ev)
}

#[tauri::command]
fn delete_event(app: AppHandle, state: tauri::State<AppState>, id: String, occ_start: Option<NaiveDateTime>, scope: Option<Scope>) -> CmdResult<()> {
    events::remove(&mut state.db.lock().unwrap(), &id, occ_start, scope.unwrap_or_default())?;
    notify_changed(&app);
    Ok(())
}

#[tauri::command]
fn search_events(state: tauri::State<AppState>, query: String) -> CmdResult<Vec<Event>> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    state.db.lock().unwrap().search(&query, 50)
}

// ---------------- commands: assistant ----------------

#[tauri::command]
async fn run_command(app: AppHandle, session_id: String, text: String) -> CmdResult<llm::CommandResult> {
    Ok(llm::run(&app, &session_id, text.trim()).await)
}

#[tauri::command]
fn cancel_session(state: tauri::State<AppState>, session_id: String) {
    state.sessions.lock().unwrap().remove(&session_id);
}

#[tauri::command]
fn undo_command(app: AppHandle, state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    state.db.lock().unwrap().undo_command(&id)?;
    notify_changed(&app);
    Ok(())
}

#[tauri::command]
fn last_command(state: tauri::State<AppState>) -> CmdResult<Option<(String, String)>> {
    state.db.lock().unwrap().last_undoable_command()
}

// ---------------- commands: settings ----------------

#[tauri::command]
fn get_settings(state: tauri::State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn set_settings(app: AppHandle, settings: Settings) -> CmdResult<Settings> {
    apply_settings(&app, settings)
}

#[tauri::command]
fn reset_hover_pos(app: AppHandle, state: tauri::State<AppState>) -> CmdResult<()> {
    let s = {
        let mut s = state.settings.lock().unwrap();
        s.hover_pos = None;
        s.clone()
    };
    settings::save(&state.data_dir, &s)?;
    if s.hover_mode && overlay::mode(&app) == Mode::Compact {
        overlay::set_mode(&app, Mode::Compact);
    }
    Ok(())
}

#[tauri::command]
fn has_api_key() -> bool {
    settings::get_api_key().is_some()
}

#[tauri::command]
fn set_api_key(key: String) -> CmdResult<()> {
    settings::set_api_key(&key)
}

#[tauri::command]
async fn test_api_key() -> CmdResult<()> {
    let key = settings::get_api_key().ok_or("No API key saved yet.")?;
    llm::test_key(&key).await
}

// ---------------- commands: overlay ----------------

#[tauri::command]
fn summon(app: AppHandle, source: String) {
    overlay::summon(&app, &source);
}

#[tauri::command]
fn overlay_get_mode(app: AppHandle) -> Mode {
    overlay::mode(&app)
}

#[tauri::command]
fn overlay_expand(app: AppHandle) {
    overlay::set_mode(&app, Mode::Expanded);
    if let Some(w) = app.get_webview_window(overlay::LABEL) {
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn overlay_done(app: AppHandle) {
    overlay::set_mode(&app, overlay::resting_mode(&app));
}

#[tauri::command]
fn take_reminders(state: tauri::State<AppState>) -> Vec<ReminderPayload> {
    std::mem::take(&mut *state.pending_reminders.lock().unwrap())
}

#[tauri::command]
fn reminder_action(
    app: AppHandle,
    state: tauri::State<AppState>,
    reminder_id: String,
    occ_key: String,
    action: String,
    minutes: Option<i64>,
) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    match action.as_str() {
        "snooze" => {
            let until = db::now() + chrono::Duration::minutes(minutes.unwrap_or(10).max(1));
            db.set_log(&reminder_id, &occ_key, "snoozed", Some(until))?;
        }
        _ => db.set_log(&reminder_id, &occ_key, "dismissed", None)?,
    }
    drop(db);
    notify_changed(&app);
    Ok(())
}

/// Reminder wasn't acknowledged on screen: leave a Windows notification.
#[tauri::command]
fn reminder_toast(app: AppHandle, title: String, body: String) {
    let _ = app.notification().builder().title(title).body(body).show();
}

// ---------------- commands: yearly checklist ----------------

#[tauri::command]
fn checklist_get(state: tauri::State<AppState>, year: i32) -> CmdResult<checklist::ChecklistView> {
    checklist::view(&state.db.lock().unwrap(), year, checklist::current_year())
}

#[tauri::command]
fn checklist_years(state: tauri::State<AppState>) -> CmdResult<Vec<i32>> {
    let mut years = state.db.lock().unwrap().checklist_years()?;
    let cur = checklist::current_year();
    years.retain(|y| *y <= cur);
    if !years.contains(&cur) {
        years.insert(0, cur);
    }
    Ok(years)
}

#[tauri::command]
fn checklist_add(app: AppHandle, state: tauri::State<AppState>, year: i32, text: String) -> CmdResult<checklist::ChecklistItem> {
    let item = checklist::add(&state.db.lock().unwrap(), year, &text, checklist::current_year())?;
    let _ = app.emit("checklist-changed", year);
    Ok(item)
}

#[tauri::command]
fn checklist_set_done(app: AppHandle, state: tauri::State<AppState>, id: String, done: bool) -> CmdResult<()> {
    checklist::set_done(&state.db.lock().unwrap(), &id, done, checklist::current_year())?;
    let _ = app.emit("checklist-changed", ());
    Ok(())
}

#[tauri::command]
fn checklist_remove(app: AppHandle, state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    checklist::remove(&state.db.lock().unwrap(), &id, checklist::current_year())?;
    let _ = app.emit("checklist-changed", ());
    Ok(())
}

#[tauri::command]
fn checklist_open(app: AppHandle, year: i32) {
    checklist::open(&app, year);
}

#[tauri::command]
fn take_year_prompt(state: tauri::State<AppState>) -> Option<checklist::YearPrompt> {
    state.pending_year_prompt.lock().unwrap().take()
}

#[tauri::command]
fn oracle_show(app: AppHandle) {
    overlay::show_oracle(&app);
}

// ---------------- commands: projects ----------------

#[tauri::command]
fn projects_get(state: tauri::State<AppState>) -> CmdResult<projects::ProjectsBoard> {
    projects::board(&state.db.lock().unwrap())
}

#[tauri::command]
fn project_add(state: tauri::State<AppState>, name: String) -> CmdResult<projects::Project> {
    projects::add_project(&state.db.lock().unwrap(), &name)
}

#[tauri::command]
fn project_update(state: tauri::State<AppState>, id: String, name: String, color: String) -> CmdResult<()> {
    projects::update_project(&state.db.lock().unwrap(), &id, &name, &color)
}

#[tauri::command]
fn project_set_status(state: tauri::State<AppState>, id: String, status: Option<String>) -> CmdResult<()> {
    projects::set_status(&state.db.lock().unwrap(), &id, status.as_deref())
}

#[tauri::command]
fn project_remove(state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    state.db.lock().unwrap().project_remove(&id)
}

#[tauri::command]
fn projects_arrange(state: tauri::State<AppState>, columns: Vec<Vec<projects::Entry>>) -> CmdResult<()> {
    projects::arrange(&state.db.lock().unwrap(), &columns)
}

#[tauri::command]
fn project_group_add(state: tauri::State<AppState>, name: String, color: String) -> CmdResult<projects::ProjectGroup> {
    projects::add_group(&state.db.lock().unwrap(), &name, &color)
}

#[tauri::command]
fn project_group_update(state: tauri::State<AppState>, id: String, name: String, color: String, folded: bool) -> CmdResult<()> {
    projects::update_group(&state.db.lock().unwrap(), &id, &name, &color, folded)
}

/// Dissolves the group only: its projects and their tasks stay.
#[tauri::command]
fn project_group_remove(state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    state.db.lock().unwrap().project_group_remove(&id)
}

#[tauri::command]
fn product_add(state: tauri::State<AppState>, name: String) -> CmdResult<projects::Product> {
    projects::add_product(&state.db.lock().unwrap(), &name)
}

#[tauri::command]
fn product_update(state: tauri::State<AppState>, id: String, name: String, status: String) -> CmdResult<()> {
    projects::update_product(&state.db.lock().unwrap(), &id, &name, &status)
}

#[tauri::command]
fn product_set_note(state: tauri::State<AppState>, id: String, note: String) -> CmdResult<()> {
    projects::set_product_note(&state.db.lock().unwrap(), &id, &note)
}

#[tauri::command]
fn product_remove(state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    state.db.lock().unwrap().product_remove(&id)
}

#[tauri::command]
fn products_reorder(state: tauri::State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    state.db.lock().unwrap().products_reorder(&ids)
}

#[tauri::command]
fn task_add(state: tauri::State<AppState>, project_id: String, text: String) -> CmdResult<projects::ProjectTask> {
    projects::add_task(&state.db.lock().unwrap(), &project_id, &text)
}

#[tauri::command]
fn task_set_done(state: tauri::State<AppState>, id: String, done: bool) -> CmdResult<()> {
    state.db.lock().unwrap().task_set_done(&id, done)
}

#[tauri::command]
fn task_set_text(state: tauri::State<AppState>, id: String, text: String) -> CmdResult<()> {
    projects::set_text(&state.db.lock().unwrap(), &id, &text)
}

#[tauri::command]
fn task_remove(state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    state.db.lock().unwrap().task_remove(&id)
}

#[tauri::command]
fn tasks_reorder(state: tauri::State<AppState>, project_id: String, ids: Vec<String>) -> CmdResult<()> {
    projects::reorder(&state.db.lock().unwrap(), &project_id, &ids)
}

#[tauri::command]
fn tasks_clear_done(state: tauri::State<AppState>, project_id: String) -> CmdResult<()> {
    state.db.lock().unwrap().tasks_clear_done(&project_id)
}

// ---------------- the phone ----------------

/// The phone's side of the running app (see phone.rs and the phone/ folder).
struct PhoneHost(AppHandle);

impl phone::Host for PhoneHost {
    fn call(&self, name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        use phone_sync::Touched;
        if name != "sync" {
            return Err("The phone can't do that.".into());
        }
        let app = &self.0;
        let state = app.state::<AppState>();
        let cfg = phone_sync::Cfg::from(&*state.settings.lock().unwrap());
        let (mut value, touched) = phone_sync::sync(&mut state.db.lock().unwrap(), &cfg, args)?;
        if touched.contains(&Touched::Calendar) {
            notify_changed(app);
        }
        if touched.contains(&Touched::Board) {
            let _ = app.emit("projects-changed", ());
        }
        if touched.contains(&Touched::Checklist) {
            let _ = app.emit("checklist-changed", ());
        }
        value["host"] = serde_json::json!(phone_lan::address());
        Ok(value)
    }

    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        // The resolver answers unknown paths with the app's own index.html.
        let name = format!("phone/{path}");
        let found = self.0.asset_resolver().iter().any(|(k, _)| k.trim_start_matches('/') == name);
        found.then(|| self.0.asset_resolver().get(name)).flatten().map(|a| a.bytes)
    }
}

/// Open or close the phone's doors (cable and home Wi-Fi) to match the switch.
fn sync_phone_door(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let on = state.pairing.lock().unwrap().enabled();
    let mut door = state.phone_door.lock().unwrap();
    let mut lan = state.phone_lan.lock().unwrap();
    if !on {
        *door = None;
        *lan = None;
        return Ok(());
    }
    if door.is_none() {
        *door = Some(phone::open(phone::PORT, state.pairing.clone(), PhoneHost(app.clone()))?);
    }
    if lan.is_none() {
        // The cable works without it, so this is said in Settings, not a failure.
        let opened = phone_lan::open(std::net::Ipv4Addr::UNSPECIFIED, phone_lan::PORT, state.pairing.clone(), PhoneHost(app.clone()));
        state.pairing.lock().unwrap().trouble = opened.as_ref().err().cloned();
        *lan = opened.ok();
    }
    Ok(())
}

#[tauri::command]
fn phone_status(state: tauri::State<AppState>) -> phone::Status {
    state.pairing.lock().unwrap().status()
}

#[tauri::command]
fn phone_enable(app: AppHandle, state: tauri::State<AppState>, on: bool) -> CmdResult<phone::Status> {
    state.pairing.lock().unwrap().set_enabled(on)?;
    if let Err(e) = sync_phone_door(&app) {
        let _ = state.pairing.lock().unwrap().set_enabled(false);
        return Err(e);
    }
    Ok(phone_status(state))
}

#[tauri::command]
fn phone_code(state: tauri::State<AppState>) -> phone::Status {
    state.pairing.lock().unwrap().new_code();
    phone_status(state)
}

#[tauri::command]
fn phone_disconnect(state: tauri::State<AppState>) -> CmdResult<phone::Status> {
    state.pairing.lock().unwrap().disconnect()?;
    Ok(phone_status(state))
}

// ---------------- commands: voice ----------------

#[tauri::command]
fn voice_listen(app: AppHandle, window: tauri::Window) {
    voice::listen(&app, window.label());
}

#[tauri::command]
fn voice_finish(app: AppHandle) {
    voice::finish(&app);
}

#[tauri::command]
fn voice_cancel(app: AppHandle, why: Option<String>) {
    voice::cancel_because(&app, why.as_deref().unwrap_or(""));
}

/// Returns false when the voice engine isn't running (nothing will be said).
#[tauri::command]
fn voice_speak(app: AppHandle, id: u64, text: String) -> bool {
    voice::speak(&app, id, &text)
}

#[tauri::command]
fn voice_stop_speaking(app: AppHandle) {
    voice::stop_speaking(&app);
}

#[tauri::command]
fn voice_status(app: AppHandle) -> voice::VoiceStatus {
    voice::status(&app)
}

#[tauri::command]
fn show_calendar(app: AppHandle, settings: Option<bool>) {
    show_main(&app, settings.unwrap_or(false));
}

#[tauri::command]
fn stage_set(app: AppHandle, on: bool) {
    stage::set(&app, on);
}

#[tauri::command]
fn stage_is_on(app: AppHandle) -> bool {
    stage::is_on(&app)
}

#[tauri::command]
fn hide_calendar(app: AppHandle) {
    hide_main(&app);
}

#[tauri::command]
fn is_calendar_visible(app: AppHandle) -> bool {
    app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

// ---------------- app ----------------

/// The app's settings and the pages built into it.
fn context() -> tauri::Context {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Open the calendar and settings *before* any window exists: config windows
    // are created before `setup`, and a fast page load could otherwise call a
    // command before its state is managed ("state not managed" error).
    // Same folder as Tauri's app_data_dir() for this identifier.
    let data_dir = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("com.enigma.elise");
    let _ = std::fs::create_dir_all(&data_dir);
    let db = Db::open(&data_dir.join("elise.db")).expect("couldn't open Elise's calendar database");
    let settings = settings::load(&data_dir);
    let pairing = Arc::new(Mutex::new(phone::Pairing::load(data_dir.join("phone.json"))));

    tauri::Builder::default()
        .manage(AppState {
            db: Mutex::new(db),
            settings: Mutex::new(settings),
            data_dir,
            sched: Mutex::new(None),
            overlay_mode: Mutex::new(Mode::Hidden),
            pending_reminders: Mutex::new(vec![]),
            pending_year_prompt: Mutex::new(None),
            tray: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            move_counter: AtomicU64::new(0),
            ignore_moves: AtomicBool::new(false),
            stage_on: AtomicBool::new(false),
            pairing,
            phone_door: Mutex::new(None),
            phone_lan: Mutex::new(None),
        })
        .manage(voice::Voice::default())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app, false)))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, ev| {
                    if ev.state() != ShortcutState::Pressed {
                        return;
                    }
                    // Esc is only registered while the big eye is on: it always closes it.
                    if shortcut.matches(Modifiers::empty(), Code::Escape) {
                        stage::set(app, false);
                    } else {
                        overlay::summon(app, "hotkey");
                    }
                })
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();
            let settings = app.state::<AppState>().settings.lock().unwrap().clone();
            voice::start(&handle);

            let checks = tray::build(&handle)?;
            *app.state::<AppState>().tray.lock().unwrap() = Some(checks);

            if let Err(e) = register_hotkey(&handle, &settings.hotkey) {
                eprintln!("{e}");
            }
            apply_autostart(&handle, settings.autostart);

            let tx = scheduler::start(handle.clone());
            *app.state::<AppState>().sched.lock().unwrap() = Some(tx);

            // The connector's door (Claude -> the running Elise). Elise works without it.
            let door = handle.clone();
            let started = connector::serve(
                move |tool, input| {
                    let state = door.state::<AppState>();
                    let cfg = {
                        let s = state.settings.lock().unwrap();
                        connector::Cfg {
                            default_reminder_time: s.default_reminder_time.clone(),
                            default_event_minutes: s.default_event_minutes,
                            now: db::now(),
                        }
                    };
                    let reply = connector::call(&mut state.db.lock().unwrap(), &cfg, tool, input);
                    if reply.changed {
                        notify_changed(&door);
                    }
                    reply
                },
                connector::discovery_path(),
            );
            if let Err(e) = started {
                eprintln!("connector: {e}");
            }
            if let Err(e) = sync_phone_door(&handle) {
                eprintln!("phone: {e}");
            }

            if settings.hover_mode {
                overlay::set_mode(&handle, Mode::Compact);
            }
            let hidden = std::env::args().any(|a| a == "--hidden");
            if !hidden {
                show_main(&handle, false);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                // Closing any window just hides it; Elise lives in the tray.
                api.prevent_close();
                if window.label() == stage::LABEL {
                    stage::set(window.app_handle(), false);
                } else if window.label() == "main" {
                    hide_main(window.app_handle());
                } else {
                    let _ = window.hide();
                }
            }
            WindowEvent::Moved(pos) if window.label() == overlay::LABEL => {
                overlay::on_moved(window.app_handle(), *pos);
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            ics_export,
            ics_import,
            storage_drives,
            storage_last,
            storage_scan,
            storage_cancel,
            storage_show,
            list_occurrences,
            get_event,
            create_event,
            update_event,
            delete_event,
            search_events,
            run_command,
            cancel_session,
            undo_command,
            last_command,
            get_settings,
            set_settings,
            reset_hover_pos,
            has_api_key,
            set_api_key,
            test_api_key,
            summon,
            overlay_get_mode,
            overlay_expand,
            overlay_done,
            take_reminders,
            reminder_action,
            reminder_toast,
            checklist_get,
            checklist_years,
            checklist_add,
            checklist_set_done,
            checklist_remove,
            checklist_open,
            take_year_prompt,
            oracle_show,
            projects_get,
            project_add,
            project_update,
            project_set_status,
            project_remove,
            projects_arrange,
            project_group_add,
            project_group_update,
            project_group_remove,
            product_add,
            product_update,
            product_set_note,
            product_remove,
            products_reorder,
            task_add,
            task_set_done,
            task_set_text,
            task_remove,
            tasks_reorder,
            tasks_clear_done,
            phone_status,
            phone_enable,
            phone_code,
            phone_disconnect,
            voice_listen,
            voice_cancel,
            voice_finish,
            voice_status,
            voice_speak,
            voice_stop_speaking,
            show_calendar,
            hide_calendar,
            stage_set,
            stage_is_on,
            is_calendar_visible,
            quit,
        ])
        .build(context())
        .expect("error while building Elise")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                voice::shutdown(app);
            }
        });
}
