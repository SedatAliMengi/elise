import { make, type Changes, type Name, type Op, type Snapshot, withWaiting } from "./model";
import { ms, upcoming } from "./recur";
import { toNaive } from "../../src/lib/dates";

/**
 * The phone's own copy of everything, the changes the laptop hasn't got yet, and
 * the exchange between the two. In the Android app the keeping and sending is the
 * app's (phone/android: Store.java, Sync.java), which also does it with the page
 * closed; in a browser the stand-in at the bottom does.
 */

interface App {
  /** Both answer through eliseAnswer(id, status, body). Status 0: nobody there. */
  pair(id: string, code: string): void;
  sync(id: string): void;
  key(): string;
  snapshot(): string;
  queue(): string;
  /** Adds a change; returns the store's new stamp. On disk before it returns. */
  push(op: string): number;
  /** Puts a change in the place of a waiting one; 0 if that one is already on its way. */
  swap(old: string, op: string): number;
  /** Goes up with every write, also by the app itself in the background. */
  stamp(): number;
  /** The reminders to come, while the laptop hasn't worked them out itself. */
  remind(list: string): void;
  /** What the laptop had to say about changes it left out. */
  notes(): string;
  clearNotes(): void;
  /** Ideas and notes kept by the first version of the app. */
  kept?(): string;
  keep?(text: string): void;
}
declare global {
  interface Window {
    EliseApp?: App;
    eliseAnswer?: (id: string, status: number, body: string) => void;
  }
}
const app: App = window.EliseApp ?? browser();

/* ---------- what the screens read ---------- */

let stamp = -1;
let base: Snapshot | null = null;
let waiting: Op[] = [];
let view: Snapshot | null = null;
/** Goes up when anything on screen may have changed. */
let version = 0;
/** Is the laptop there? null: not tried yet. */
let near: boolean | null = null;
const watchers = new Set<() => void>();
const changed = () => {
  version++;
  watchers.forEach((w) => w());
};

export const store = {
  watch: (cb: () => void) => {
    watchers.add(cb);
    return () => void watchers.delete(cb);
  },
  version: () => version,
  view: () => view,
  near: () => near,
  waiting: () => waiting.length,
  paired: () => app.key() !== "",
  notes: (): string[] => JSON.parse(app.notes() || "[]"),
  clearNotes: () => {
    app.clearNotes();
    changed();
  },
};

function load() {
  if (stamp === app.stamp()) return;
  stamp = app.stamp();
  const s = app.snapshot();
  base = s ? JSON.parse(s) : null;
  waiting = JSON.parse(app.queue() || "[]");
  view = base && withWaiting(base, waiting);
  if (waiting.length) remind();
  changed();
}

function remind() {
  if (!view) return;
  const { defaultReminderTime, time24h } = view.prefs;
  app.remind(JSON.stringify({ h24: time24h, list: upcoming(view.events, defaultReminderTime, ms(toNaive(new Date()))) }));
}

export const newId = () => crypto.randomUUID();
const op = <N extends Name>(name: N, args: Changes[N]): Op<N> => ({
  op: newId(),
  // Never before the change it follows, even if the clock was set back.
  at: Math.max(Math.floor(Date.now() / 1000), waiting.at(-1)?.at ?? 0),
  name,
  args,
});

/** Makes a change here, now, and sends it when the laptop is there. Throws a sentence if it can't be made. */
export function change<N extends Name>(name: N, args: Changes[N]) {
  if (!view) throw new Error("Elise has to reach your laptop once first.");
  const o = op(name, args);
  const next = structuredClone(view);
  make(next, o);
  wrote(app.push(JSON.stringify(o)), next, () => waiting.push(o));
}

/** A note is saved every time the typing pauses: only its last words need to travel. */
export function changeNote(args: Changes["product_set_note"]) {
  const last = waiting.filter((o) => "id" in o.args && o.args.id === args.id).at(-1) as Op<"product_set_note"> | undefined;
  if (!view || last?.name !== "product_set_note") return change("product_set_note", args);
  const o = op("product_set_note", { ...args, before: last.args.before });
  const n = app.swap(last.op, JSON.stringify(o));
  if (!n) return change("product_set_note", args);
  const next = structuredClone(view);
  make(next, o);
  wrote(n, next, () => {
    waiting = [...waiting.filter((x) => x !== last), o];
  });
}

function wrote(n: number, next: Snapshot, note: () => void) {
  if (n === stamp + 1) {
    stamp = n;
    note();
    view = next;
    remind();
    changed();
  } else load(); // the app wrote something meanwhile: read it all
  window.setTimeout(sync, 250);
}

/* ---------- the laptop ---------- */

const asked = new Map<string, (a: { status: number; body: string }) => void>();
let count = 0;
window.eliseAnswer = (id, status, body) => {
  asked.get(id)?.({ status, body });
  asked.delete(id);
};
const ask = (go: (id: string) => void) =>
  new Promise<{ status: number; body: string }>((done) => {
    const id = String(++count);
    asked.set(id, done);
    go(id);
  });

let running: Promise<void> | null = null;
/** One exchange with the laptop: ours there, theirs here. */
export function sync(): Promise<void> {
  running ??= (async () => {
    if (!store.paired()) return;
    const { status } = await ask((id) => app.sync(id));
    const was = near;
    near = status === 200;
    load();
    if (near !== was || status === 401) changed();
  })().finally(() => {
    running = null;
  });
  return running;
}

export async function pair(code: string) {
  const { status, body } = await ask((id) => app.pair(id, code));
  if (status !== 200) throw new Error(status ? body : "I can't reach your laptop. Plug the phone into it, with Elise running.");
  changed();
  await sync();
}

/* ---------- from the first version of the app ---------- */

type Old =
  | { kind: "idea"; list: string; text: string }
  | { kind: "note"; product: string; name: string; status: Changes["product_set_note"]["status"]; before: string; note: string };

function bringOver() {
  for (const k of Object.keys(localStorage)) if (k.startsWith("elise-seen:")) localStorage.removeItem(k);
  const old = app.kept?.();
  if (!old) return;
  for (const w of JSON.parse(old) as Old[]) {
    const o =
      w.kind === "idea"
        ? op("task_add", { id: newId(), projectId: w.list, text: w.text })
        : op("product_set_note", { id: w.product, name: w.name, status: w.status, before: w.before, note: w.note });
    app.push(JSON.stringify(o));
  }
  app.keep!("");
}

bringOver();
load();

/* ---------- a browser instead of the app: `npm run phone` ---------- */

function browser(): App {
  const get = (k: string) => localStorage.getItem(`elise-${k}`) ?? "";
  let n = 1;
  let sending = new Set<string>();
  const set = (k: string, v: string) => {
    localStorage.setItem(`elise-${k}`, v);
    return ++n;
  };
  const queue = (): Op[] => JSON.parse(get("queue") || "[]");
  const post = async (name: string, body: object) => {
    try {
      const r = await fetch(`/api/${name}`, { method: "POST", headers: { "Content-Type": "application/json", Authorization: `Bearer ${get("key")}` }, body: JSON.stringify(body) });
      return { status: r.status, j: await r.json() };
    } catch {
      return { status: 0, j: null };
    }
  };
  return {
    key: () => get("key"),
    snapshot: () => get("snapshot"),
    queue: () => get("queue"),
    stamp: () => n,
    push: (o) => set("queue", JSON.stringify([...queue(), JSON.parse(o)])),
    swap: (old, o) => (sending.has(old) || !queue().some((x) => x.op === old) ? 0 : set("queue", JSON.stringify([...queue().filter((x) => x.op !== old), JSON.parse(o)]))),
    remind: (l) => localStorage.setItem("elise-reminders", l),
    notes: () => get("notes"),
    clearNotes: () => localStorage.removeItem("elise-notes"),
    pair: async (id, code) => {
      const { status, j } = await post("pair", { code });
      if (j?.ok) set("key", j.result);
      window.eliseAnswer!(id, j && !j.ok ? 400 : status, j?.error ?? "");
    },
    sync: async (id) => {
      const ops = queue();
      sending = new Set(ops.map((o) => o.op));
      const { status, j } = await post("sync", { rev: get("rev"), ops });
      sending.clear();
      if (status === 401) for (const k of ["key", "snapshot", "rev"]) set(k, "");
      if (j?.ok) {
        const r = j.result as { done: string[]; notes: string[]; rev: string; snapshot: Snapshot | null };
        if (r.done.length) set("queue", JSON.stringify(queue().filter((o) => !r.done.includes(o.op))));
        if (r.notes.length) set("notes", JSON.stringify([...store.notes(), ...r.notes]));
        if (r.snapshot) set("snapshot", JSON.stringify(r.snapshot));
        localStorage.setItem("elise-rev", r.rev);
      }
      window.eliseAnswer!(id, j && !j.ok && status === 200 ? 500 : status, "");
    },
  };
}
