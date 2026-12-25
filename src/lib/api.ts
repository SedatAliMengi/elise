import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  CalEvent,
  CommandResult,
  Occurrence,
  OverlayMode,
  PhoneStatus,
  ChecklistItem,
  ChecklistView,
  Product,
  ProductStatus,
  Project,
  ProjectEntry,
  ProjectGroup,
  ProjectStatus,
  ProjectsBoard,
  ProjectTask,
  ReminderPayload,
  Scope,
  Settings,
  StorageDrive,
  StorageScan,
  VoiceStatus,
  YearPrompt,
} from "./types";

export const api = {
  listOccurrences: (from: string, to: string) => invoke<Occurrence[]>("list_occurrences", { from, to }),
  getEvent: (id: string) => invoke<CalEvent | null>("get_event", { id }),
  createEvent: (event: CalEvent) => invoke<CalEvent>("create_event", { event }),
  updateEvent: (id: string, event: CalEvent, occStart?: string | null, scope?: Scope) =>
    invoke<CalEvent>("update_event", { id, event, occStart: occStart ?? null, scope: scope ?? "all" }),
  deleteEvent: (id: string, occStart?: string | null, scope?: Scope) =>
    invoke<void>("delete_event", { id, occStart: occStart ?? null, scope: scope ?? "all" }),
  searchEvents: (query: string) => invoke<CalEvent[]>("search_events", { query }),
  storageDrives: () => invoke<StorageDrive[]>("storage_drives"),
  storageLast: () => invoke<StorageScan | null>("storage_last"),
  storageScan: (drives: string[]) => invoke<void>("storage_scan", { drives }),
  storageCancel: () => invoke<void>("storage_cancel"),
  storageShow: (path: string) => invoke<void>("storage_show", { path }),
  icsExport: () => invoke<string>("ics_export"),
  icsImport: (text: string) =>
    invoke<{ added: number; skipped: number; approximated: number; failed: number }>("ics_import", { text }),

  runCommand: (sessionId: string, text: string) => invoke<CommandResult>("run_command", { sessionId, text }),
  cancelSession: (sessionId: string) => invoke<void>("cancel_session", { sessionId }),
  undoCommand: (id: string) => invoke<void>("undo_command", { id }),
  lastCommand: () => invoke<[string, string] | null>("last_command"),

  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<Settings>("set_settings", { settings }),
  resetHoverPos: () => invoke<void>("reset_hover_pos"),
  hasApiKey: () => invoke<boolean>("has_api_key"),
  setApiKey: (key: string) => invoke<void>("set_api_key", { key }),
  testApiKey: () => invoke<void>("test_api_key"),

  summon: (source: string) => invoke<void>("summon", { source }),
  overlayMode: () => invoke<OverlayMode>("overlay_get_mode"),
  overlayExpand: () => invoke<void>("overlay_expand"),
  overlayDone: () => invoke<void>("overlay_done"),
  takeReminders: () => invoke<ReminderPayload[]>("take_reminders"),
  reminderAction: (p: ReminderPayload, action: "dismiss" | "snooze", minutes?: number) =>
    invoke<void>("reminder_action", { reminderId: p.reminderId, occKey: p.occKey, action, minutes: minutes ?? null }),
  reminderToast: (title: string, body: string) => invoke<void>("reminder_toast", { title, body }),
  /** Rejects with "future" for a year that hasn't come yet. */
  checklistGet: (year: number) => invoke<ChecklistView>("checklist_get", { year }),
  checklistYears: () => invoke<number[]>("checklist_years"),
  checklistAdd: (year: number, text: string) => invoke<ChecklistItem>("checklist_add", { year, text }),
  checklistSetDone: (id: string, done: boolean) => invoke<void>("checklist_set_done", { id, done }),
  checklistRemove: (id: string) => invoke<void>("checklist_remove", { id }),
  checklistOpen: (year: number) => invoke<void>("checklist_open", { year }),
  takeYearPrompt: () => invoke<YearPrompt | null>("take_year_prompt"),
  oracleShow: () => invoke<void>("oracle_show"),
  projectsGet: () => invoke<ProjectsBoard>("projects_get"),
  projectAdd: (name: string) => invoke<Project>("project_add", { name }),
  projectUpdate: (id: string, name: string, color: string) => invoke<void>("project_update", { id, name, color }),
  projectSetStatus: (id: string, status: ProjectStatus | null) => invoke<void>("project_set_status", { id, status }),
  projectRemove: (id: string) => invoke<void>("project_remove", { id }),
  /** Save where every card stands: four columns, top to bottom. */
  projectsArrange: (columns: ProjectEntry[][]) => invoke<void>("projects_arrange", { columns }),
  projectGroupAdd: (name: string, color: string) => invoke<ProjectGroup>("project_group_add", { name, color }),
  projectGroupUpdate: (id: string, name: string, color: string, folded: boolean) => invoke<void>("project_group_update", { id, name, color, folded }),
  /** Dissolves the group; its projects stay. */
  projectGroupRemove: (id: string) => invoke<void>("project_group_remove", { id }),
  productAdd: (name: string) => invoke<Product>("product_add", { name }),
  productUpdate: (id: string, name: string, status: ProductStatus) => invoke<void>("product_update", { id, name, status }),
  productSetNote: (id: string, note: string) => invoke<void>("product_set_note", { id, note }),
  productRemove: (id: string) => invoke<void>("product_remove", { id }),
  productsReorder: (ids: string[]) => invoke<void>("products_reorder", { ids }),
  /** `projectId` is a project's id, ELISE_LIST for her own list, or NORMAL_LIST for the Normal Checklist. */
  taskAdd: (projectId: string, text: string) => invoke<ProjectTask>("task_add", { projectId, text }),
  taskSetDone: (id: string, done: boolean) => invoke<void>("task_set_done", { id, done }),
  taskSetText: (id: string, text: string) => invoke<void>("task_set_text", { id, text }),
  taskRemove: (id: string) => invoke<void>("task_remove", { id }),
  tasksReorder: (projectId: string, ids: string[]) => invoke<void>("tasks_reorder", { projectId, ids }),
  tasksClearDone: (projectId: string) => invoke<void>("tasks_clear_done", { projectId }),
  /** The phone's door (Settings → Phone). */
  phoneStatus: () => invoke<PhoneStatus>("phone_status"),
  phoneEnable: (on: boolean) => invoke<PhoneStatus>("phone_enable", { on }),
  phoneCode: () => invoke<PhoneStatus>("phone_code"),
  phoneDisconnect: () => invoke<PhoneStatus>("phone_disconnect"),
  voiceListen: () => invoke<void>("voice_listen"),
  voiceCancel: (why = "") => invoke<void>("voice_cancel", { why }),
  voiceFinish: () => invoke<void>("voice_finish"),
  voiceStatus: () => invoke<VoiceStatus>("voice_status"),
  showCalendar: (settings = false) => invoke<void>("show_calendar", { settings }),
  stageSet: (on: boolean) => invoke<void>("stage_set", { on }),
  stageIsOn: () => invoke<boolean>("stage_is_on"),
  hideCalendar: () => invoke<void>("hide_calendar"),
  isCalendarVisible: () => invoke<boolean>("is_calendar_visible"),
  quit: () => invoke<void>("quit"),
};

/** The id of Elise's own task list. */
export const ELISE_LIST = "elise";
export const NORMAL_LIST = "normal";

export function on<T>(event: string, cb: (payload: T) => void): () => void {
  let un: UnlistenFn | null = null;
  let dead = false;
  listen<T>(event, (e) => cb(e.payload)).then((u) => {
    if (dead) u();
    else un = u;
  });
  return () => {
    dead = true;
    un?.();
  };
}

export function newSessionId() {
  return Math.random().toString(36).slice(2) + Date.now().toString(36);
}
