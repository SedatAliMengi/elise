import type { Occurrence, ProductStatus, ProjectsBoard, ProjectTask } from "../../src/lib/types";

/**
 * What the phone keeps for when the laptop is out of reach: the last thing it
 * saw of everything (to read), and ideas and notes written meanwhile (to send
 * later). Only those two can wait: they add words and never undo the laptop's.
 */

/* ---------- the app around the page (phone/android), if there is one ---------- */
interface App {
  send(id: string, path: string, key: string, body: string): void;
  /** Written to the phone's disk before it returns: the browser's own storage may lag a few seconds. */
  keep(text: string): void;
  kept(): string;
  /** The connection to the laptop, from the code typed once. */
  key(): string;
  setKey(key: string): void;
}
declare global {
  interface Window {
    EliseApp?: App;
    eliseAnswer?: (id: string, status: number, body: string) => void;
  }
}
export const app = window.EliseApp;

/* ---------- last seen ---------- */
const SEEN = "elise-seen:";
const MOST = 40;

export function remember(name: string, args: object, value: unknown) {
  const k = SEEN + name + JSON.stringify(args);
  try {
    const keys = Object.keys(localStorage).filter((x) => x.startsWith(SEEN));
    if (!keys.includes(k) && keys.length >= MOST) for (const x of keys.filter((x) => x.includes("list_occurrences"))) localStorage.removeItem(x);
    localStorage.setItem(k, JSON.stringify(value));
  } catch {
    forget(); // full: start over rather than keep half
  }
}
export function recall<T>(name: string, args: object = {}): T | undefined {
  const v = localStorage.getItem(SEEN + name + JSON.stringify(args));
  if (v) return JSON.parse(v) as T;
  return name === "list_occurrences" ? (within(args as { from: string; to: string }) as T | undefined) : undefined;
}
/** Those days out of a longer stretch seen before. */
function within({ from, to }: { from: string; to: string }): Occurrence[] | undefined {
  const head = `${SEEN}list_occurrences`;
  for (const k of Object.keys(localStorage)) {
    if (!k.startsWith(head)) continue;
    const seen = JSON.parse(k.slice(head.length)) as { from: string; to: string };
    if (seen.from <= from && seen.to >= to) return (JSON.parse(localStorage.getItem(k)!) as Occurrence[]).filter((o) => o.start < to && (o.end ?? o.start) >= from);
  }
}
export function forget() {
  for (const k of Object.keys(localStorage)) if (k.startsWith(SEEN)) localStorage.removeItem(k);
}

/* ---------- waiting to be sent ---------- */
type Waiting =
  | { kind: "idea"; id: string; list: string; text: string }
  | { kind: "note"; id: string; product: string; name: string; status: ProductStatus; before: string; note: string };

const QUEUE = "elise-waiting";
export const WAIT = "wait:";
const read = (): Waiting[] => {
  try {
    return JSON.parse((app ? app.kept() : localStorage.getItem(QUEUE)) || "[]");
  } catch {
    return [];
  }
};
const write = (q: Waiting[]) => (app ? app.keep(JSON.stringify(q)) : localStorage.setItem(QUEUE, JSON.stringify(q)));
const newId = () => WAIT + Date.now().toString(36) + Math.random().toString(36).slice(2, 8);

export const anyWaiting = () => read().length > 0;

export function keepIdea(list: string, text: string): ProjectTask {
  const id = newId();
  write([...read(), { kind: "idea", id, list, text }]);
  return { id, text, done: false } as ProjectTask;
}
export const changeIdea = (id: string, text: string) => write(read().map((w) => (w.id === id && w.kind === "idea" ? { ...w, text } : w)));
export const dropIdea = (id: string) => write(read().filter((w) => w.id !== id));

/** False if the phone has never seen that product. */
export function keepNote(product: string, note: string): boolean {
  const q = read();
  const i = q.findIndex((w) => w.kind === "note" && w.product === product);
  if (i >= 0) {
    write(q.map((w, j) => (j === i ? { ...w, note } : w)) as Waiting[]);
    return true;
  }
  const p = recall<ProjectsBoard>("projects_get")?.products.find((x) => x.id === product);
  if (!p) return false;
  write([...q, { kind: "note", id: newId(), product, name: p.name, status: p.status, before: p.note, note }]);
  return true;
}

/** The board with what is waiting shown in its place. */
export function withWaiting(b: ProjectsBoard): ProjectsBoard {
  const q = read();
  if (!q.length) return b;
  const known = new Set(["elise", ...b.projects.map((p) => p.id)]);
  const more = (list: string, tasks: ProjectTask[]) => [
    ...tasks,
    ...q.flatMap((w) => (w.kind === "idea" && (known.has(w.list) ? w.list : "normal") === list ? [{ id: w.id, text: w.text, done: false } as ProjectTask] : [])),
  ];
  return {
    ...b,
    elise: more("elise", b.elise),
    normal: more("normal", b.normal),
    projects: b.projects.map((p) => ({ ...p, tasks: more(p.id, p.tasks) })),
    products: b.products.map((p) => {
      const w = q.find((x) => x.kind === "note" && x.product === p.id);
      return w?.kind === "note" ? { ...p, note: w.note } : p;
    }),
  };
}

/** What a note becomes if the laptop's changed meanwhile: both, never one over the other. */
export function joinNotes(before: string, laptop: string, phone: string): string {
  if (laptop === before || laptop === phone) return phone;
  return `${laptop}\n\nFrom the phone:\n${phone}`;
}

let sending = false;
/**
 * Sends what is waiting, oldest first. Each is crossed off only after Elise has
 * it. An answer can get lost on the way, so an idea already on the list isn't
 * added twice. Stops at the first sign of the laptop being gone again.
 */
export async function sendWaiting(ask: <T>(name: string, args?: object) => Promise<T>, gone: (e: unknown) => boolean) {
  if (sending || !anyWaiting()) return;
  sending = true;
  try {
    for (const { id } of read()) {
      try {
        const b = await ask<ProjectsBoard>("projects_get");
        // Read again: it may have been changed or deleted while waiting.
        const w = read().find((x) => x.id === id);
        if (!w) continue;
        if (w.kind === "idea") {
          const lists: Record<string, ProjectTask[]> = { elise: b.elise, normal: b.normal };
          for (const p of b.projects) lists[p.id] = p.tasks;
          // Its project was removed on the laptop: the Normal Checklist takes it.
          const list = lists[w.list] ? w.list : "normal";
          if (!lists[list].some((t) => !t.done && t.text === w.text.trim())) await ask("task_add", { projectId: list, text: w.text });
          const now = read().find((x) => x.id === id);
          if (now?.kind === "idea" && now.text !== w.text) continue; // changed while sending: goes again
          dropIdea(id);
        } else {
          let p = b.products.find((x) => x.id === w.product);
          if (!p) {
            p = await ask<ProjectsBoard["products"][number]>("product_add", { name: w.name });
            await ask("product_update", { id: p.id, name: w.name, status: w.status });
          }
          await ask("product_set_note", { id: p.id, note: joinNotes(w.before, p.note, w.note) });
          const now = read().find((x) => x.id === id);
          if (now?.kind === "note" && now.note !== w.note) write(read().map((x) => (x.id === id ? { ...w, note: now.note, before: w.note } : x)) as Waiting[]);
          else dropIdea(id);
        }
      } catch (e) {
        if (gone(e)) return;
        // Elise said no to this one: it stays here, the others go on.
      }
    }
  } finally {
    sending = false;
  }
}
