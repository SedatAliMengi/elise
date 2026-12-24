// End-to-end test of elise-mcp.mjs against the REAL door of a running Elise. No dependencies.
// Run: ELISE_CONNECTOR_FILE=<path to connector.json> node connector/test-e2e.mjs
//
// It adds one made-up event tomorrow at 03:15 (no reminders), moves it, deletes it, undoes the
// delete and finally removes it again, so the calendar ends as it started. The projects check
// only reads.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SERVER = path.join(HERE, "elise-mcp.mjs");

const file = process.env.ELISE_CONNECTOR_FILE;
if (!file || !existsSync(file)) {
  console.error(
    "test-e2e needs a running Elise: set ELISE_CONNECTOR_FILE to the discovery file her door wrote " +
      "(for example <home>/.elise/connector.json)." + (file ? ` Not found: ${file}` : ""),
  );
  process.exit(2);
}

// ---------- MCP client over stdio ----------

const child = spawn(process.execPath, [SERVER], { env: process.env, stdio: ["pipe", "pipe", "pipe"] });
const waiting = new Map();
let nextId = 1;
let stderr = "";
let buf = "";
child.stdout.setEncoding("utf8");
child.stdout.on("data", (d) => {
  buf += d;
  let nl;
  while ((nl = buf.indexOf("\n")) >= 0) {
    const line = buf.slice(0, nl);
    buf = buf.slice(nl + 1);
    if (!line.trim()) continue;
    try {
      const msg = JSON.parse(line);
      const w = waiting.get(msg.id);
      waiting.delete(msg.id);
      if (w) w(msg);
    } catch {
      console.log(`FAIL  stdout carried something that is not JSON: ${line}`);
      failed++;
    }
  }
});
child.stderr.setEncoding("utf8");
child.stderr.on("data", (d) => (stderr += d));

function request(method, params, ms = 15000) {
  const id = nextId++;
  let t;
  const p = Promise.race([
    new Promise((r) => waiting.set(id, r)),
    new Promise((_, rej) => (t = setTimeout(() => rej(new Error(`no reply to ${method}`)), ms))),
  ]).finally(() => clearTimeout(t));
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  return p;
}
const call = (name, args = {}) => request("tools/call", { name, arguments: args });
const textOf = (reply) => reply?.result?.content?.[0]?.text ?? "";
const good = (reply) => reply?.result?.isError === false && textOf(reply).length > 0;

// ---------- checks ----------

let failed = 0;
let passed = 0;
function check(name, cond, detail) {
  if (cond) {
    passed++;
    console.log(`PASS  ${name}`);
  } else {
    failed++;
    console.log(`FAIL  ${name}${detail !== undefined ? `\n      ${typeof detail === "string" ? detail : JSON.stringify(detail)}` : ""}`);
  }
  return !!cond;
}

function dayAfter(date) {
  const [y, m, d] = date.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + 1)).toISOString().slice(0, 10);
}

/** The id on the line of `text` that names `title` (lines look like "id=<id> | <title> | ..."). */
function idOf(text, title) {
  const line = text.split("\n").find((l) => l.includes(title));
  const m = line && /id=([^\s|]+)/.exec(line);
  return m ? m[1] : null;
}

async function main() {
  const title = `Connector test ${Math.random().toString(36).slice(2, 8)}`;
  let eventId = null;
  let exists = false; // whether the test event is in the calendar right now
  let r;
  try {
    r = await request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "elise-e2e", version: "0" } });
    check("initialize", r.result?.serverInfo?.name === "elise", r);
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
    r = await request("tools/list", {});
    check("tools/list: 10 tools", r.result?.tools?.length === 10, r);

    r = await call("elise_context");
    const ctx = textOf(r);
    const now = /Now: (\d{4}-\d{2}-\d{2})T\d{2}:\d{2}:\d{2}/.exec(ctx);
    if (!check("elise_context: text contains 'Now:'", good(r) && !!now, r)) throw new Error("cannot go on without the date");
    const tomorrow = dayAfter(now[1]);
    check("elise_context: lists tomorrow by weekday", ctx.includes(`${tomorrow} (tomorrow)`), ctx.slice(0, 400));

    r = await call("elise_create_event", {
      title,
      start: `${tomorrow}T03:15:00`,
      end: `${tomorrow}T03:45:00`,
      notes: "Made by connector/test-e2e.mjs; safe to delete.",
      reminders: [],
    });
    exists = good(r);
    check("elise_create_event: created, with a change line", exists && textOf(r).includes(title) && textOf(r).includes("\n"), r);

    r = await call("elise_find_events", { query: title, from: tomorrow, to: tomorrow });
    eventId = idOf(textOf(r), title);
    if (!check("elise_find_events: sees the new event at 03:15", good(r) && !!eventId && textOf(r).includes(`${tomorrow}T03:15:00`), r)) {
      throw new Error("cannot go on without the event id");
    }

    r = await call("elise_update_event", { event_id: eventId, start: `${tomorrow}T04:15:00`, end: `${tomorrow}T04:45:00` });
    check("elise_update_event: accepted", good(r), r);
    r = await call("elise_find_events", { query: title, from: tomorrow, to: tomorrow });
    check("elise_update_event: the event is now at 04:15", textOf(r).includes(`${tomorrow}T04:15:00`) && !textOf(r).includes(`${tomorrow}T03:15:00`), r);

    r = await call("elise_delete_event", { event_id: eventId });
    check("elise_delete_event: accepted", good(r), r);
    if (good(r)) exists = false;
    r = await call("elise_find_events", { query: title, from: tomorrow, to: tomorrow });
    check("elise_delete_event: the event is gone", r.result?.isError === false && !textOf(r).includes(title), r);

    r = await call("elise_delete_event", { event_id: eventId });
    check("deleting it again: an error from Elise, not a crash", r.result?.isError === true && textOf(r).length > 0, r);

    r = await call("elise_undo");
    check("elise_undo: says what was undone", good(r) && !/nothing to undo/i.test(textOf(r)), r);
    r = await call("elise_find_events", { query: title, from: tomorrow, to: tomorrow });
    exists = textOf(r).includes(title);
    check("elise_undo: the event is back at 04:15", exists && textOf(r).includes(`${tomorrow}T04:15:00`), r);
    eventId = idOf(textOf(r), title) ?? eventId;

    r = await call("elise_briefing", { period: "day", date: tomorrow });
    check("elise_briefing day: mentions the test event", good(r) && textOf(r).includes(title), r);
    r = await call("elise_briefing", { period: "week" });
    check("elise_briefing week", good(r), r);

    r = await call("elise_free_time", { minutes: 60, from: tomorrow, to: tomorrow });
    check("elise_free_time 60 minutes", good(r), r);

    r = await call("elise_projects");
    check("elise_projects: text mentions a task", good(r) && /task/i.test(textOf(r)), r);

    r = await call("elise_products");
    check("elise_products: answers about products", good(r) && /products/i.test(textOf(r)), r);

    r = await request("resources/list", {});
    check("unknown method: error -32601", r.error?.code === -32601, r);
  } catch (e) {
    failed++;
    console.log(`FAIL  test run stopped: ${e && e.message ? e.message : e}`);
    if (stderr) console.log(`      server stderr: ${stderr.trim()}`);
  } finally {
    // Leave the calendar as it was.
    if (exists && eventId) {
      try {
        r = await call("elise_delete_event", { event_id: eventId });
        check("clean-up: the test event is removed", good(r), r);
      } catch (e) {
        failed++;
        console.log(`FAIL  clean-up: "${title}" is still in the calendar tomorrow; delete it by hand (${e.message})`);
      }
    }
    child.stdin.end();
    setTimeout(() => child.kill(), 2000).unref();
  }

  console.log(`\n${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}

main();
