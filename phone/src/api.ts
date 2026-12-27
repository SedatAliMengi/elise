import type { CalEvent, ChecklistView, ProductStatus, ProjectsBoard, ProjectStatus, Scope } from "../../src/lib/types";
import { findTask, type Snapshot } from "./model";
import { occurrences } from "./recur";
import { change, changeNote, newId, store } from "./store";

/** What the screens ask for and do. Everything is answered by the phone's own copy, at once. */

const see = (): Snapshot => {
  const v = store.view();
  if (!v) throw new Error("Elise has to reach your laptop once first.");
  return v;
};
const withIds = (e: CalEvent): CalEvent => ({ ...e, reminders: e.reminders.map((r) => ({ ...r, id: r.id || newId() })) });
const has = (e: CalEvent, q: string) => [e.title, e.notes, e.location].some((t) => t?.toLowerCase().includes(q));

export const api = {
  listOccurrences: async (from: string, to: string) => occurrences(see().events, from, to),
  searchEvents: async (query: string): Promise<CalEvent[]> => {
    const q = query.trim().toLowerCase();
    if (!q) return [];
    return see()
      .events.filter((e) => has(e, q))
      .sort((a, b) => (a.start < b.start ? 1 : -1))
      .slice(0, 50);
  },
  createEvent: async (event: CalEvent) => change("create_event", { event: withIds({ ...event, id: newId() }) }),
  updateEvent: async (id: string, event: CalEvent, occStart: string | null, scope: Scope) => {
    // One evening split off a series gets reminders of its own.
    const split = scope !== "all" && !!occStart;
    const own = split ? { ...event, reminders: event.reminders.map((r) => ({ ...r, id: "" })) } : event;
    change("update_event", { id, newId: newId(), event: withIds(own), occStart, scope });
  },
  deleteEvent: async (id: string, occStart: string | null, scope: Scope) => change("delete_event", { id, occStart, scope }),

  projectsGet: async (): Promise<ProjectsBoard> => see().board,
  projectAdd: async (name: string) => change("project_add", { id: newId(), name }),
  projectSetStatus: async (id: string, status: ProjectStatus | null) => change("project_set_status", { id, status }),
  taskAdd: async (projectId: string, text: string) => change("task_add", { id: newId(), projectId, text }),
  taskSetDone: async (id: string, done: boolean) => change("task_set_done", { id, done }),
  taskSetText: async (id: string, text: string) => change("task_set_text", { id, projectId: findTask(see().board, id)?.projectId ?? "normal", text }),
  taskRemove: async (id: string) => change("task_remove", { id }),
  productAdd: async (name: string) => change("product_add", { id: newId(), name }),
  productUpdate: async (id: string, name: string, status: ProductStatus) => change("product_update", { id, name, status }),
  productSetNote: async (id: string, note: string) => {
    const p = see().board.products.find((x) => x.id === id);
    if (!p) throw new Error("That product no longer exists.");
    changeNote({ id, name: p.name, status: p.status, before: p.note, note });
  },

  checklistGet: async (year: number): Promise<ChecklistView> => {
    const currentYear = new Date().getFullYear();
    if (year > currentYear) throw new Error("future");
    return { year, currentYear, items: see().lists[year] ?? [], canEdit: year === currentYear, canTick: true };
  },
  checklistAdd: async (year: number, text: string) => change("checklist_add", { id: newId(), year, text }),
  checklistSetDone: async (id: string, done: boolean) => change("checklist_set_done", { id, done }),
  checklistRemove: async (id: string) => change("checklist_remove", { id }),
};

/** An error as a sentence. */
export const say = (e: unknown) => (e instanceof Error ? e.message : String(e));
