// Do the phone and the laptop agree?  node phone/test/same.mjs [seed]
// Makes hundreds of random changes on a phone copy (phone/src/model.ts, recur.ts), sends
// them to the practice Elise (made-up data) and compares what each side made of them:
// events, repeats, reminder times, lists. Starts the practice Elise itself.
import { spawn } from "node:child_process";
import { rmSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { rolldown } from "rolldown";

const root = fileURLToPath(new URL("../..", import.meta.url));
const out = `${root}/dist/test-model.mjs`;
const b = await rolldown({ input: { m: `${root}/phone/test/model-entry.ts` }, platform: "node" });
await b.write({ file: out, format: "esm" });
const { make, withWaiting, upcoming, ms, naive, starts } = await import(pathToFileURL(out));
rmSync(out);

const PORT = 14890;
const server = spawn("cargo", ["test", "--offline", "--lib", "phone_practice", "--", "--ignored", "--nocapture"], { cwd: `${root}/src-tauri`, env: { ...process.env, ELISE_PRACTICE_PORT: String(PORT) } });
const stop = () => server.kill();
process.on("exit", stop);
await new Promise((ok, no) => {
  server.stdout.on("data", (d) => String(d).includes("READY") && ok());
  server.on("exit", () => no(new Error("the practice Elise didn't start")));
});

let key = "";
const post = async (name, body) => {
  const r = await fetch(`http://localhost:${PORT}/api/${name}`, { method: "POST", headers: { Authorization: `Bearer ${key}` }, body: JSON.stringify(body) });
  const j = await r.json();
  if (!j.ok) throw new Error(j.error);
  return j.result;
};
key = await post("pair", { code: "123456" });

// A repeatable dice.
let seed = Number(process.argv[2] ?? 7);
const rnd = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
const int = (n) => Math.floor(rnd() * n);
const pick = (l) => l[int(l.length)];
const id = () => crypto.randomUUID();
const now = new Date();
const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
const DAY = 86400000;

function event() {
  const allDay = rnd() < 0.2;
  const start = today + (int(700) - 500) * DAY + (allDay ? 0 : int(96) * 900000);
  const freq = pick([null, "daily", "weekly", "monthly", "yearly"]);
  const end = pick(["never", "until", "count"]);
  return {
    id: id(), title: pick(["Gym", "Dentist ", " Şirket yemeği", "Pills"]), start: naive(start), end: allDay || rnd() < 0.1 ? null : naive(start + int(40) * 900000),
    allDay, location: pick([null, "Old Town"]), notes: null, color: "#d70000", parentId: null, exdates: [],
    recurrence: freq && {
      freq, interval: 1 + int(3), byWeekday: freq === "weekly" && rnd() < 0.7 ? [int(7), int(7), int(7)] : null,
      until: end === "until" ? naive(start + int(500) * DAY).slice(0, 10) : null, count: end === "count" ? 1 + int(60) : null,
    },
    reminders: Array.from({ length: int(3) }, () => pick([{ offsetMin: int(300) }, { offsetMin: int(4) * 1440, atTime: "08:30" }, { offsetMin: 1440 * int(3), atTime: null }, { at: naive(start - DAY) }])).map((r) => ({ id: id(), offsetMin: null, atTime: null, at: null, ...r })),
  };
}
function change(s) {
  const tasks = [...s.board.elise, ...s.board.normal, ...s.board.projects.flatMap((p) => p.tasks)];
  const year = now.getFullYear();
  const text = pick(["Bread", "  Süt al ", "x".repeat(400), "Call 📞"]);
  const r = rnd();
  if (r < 0.2) return ["create_event", { event: event() }];
  if (r < 0.6) {
    const e = pick(s.events);
    if (!e) return ["create_event", { event: event() }];
    const seen = starts(e, today - 600 * DAY, today + 500 * DAY);
    const occ = e.recurrence && seen.length ? pick(seen) : null;
    const scope = occ === null ? "all" : pick(["this", "following", "all"]);
    if (rnd() < 0.25) return ["delete_event", { id: e.id, occStart: occ && naive(occ), scope }];
    const at = (occ ?? ms(e.start)) + (rnd() < 0.5 ? 0 : (int(9) - 4) * 3600000 * (e.allDay ? 24 : 1));
    const fresh = rnd() < 0.3 ? { ...event(), exdates: e.exdates, allDay: e.allDay } : e;
    const changed = { ...fresh, id: e.id, parentId: e.parentId ?? null, start: naive(at), end: fresh.end ? naive(at + Math.max(0, ms(fresh.end) - ms(fresh.start))) : null, title: pick([e.title, "Moved"]) };
    if (scope !== "all") changed.reminders = changed.reminders.map((x) => ({ ...x, id: id() }));
    return ["update_event", { id: e.id, newId: id(), event: changed, occStart: occ && naive(occ), scope }];
  }
  if (r < 0.7) return ["task_add", { id: id(), projectId: pick(["elise", "normal", id(), ...s.board.projects.map((p) => p.id)]), text }];
  if (r < 0.75 && tasks.length) return ["task_set_done", { id: pick(tasks).id, done: rnd() < 0.5 }];
  if (r < 0.8 && tasks.length) {
    const t = pick(tasks);
    return ["task_set_text", { id: t.id, projectId: t.projectId, text }];
  }
  if (r < 0.84 && tasks.length) return ["task_remove", { id: pick(tasks).id }];
  if (r < 0.87) return ["project_set_status", { id: pick(s.board.projects).id, status: pick([null, "done", "for_now"]) }];
  if (r < 0.89 && s.board.projects.length < 24) return ["project_add", { id: id(), name: ` ${text}` }];
  if (r < 0.9 && s.board.products.length < 24) return ["product_add", { id: id(), name: text }];
  const p = pick(s.board.products);
  if (r < 0.92) return ["product_update", { id: p.id, name: text, status: pick(["live", "not_ready"]) }];
  if (r < 0.95) return ["product_set_note", { id: p.id, name: p.name, status: p.status, before: p.note, note: pick(["", " a\n\nb ", text]) }];
  const items = s.lists[year];
  if (r < 0.97 || !items.length) return ["checklist_add", { id: id(), year, text }];
  return rnd() < 0.7 ? ["checklist_set_done", { id: pick(items).id, done: rnd() < 0.5 }] : ["checklist_remove", { id: pick(items).id }];
}

const drop = new Set(["createdAt", "updatedAt", "doneAt"]);
const plain = (v) => (Array.isArray(v) ? v.map(plain) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).filter(([k, x]) => x != null && !drop.has(k)).sort().map(([k, x]) => [k, plain(x)])) : v);
const rems = (l) => l.map(({ id: _, ...r }) => JSON.stringify(plain(r))).sort();
const events = (s) => s.events.map((e) => ({ ...plain(e), reminders: rems(e.reminders) })).sort((a, b) => (a.id < b.id ? -1 : 1));
const same = (what, a, b) => {
  const [x, y] = [JSON.stringify(a, null, 1).split("\n"), JSON.stringify(b, null, 1).split("\n")];
  const i = x.findIndex((l, n) => l !== y[n]);
  if (i < 0 && x.length === y.length) return;
  console.error(`DIFFERENT ${what} (phone / laptop):\n${x.slice(Math.max(0, i - 12), i + 4).join("\n")}\n---\n${y.slice(Math.max(0, i - 12), i + 4).join("\n")}`);
  process.exit(1);
};

let { snapshot, rev } = await post("sync", { rev: null, ops: [] });
let made = 0;
let compared = 0;
for (let round = 0; round < 60; round++) {
  const phone = structuredClone(snapshot);
  const ops = [];
  for (let i = 0; i < 12; i++) {
    const [name, args] = structuredClone(change(phone));
    const op = { op: id(), at: Math.floor(Date.now() / 1000), name, args };
    make(phone, structuredClone(op));
    ops.push(op);
  }
  same("replay", plain(withWaiting(snapshot, ops)), plain(phone));
  const r = await post("sync", { rev, ops });
  if (r.done.length !== ops.length || r.notes.length) same("answer", [], r.notes);
  same("events", events(phone), events(r.snapshot));
  same("board", plain(phone.board), plain(r.snapshot.board));
  same("yearly lists", plain(phone.lists), plain(r.snapshot.lists));
  // The laptop's clock is a moment behind or ahead of this one: leave the first two minutes out.
  const at = new Date();
  const t = Date.UTC(at.getFullYear(), at.getMonth(), at.getDate(), at.getHours(), at.getMinutes()) + 120000;
  const laptop = r.snapshot.reminders.list.filter((x) => ms(x.fire) > t);
  const mine = upcoming(phone.events, phone.prefs.defaultReminderTime, t - 120000).filter((x) => ms(x.fire) > t);
  // Both stop after the 300 nearest; on the last moment itself either may have taken another one.
  const last = Math.min(...[laptop, mine].map((l) => (l.length > 290 ? ms(l.at(-1).fire) : Infinity)));
  const cut = (l) => rems(l.filter((x) => ms(x.fire) < last));
  same("reminders", cut(mine), cut(laptop));
  compared += cut(mine).length;
  made += ops.length;
  ({ snapshot, rev } = r);
  // Start small again now and then, so single repeats aren't drowned by the many.
  if (snapshot.events.length > 25) {
    const wipe = snapshot.events.map((e) => ({ op: id(), at: Math.floor(Date.now() / 1000), name: "delete_event", args: { id: e.id, occStart: null, scope: "all" } }));
    ({ snapshot, rev } = await post("sync", { rev, ops: wipe }));
  }
}
console.log(`SAME after ${made} changes, ${compared} reminder times compared`);
process.exit(0);
