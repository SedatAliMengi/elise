/** Mirrors the Rust types (serde camelCase). Date-times are local "YYYY-MM-DDTHH:mm:ss". */

export type Freq = "daily" | "weekly" | "monthly" | "yearly";

export interface Recurrence {
  freq: Freq;
  interval: number;
  /** 0 = Monday … 6 = Sunday */
  byWeekday?: number[] | null;
  until?: string | null;
  count?: number | null;
}

export interface Reminder {
  id: string;
  offsetMin?: number | null;
  atTime?: string | null;
  at?: string | null;
  createdAt?: string | null;
}

export interface CalEvent {
  id: string;
  title: string;
  start: string;
  end?: string | null;
  allDay: boolean;
  location?: string | null;
  notes?: string | null;
  color?: string | null;
  recurrence?: Recurrence | null;
  exdates: string[];
  parentId?: string | null;
  reminders: Reminder[];
  createdAt?: string | null;
  updatedAt?: string | null;
}

export interface Occurrence {
  event: CalEvent;
  start: string;
  end: string;
}

export type Scope = "this" | "following" | "all";

export interface Settings {
  userName: string;
  voiceResponses: boolean;
  voiceRate: number;
  wakeWord: boolean;
  hotkey: string;
  hoverMode: boolean;
  hoverPos: [number, number] | null;
  autostart: boolean;
  defaultReminderTime: string;
  defaultEventMinutes: number;
  weekStartsMonday: boolean;
  time24h: boolean;
  followUp: boolean;
  /** Nihil mode: the whole app in red and black. Toggled by typing "nihil" to Elise. */
  nihil: boolean;
}

export interface CommandResult {
  kind: "done" | "answer" | "clarify" | "error";
  message: string;
  summary: string[];
  historyId: string | null;
}

export interface ReminderPayload {
  reminderId: string;
  occKey: string;
  eventId: string;
  title: string;
  start: string;
  allDay: boolean;
  location: string | null;
  missed: boolean;
}

export type OverlayMode = "hidden" | "compact" | "expanded" | "center";

export interface ChecklistItem {
  id: string;
  year: number;
  text: string;
  done: boolean;
  doneAt: string | null;
}

export interface ChecklistView {
  year: number;
  currentYear: number;
  items: ChecklistItem[];
  /** Add/remove: only the current year. */
  canEdit: boolean;
  /** Tick off: current and past years. */
  canTick: boolean;
}

/** Last day of the year: "Time to check your checklist". */
export interface YearPrompt {
  year: number;
  /** The PC was off on Dec 31; shown in early January instead. */
  missed: boolean;
}

export type EyeState = "appearing" | "idle" | "listening" | "thinking" | "speaking" | "error" | "vanishing" | "closed";

export interface PhoneStatus {
  enabled: boolean;
  paired: boolean;
  /** The code to type on the phone, while one is waiting. */
  code: string | null;
  /** When the phone was last here, and how. */
  last: string | null;
  way: "cable" | "wifi" | null;
  /** Why the connection couldn't be opened. */
  trouble: string | null;
}

export interface VoiceStatus {
  available: boolean;
  message: string;
}

export interface VoiceEvent {
  evt: "listening" | "level" | "transcribing" | "final" | "error";
  v?: number;
  text?: string;
  msg?: string;
}

/** One line of a project's (or Elise's own) task list. */
export interface ProjectTask {
  id: string;
  projectId: string;
  text: string;
  done: boolean;
}

export type ProjectStatus = "for_now" | "done";

export interface Project {
  id: string;
  name: string;
  color: string;
  /** A tag set and cleared at will: finished for now, fully finished, or none. */
  status: ProjectStatus | null;
  /** The group it is in, if any. */
  groupId: string | null;
  /** Its column (0–3) when not in a group; null until something is first moved. */
  col: number | null;
  position: number;
  tasks: ProjectTask[];
}

/** A named frame around some projects. Dissolving it keeps the projects. */
export interface ProjectGroup {
  id: string;
  name: string;
  color: string;
  folded: boolean;
  col: number | null;
  position: number;
}

/** One thing in a column of the Projects view: a project, or a group with its projects in order. */
export interface ProjectEntry {
  id: string;
  group: boolean;
  items: string[];
}

export type ProductStatus = "not_ready" | "live";

/** Something made to be sold or released: a name, one of two tags, and a free note. */
export interface Product {
  id: string;
  name: string;
  status: ProductStatus;
  note: string;
}

/** The Projects view: Elise's own list in the middle, the projects around her. */
export interface ProjectsBoard {
  elise: ProjectTask[];
  /** The "Normal Checklist" above Elise: everyday to-dos. */
  normal: ProjectTask[];
  projects: Project[];
  groups: ProjectGroup[];
  products: Product[];
}

// ---------- File sizes (Settings → Custom functions) ----------

export type StorageCat =
  | "games" | "videos" | "images" | "music" | "archives" | "installers"
  | "documents" | "development" | "apps" | "caches" | "system" | "other";

export interface StorageDrive {
  letter: string;
  total: number;
  free: number;
  removable: boolean;
}

export interface StorageItem {
  path: string;
  name: string;
  size: number;
  modified: number | null;
  category: StorageCat;
}

export interface StorageGame {
  name: string;
  launcher: string;
  path: string;
  size: number;
  appId: string | null;
  lastPlayed: number | null;
}

export interface StorageScan {
  finishedAt: number;
  durationMs: number;
  drives: StorageDrive[];
  scanned: string[];
  files: number;
  bytes: number;
  skipped: number;
  categories: { category: StorageCat; size: number; files: number }[];
  biggestFiles: StorageItem[];
  biggestFolders: StorageItem[];
  byCategory: Partial<Record<StorageCat, StorageItem[]>>;
  games: StorageGame[];
  hints: { text: string; size: number; category: StorageCat | null }[];
}

export interface StorageProgress {
  files: number;
  bytes: number;
  drive: string;
}
