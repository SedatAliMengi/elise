import type { CalEvent, ChecklistItem, ProductStatus, ProjectsBoard, ProjectStatus, ProjectTask, Scope } from "../../src/lib/types";
import { type Coming, DAY, dateOf, dayOf, ms, naive, starts } from "./recur";

/**
 * Elise's data on the phone, and what each change does to it. The laptop makes
 * the same change for real when it arrives there (src-tauri/src/phone_sync.rs)
 * and sends back the result, so a difference here corrects itself.
 */

export interface Prefs {
  /** The laptop is in Nihil mode: so is the phone. */
  nihil: boolean;
  defaultReminderTime: string;
  defaultEventMinutes: number;
  weekStartsMonday: boolean;
  time24h: boolean;
}

export interface Snapshot {
  prefs: Prefs;
  events: CalEvent[];
  board: ProjectsBoard;
  /** The yearly checklists, by year. */
  lists: Record<string, ChecklistItem[]>;
  reminders: { h24: boolean; list: Coming[] };
}

/** Every change there is, with what it needs. */
export interface Changes {
  create_event: { event: CalEvent };
  update_event: { id: string; newId: string; event: CalEvent; occStart: string | null; scope: Scope };
  delete_event: { id: string; occStart: string | null; scope: Scope };
  project_add: { id: string; name: string };
  project_set_status: { id: string; status: ProjectStatus | null };
  task_add: { id: string; projectId: string; text: string };
  task_set_done: { id: string; done: boolean };
  task_set_text: { id: string; projectId: string; text: string };
  task_remove: { id: string };
  product_add: { id: string; name: string };
  product_update: { id: string; name: string; status: ProductStatus };
  /** Name and tag too: a product removed on the laptop comes back with its new note. */
  product_set_note: { id: string; name: string; status: ProductStatus; before: string; note: string };
  checklist_add: { id: string; year: number; text: string };
  checklist_set_done: { id: string; done: boolean };
  checklist_remove: { id: string };
}
export type Name = keyof Changes;
export interface Op<N extends Name = Name> {
  op: string;
  /** When it was made, UTC seconds: the newer change wins. */
  at: number;
  name: N;
  args: Changes[N];
}

/* The laptop's limits (projects.rs), so a refusal is said right away, not hours later. */
const COLORS = ["#b44cff", "#ff4f6d", "#22b8cf", "#f2a93b", "#4cd6a0", "#5b6cff", "#ff4f8b", "#c9c6d8"];
const clean = (text: string, most: number, empty: string) => {
  const t = text.trim();
  if (!t) throw new Error(empty);
  return [...t].slice(0, most).join("");
};
const ADD = "Write something to add.";

const lists = (b: ProjectsBoard): ProjectTask[][] => [b.elise, b.normal, ...b.projects.map((p) => p.tasks)];
export const findTask = (b: ProjectsBoard, id: string) =>
  lists(b)
    .flat()
    .find((t) => t.id === id);

type Doers = { [N in Name]: (s: Snapshot, a: Changes[N]) => void };
const DO: Doers = {
  create_event: (s, { event }) => {
    s.events.push(tidy({ ...event, parentId: null }));
  },
  update_event: edit,
  delete_event: (s, { id, occStart, scope }) => {
    const i = s.events.findIndex((e) => e.id === id);
    const series = s.events[i];
    if (!series) return;
    const occ = ms(occStart ?? series.start);
    if (whole(series, occ, scope)) s.events.splice(i, 1);
    else if (scope === "this") series.exdates.push(dateOf(occ));
    else endBefore(series, occ);
  },

  project_add: (s, { id, name }) => {
    const p = s.board.projects;
    const n = clean(name, 40, "Give the project a name.");
    if (p.length >= 24) throw new Error("At most 24 projects fit around Elise.");
    const position = Math.max(0, ...p.map((x) => x.position), ...s.board.groups.map((g) => g.position)) + 1;
    p.push({ id, name: n, color: COLORS[p.length % COLORS.length], status: null, groupId: null, col: null, position, tasks: [] });
  },
  project_set_status: (s, { id, status }) => {
    const p = s.board.projects.find((x) => x.id === id);
    if (p) p.status = status;
  },
  task_add: (s, { id, projectId, text }) => {
    const b = s.board;
    const project = b.projects.find((p) => p.id === projectId);
    const list = projectId === "elise" ? b.elise : (project?.tasks ?? b.normal);
    list.push({ id, projectId: projectId === "elise" || project ? projectId : "normal", text: clean(text, 300, ADD), done: false });
  },
  task_set_done: (s, { id, done }) => {
    const t = findTask(s.board, id);
    if (t) t.done = done;
  },
  task_set_text: (s, { id, text }) => {
    const words = clean(text, 300, "A task cannot be empty.");
    const t = findTask(s.board, id);
    if (t) t.text = words;
  },
  task_remove: (s, { id }) => {
    for (const l of lists(s.board)) {
      const i = l.findIndex((t) => t.id === id);
      if (i >= 0) l.splice(i, 1);
    }
  },
  product_add: (s, { id, name }) => {
    const n = clean(name, 40, "Give the product a name.");
    if (s.board.products.length >= 24) throw new Error("At most 24 products.");
    s.board.products.push({ id, name: n, status: "not_ready", note: "" });
  },
  product_update: (s, { id, name, status }) => {
    const n = clean(name, 40, "Give the product a name.");
    const p = s.board.products.find((x) => x.id === id);
    if (p) Object.assign(p, { name: n, status });
  },
  product_set_note: (s, { id, name, status, note }) => {
    const p = s.board.products.find((x) => x.id === id);
    if (p) p.note = note;
    else s.board.products.push({ id, name, status, note });
  },

  checklist_add: (s, { id, year, text }) => {
    (s.lists[year] ??= []).push({ id, year, text: clean(text, 300, ADD), done: false, doneAt: null });
  },
  checklist_set_done: (s, { id, done }) => {
    for (const l of Object.values(s.lists)) for (const i of l) if (i.id === id) i.done = done;
  },
  checklist_remove: (s, { id }) => {
    for (const y of Object.keys(s.lists)) s.lists[y] = s.lists[y].filter((i) => i.id !== id);
  },
};

/** Makes a change to this copy; the change itself stays as it is. Throws a sentence if it can't be made. */
export const make = <N extends Name>(s: Snapshot, op: Op<N>) => DO[op.name](s, structuredClone(op.args));

/** The laptop's state with what it hasn't got yet on top. */
export function withWaiting(s: Snapshot, waiting: Op[]): Snapshot {
  const copy = structuredClone(s);
  for (const op of waiting)
    try {
      make(copy, op);
    } catch {
      // It no longer fits the newer state; the laptop decides, and says so.
    }
  return copy;
}

/* ---------- events: src-tauri/src/events.rs, on the phone ---------- */

const before = (series: CalEvent, occ: number) => starts({ ...series, exdates: [] }, ms(series.start) - DAY, occ).length;
const whole = (series: CalEvent, occ: number, scope: Scope) => !series.recurrence || scope === "all" || (scope === "following" && before(series, occ) === 0);

const tidy = (e: CalEvent): CalEvent => ({ ...e, title: e.title.trim(), end: e.end && e.end >= e.start ? e.end : null });

/** Ends a series the day before; says how many occurrences it keeps, if it counts them. */
function endBefore(series: CalEvent, occ: number): number | null {
  const r = series.recurrence!;
  if (r.count != null) {
    r.count = before(series, occ);
    return r.count;
  }
  const last = dateOf(dayOf(occ) - DAY);
  r.until = r.until && r.until < last ? r.until : last;
  return null;
}

function edit(s: Snapshot, { id, newId, event, occStart, scope }: Changes["update_event"]) {
  const i = s.events.findIndex((e) => e.id === id);
  const series = s.events[i];
  if (!series) {
    s.events.push(tidy({ ...event, id: newId, parentId: null, recurrence: scope === "this" ? null : event.recurrence }));
    return;
  }
  const occ = ms(occStart ?? series.start);
  const next = { ...event };
  if (whole(series, occ, scope)) {
    next.id = series.id;
    next.parentId = series.parentId;
    if (series.recurrence) {
      const start = ms(series.start) + ms(event.start) - occ;
      next.start = naive(start);
      next.end = event.end ? naive(start + ms(event.end) - ms(event.start)) : null;
      if (next.recurrence) next.exdates = series.exdates;
    }
    s.events[i] = tidy(next);
    return;
  }
  next.id = newId;
  if (scope === "this") {
    series.exdates.push(dateOf(occ));
    next.recurrence = null;
    next.parentId = series.id;
  } else {
    const all = series.recurrence!.count;
    const kept = endBefore(series, occ);
    if (kept !== null && next.recurrence) next.recurrence.count = Math.max(1, all! - kept);
    next.exdates = series.exdates.filter((d) => d >= next.start.slice(0, 10));
    next.parentId = null;
  }
  s.events.push(tidy(next));
}
