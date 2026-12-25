import type {
  CalEvent,
  ChecklistItem,
  ChecklistView,
  Occurrence,
  Product,
  ProductStatus,
  Project,
  ProjectsBoard,
  ProjectStatus,
  ProjectTask,
  Scope,
} from "../../src/lib/types";
import { toNaive } from "../../src/lib/dates";
import { app, changeIdea, dropIdea, forget, keepIdea, keepNote, recall, remember, sendWaiting, WAIT, withWaiting } from "./offline";

/**
 * The phone's line to the running Elise: src-tauri/src/phone.rs answers. In the
 * Android app the page can't reach the laptop itself; the app carries it.
 */

const KEY = "elise-phone-key";
export const OFFLINE = "I can't reach your laptop. Is it on, with Elise running?";

export interface ElisePrefs {
  now: string;
  /** Goes up whenever anything in Elise changes, on the laptop or here. */
  rev: number;
  /** The laptop is in Nihil mode: so is the phone. */
  nihil: boolean;
  defaultReminderTime: string;
  defaultEventMinutes: number;
  weekStartsMonday: boolean;
  time24h: boolean;
}

let key = app ? app.key() : (localStorage.getItem(KEY) ?? "");
let onKey: (paired: boolean) => void = () => {};
export const isPaired = () => key !== "";
export const watchPairing = (cb: (paired: boolean) => void) => {
  onKey = cb;
};
function setKey(k: string) {
  key = k;
  if (app) app.setKey(k);
  else if (k) localStorage.setItem(KEY, k);
  else localStorage.removeItem(KEY);
  onKey(k !== "");
}

interface Answer {
  status: number;
  body: string;
}
const waiting = new Map<string, (a: Answer) => void>();
let count = 0;
window.eliseAnswer = (id, status, body) => {
  waiting.get(id)?.({ status, body });
  waiting.delete(id);
};
/** Status 0: nobody answered. */
async function post(name: string, body: string): Promise<Answer> {
  if (app) {
    const id = String(++count);
    return new Promise((done) => {
      waiting.set(id, done);
      app!.send(id, `/api/${name}`, key, body);
    });
  }
  try {
    const r = await fetch(`/api/${name}`, { method: "POST", headers: { "Content-Type": "application/json", Authorization: `Bearer ${key}` }, body });
    return { status: r.status, body: await r.text() };
  } catch {
    return { status: 0, body: "" };
  }
}

/** The last try didn't reach the laptop: don't make every press wait for the next one. */
let away = false;
export const isOffline = (e: unknown) => say(e) === OFFLINE;

async function call<T>(name: string, args: object = {}): Promise<T> {
  const used = key;
  const r = await post(name, JSON.stringify(args));
  if (r.status === 401) {
    if (used === key) {
      forget();
      setKey("");
    }
    throw new Error("This phone isn't connected any more.");
  }
  let j: { ok: boolean; result: T; error: string } | null = null;
  try {
    j = JSON.parse(r.body);
  } catch {
    // not Elise, or cut off halfway
  }
  away = !j;
  if (!j) throw new Error(OFFLINE);
  if (!j.ok) throw new Error(j.error);
  return j.result;
}

/** Reads what can be read without the laptop too: then it is what was last seen. */
async function look<T>(name: string, args: object = {}): Promise<T> {
  const old = away ? recall<T>(name, args) : undefined;
  if (old !== undefined) return old;
  try {
    const v = await call<T>(name, args);
    remember(name, args, v);
    return v;
  } catch (e) {
    const seen = isOffline(e) ? recall<T>(name, args) : undefined;
    if (seen === undefined) throw e;
    return seen;
  }
}

export const pair = async (code: string) => setKey(await call<string>("pair", { code }));

export const api = {
  /** Also the moment to send what was written while the laptop was away. */
  state: async () => {
    const s = await call<ElisePrefs>("state");
    remember("state", {}, s);
    await sendWaiting(call, isOffline);
    return s;
  },
  lastState: () => {
    const s = recall<ElisePrefs>("state");
    return s ? { ...s, now: toNaive(new Date()) } : null;
  },
  listOccurrences: (from: string, to: string) => look<Occurrence[]>("list_occurrences", { from, to }),
  searchEvents: (query: string) => call<CalEvent[]>("search_events", { query }),
  createEvent: (event: CalEvent) => call<CalEvent>("create_event", { event }),
  updateEvent: (id: string, event: CalEvent, occStart: string | null, scope: Scope) => call<CalEvent>("update_event", { id, event, occStart, scope }),
  deleteEvent: (id: string, occStart: string | null, scope: Scope) => call<null>("delete_event", { id, occStart, scope }),

  projectsGet: async () => withWaiting(await look<ProjectsBoard>("projects_get")),
  projectAdd: (name: string) => call<Project>("project_add", { name }),
  projectSetStatus: (id: string, status: ProjectStatus | null) => call<null>("project_set_status", { id, status }),
  /** An idea is never refused: without the laptop it waits on the phone. */
  taskAdd: async (projectId: string, text: string) => {
    if (away) return keepIdea(projectId, text);
    try {
      return await call<ProjectTask>("task_add", { projectId, text });
    } catch (e) {
      if (isOffline(e)) return keepIdea(projectId, text);
      throw e;
    }
  },
  taskSetDone: async (id: string, done: boolean) => {
    if (id.startsWith(WAIT)) throw new Error("You can tick this once your laptop has it.");
    return call<null>("task_set_done", { id, done });
  },
  taskSetText: async (id: string, text: string) => (id.startsWith(WAIT) ? changeIdea(id, text) : call<null>("task_set_text", { id, text })),
  taskRemove: async (id: string) => (id.startsWith(WAIT) ? dropIdea(id) : call<null>("task_remove", { id })),
  productAdd: (name: string) => call<Product>("product_add", { name }),
  productUpdate: (id: string, name: string, status: ProductStatus) => call<null>("product_update", { id, name, status }),
  productSetNote: async (id: string, note: string) => {
    if (away && keepNote(id, note)) return;
    try {
      await call<null>("product_set_note", { id, note });
    } catch (e) {
      if (!isOffline(e) || !keepNote(id, note)) throw e;
    }
  },

  checklistGet: (year: number) => look<ChecklistView>("checklist_get", { year }),
  checklistYears: () => call<number[]>("checklist_years"),
  checklistAdd: (year: number, text: string) => call<ChecklistItem>("checklist_add", { year, text }),
  checklistSetDone: (id: string, done: boolean) => call<null>("checklist_set_done", { id, done }),
  checklistRemove: (id: string) => call<null>("checklist_remove", { id }),
};

/** An error as a sentence. */
export const say = (e: unknown) => (e instanceof Error ? e.message : String(e));
