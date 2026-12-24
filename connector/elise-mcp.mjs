#!/usr/bin/env node
// Elise connector: a stdio MCP server that forwards tool calls to the running Elise app.
//
// Zero dependencies (Node 18+). JSON-RPC 2.0 over stdio, one JSON message per line, UTF-8.
// stdout carries protocol messages only; anything for a human goes to stderr.
//
// The app (the "door") listens on 127.0.0.1 and writes its port and a fresh token to a
// discovery file at every start. That file is read again on every call, because Elise may
// have been restarted in between.

import { readFile } from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { StringDecoder } from "node:string_decoder";

const SERVER_INFO = { name: "elise", version: "0.1.0" };
const PROTOCOL_VERSIONS = ["2025-06-18", "2025-11-25", "2025-03-26", "2024-11-05"];
const NOT_RUNNING = "Elise isn't running. Start Elise (she can stay in the tray) and try again.";
// A timeout is not "not running": she may be busy, and a change may still have gone through.
const NO_ANSWER =
  "Elise didn't answer in time. She may be busy; if this was a change, check with elise_find_events whether it went through before trying again.";
const JUST_RESTARTED = " (she may have just restarted; try once more)";
const MAX_REPLY_BYTES = 4 * 1024 * 1024;
const TIMEOUT_MS = (() => {
  const n = Number(process.env.ELISE_CONNECTOR_TIMEOUT_MS); // tests only
  return Number.isFinite(n) && n > 0 ? n : 10_000;
})();

const INSTRUCTIONS =
  "Elise is the owner's calendar app on this PC; these tools read and change the running app. " +
  "Call elise_context first: it gives the current date and time, the next 15 days with their weekday names, " +
  "and the upcoming events with their ids. Never work out weekdays yourself and never invent event ids. " +
  "All times are local wall-clock time, YYYY-MM-DDTHH:MM:SS, with no time zone. " +
  "Changes can be reverted with elise_undo. The task lists (elise_projects) and products (elise_products) are read only.";

// ---------- tool definitions ----------
// The event schemas are the ones Elise's own command engine uses (src-tauri/src/llm.rs, tools()).

const reminderSchema = () => ({
  type: "array",
  description:
    "Replaces all reminders of the event. Relative reminders use days_before/hours_before/minutes_before (summed); optional at_time HH:MM fixes the time of day. Absolute reminders use at.",
  items: {
    type: "object",
    properties: {
      days_before: { type: "integer" },
      hours_before: { type: "integer" },
      minutes_before: { type: "integer" },
      at_time: { type: "string", description: "HH:MM" },
      at: { type: "string", description: "YYYY-MM-DDTHH:MM:SS, one-off absolute reminder" },
    },
  },
});

const recurrenceSchema = () => ({
  type: ["object", "null"],
  description: "Repeat rule; null removes repetition.",
  properties: {
    freq: { type: "string", enum: ["daily", "weekly", "monthly", "yearly"] },
    interval: { type: "integer", description: "Every N periods, default 1" },
    by_weekday: { type: "array", items: { type: "string", enum: ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] } },
    until: { type: "string", description: "YYYY-MM-DD, inclusive" },
    count: { type: "integer" },
  },
  required: ["freq"],
});

const READ = { readOnlyHint: true, openWorldHint: false };
const CHANGE = { readOnlyHint: false, openWorldHint: false };

const TOOLS = [
  {
    name: "elise_context",
    title: "Elise: today and upcoming events",
    description:
      "Call this first: current date/time, the next 15 days with weekday names, and upcoming events with their ids " +
      "(3 days back to 45 days ahead), plus the default reminder time and event length. Never work out weekdays yourself: " +
      "read the date of a weekday from this list.",
    inputSchema: { type: "object", properties: {} },
    annotations: READ,
  },
  {
    name: "elise_find_events",
    title: "Elise: find events",
    description:
      "Search events by text and/or list occurrences in a date range. Use it to get the id of an event that " +
      "elise_context does not list. With only a query it searches titles; with from/to it lists that range " +
      "(to defaults to from). Each line starts with id=<event id>.",
    inputSchema: {
      type: "object",
      properties: {
        query: { type: "string" },
        from: { type: "string", description: "YYYY-MM-DD" },
        to: { type: "string", description: "YYYY-MM-DD inclusive" },
      },
    },
    annotations: READ,
  },
  {
    name: "elise_create_event",
    title: "Elise: add an event",
    description:
      "Create a calendar event (optionally repeating, with reminders). Times are local wall-clock, " +
      "YYYY-MM-DDTHH:MM:SS, no time zone. A date with no time is an all-day event: all_day true and start at T00:00:00. " +
      "A timed event without an end gets the default length from elise_context. " +
      "Reminders: 'N days before' is one reminder with days_before=N (it fires at the default reminder time unless " +
      "at_time is given); 'every day for the N days before' is N reminders (N, N-1, ..., 1); '30 minutes before' is " +
      "minutes_before=30. Check elise_context or elise_free_time first so the event does not land on top of another one.",
    inputSchema: {
      type: "object",
      properties: {
        title: { type: "string" },
        start: { type: "string", description: "YYYY-MM-DDTHH:MM:SS (use T00:00:00 for all-day)" },
        end: { type: "string" },
        all_day: { type: "boolean" },
        location: { type: "string" },
        notes: { type: "string" },
        recurrence: recurrenceSchema(),
        reminders: reminderSchema(),
      },
      required: ["title", "start"],
    },
    annotations: { ...CHANGE, destructiveHint: false },
  },
  {
    name: "elise_update_event",
    title: "Elise: change an event",
    description:
      "Change an existing event: move it, rename it, change time, repetition or reminders. Only include fields that " +
      "change. start/end are the new times of the given occurrence (local YYYY-MM-DDTHH:MM:SS). Get event_id from " +
      "elise_context or elise_find_events; never invent ids. Repeating events: occurrence_start names one occurrence; " +
      "scope 'this' changes only that one, 'following' that one and later ones, 'all' the whole series. scope is " +
      "REQUIRED whenever occurrence_start is given; without occurrence_start the whole event or series is changed. " +
      "reminders replaces the whole list. Moving several events is one call per event.",
    inputSchema: {
      type: "object",
      properties: {
        event_id: { type: "string" },
        occurrence_start: { type: "string", description: "Start of the occurrence being changed (recurring events)" },
        scope: { type: "string", enum: ["this", "following", "all"] },
        title: { type: "string" },
        start: { type: "string" },
        end: { type: "string" },
        all_day: { type: "boolean" },
        location: { type: "string" },
        notes: { type: "string" },
        recurrence: recurrenceSchema(),
        reminders: reminderSchema(),
      },
      required: ["event_id"],
    },
    annotations: CHANGE,
  },
  {
    name: "elise_delete_event",
    title: "Elise: delete an event",
    description:
      "Delete an event, or one/following occurrences of a repeating event. Get event_id from elise_context or " +
      "elise_find_events; never invent ids. Repeating events: occurrence_start with scope 'this' removes one " +
      "occurrence, 'following' that one and later ones, 'all' the whole series. scope is REQUIRED whenever " +
      "occurrence_start is given; without occurrence_start the whole event or series is deleted. elise_undo brings it back.",
    inputSchema: {
      type: "object",
      properties: {
        event_id: { type: "string" },
        occurrence_start: { type: "string" },
        scope: { type: "string", enum: ["this", "following", "all"] },
      },
      required: ["event_id"],
    },
    annotations: { ...CHANGE, destructiveHint: true },
  },
  {
    name: "elise_briefing",
    title: "Elise: day or week briefing",
    description:
      "A briefing worked out by Elise: events, clashes and free time for one day, or for the 7 days starting at date. " +
      "Answer from these facts instead of working them out yourself.",
    inputSchema: {
      type: "object",
      properties: {
        period: { type: "string", enum: ["day", "week"] },
        date: { type: "string", description: "YYYY-MM-DD, the day or the first day of the week; default today" },
      },
      required: ["period"],
    },
    annotations: READ,
  },
  {
    name: "elise_free_time",
    title: "Elise: find free time",
    description:
      "Find free time long enough for a new event: for each day in the range, the free gaps between earliest and " +
      "latest (today only from now on), and what's already there. Call it before elise_create_event when a time has " +
      "to be chosen, and put the event inside a gap it returned.",
    inputSchema: {
      type: "object",
      properties: {
        minutes: { type: "integer", description: "How long the event lasts" },
        from: { type: "string", description: "YYYY-MM-DD, first day to search; default today" },
        to: { type: "string", description: "YYYY-MM-DD inclusive; default the same as from" },
        earliest: { type: "string", description: "HH:MM, default 08:00" },
        latest: { type: "string", description: "HH:MM, default 22:00" },
      },
      required: ["minutes"],
    },
    annotations: READ,
  },
  {
    name: "elise_projects",
    title: "Elise: projects and task lists (read only)",
    description:
      "READ ONLY. The owner's task lists: each project, Elise's own list and the Normal Checklist, with open and done " +
      "tasks in the owner's order (the first open task matters most). The lists are the owner's to edit: there is no " +
      "tool to add, tick, change or remove tasks, so do not offer to. You may plan tasks into the calendar with " +
      "elise_create_event.",
    inputSchema: {
      type: "object",
      properties: {
        name: { type: "string", description: "Part of a project name; leave out for all projects" },
      },
    },
    annotations: READ,
  },
  {
    name: "elise_products",
    title: "Elise: products (read only)",
    description:
      "READ ONLY. The owner's products (things released or meant to be): name, tag (live / not ready) and the owner's " +
      "free note. Without a name it lists all of them with the start of each note; with a name it gives that product's " +
      "whole note. There is no tool to add, change or remove products, so do not offer to.",
    inputSchema: {
      type: "object",
      properties: {
        name: { type: "string", description: "Part of a product name; leave out for all products" },
      },
    },
    annotations: READ,
  },
  {
    name: "elise_undo",
    title: "Elise: undo the last change",
    description:
      "Undo the last undoable calendar command (made through these tools or in Elise herself). The reply says what " +
      "was undone, or that there is nothing to undo. One call undoes one command.",
    inputSchema: { type: "object", properties: {} },
    annotations: CHANGE,
  },
];

const TOOL_NAMES = new Set(TOOLS.map((t) => t.name));

// ---------- the door ----------

function discoveryPath() {
  return process.env.ELISE_CONNECTOR_FILE || path.join(os.homedir(), ".elise", "connector.json");
}

/** Port and token of the running app, or null when the file is missing or unusable. */
async function readDiscovery() {
  let raw;
  try {
    raw = await readFile(discoveryPath(), "utf8");
  } catch {
    return null;
  }
  try {
    const d = JSON.parse(raw.replace(/^\uFEFF/, ""));
    if (d && Number.isInteger(d.port) && d.port > 0 && d.port < 65536 && typeof d.token === "string" && d.token) {
      return { port: d.port, token: d.token };
    }
  } catch {
    /* unusable file: same as no file */
  }
  return null;
}

/** POST /v1/call. Resolves { status, body } or rejects on any network failure or timeout. */
function post(port, token, payload) {
  return new Promise((resolve, reject) => {
    const data = Buffer.from(JSON.stringify(payload), "utf8");
    let settled = false;
    const finish = (fn, v) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      fn(v);
    };
    const req = http.request(
      {
        host: "127.0.0.1",
        port,
        method: "POST",
        path: "/v1/call",
        agent: false, // one connection per call: nothing keeps the process alive, no stale sockets after a restart
        headers: {
          Authorization: `Bearer ${token}`,
          "Content-Type": "application/json",
          "Content-Length": data.length,
        },
      },
      (res) => {
        const chunks = [];
        let size = 0;
        res.on("data", (c) => {
          size += c.length;
          if (size > MAX_REPLY_BYTES) {
            req.destroy();
            finish(reject, new Error("reply too large"));
            return;
          }
          chunks.push(c);
        });
        res.on("end", () => finish(resolve, { status: res.statusCode, body: Buffer.concat(chunks).toString("utf8") }));
        res.on("error", (e) => finish(reject, e));
      },
    );
    const timer = setTimeout(() => {
      req.destroy();
      finish(reject, new Error("timeout"));
    }, TIMEOUT_MS);
    req.on("error", (e) => finish(reject, e));
    req.end(data);
  });
}

const textResult = (text, isError) => ({ content: [{ type: "text", text }], isError });

async function callDoor(tool, input) {
  const door = await readDiscovery();
  if (!door) return textResult(NOT_RUNNING, true);

  let reply;
  try {
    reply = await post(door.port, door.token, { tool, input });
  } catch (e) {
    log(`call ${tool}: ${e && e.code ? e.code : e && e.message}`);
    return textResult(e && e.message === "timeout" ? NO_ANSWER : NOT_RUNNING, true);
  }
  if (reply.status === 401) return textResult(NOT_RUNNING + JUST_RESTARTED, true);

  let body = null;
  try {
    body = JSON.parse(reply.body);
  } catch {
    /* handled below */
  }
  if (!body || typeof body !== "object") {
    return textResult(`Elise gave an answer that could not be read (HTTP ${reply.status}).`, true);
  }
  if (reply.status !== 200 || body.ok !== true) {
    const msg = typeof body.error === "string" && body.error ? body.error : `Elise refused the request (HTTP ${reply.status}).`;
    return textResult(msg, true);
  }
  const lines = [];
  if (typeof body.text === "string" && body.text) lines.push(body.text);
  if (Array.isArray(body.changes)) {
    for (const c of body.changes) if (typeof c === "string" && c) lines.push(c);
  }
  return textResult(lines.join("\n") || "Done.", false);
}

// ---------- JSON-RPC ----------

function log(msg) {
  process.stderr.write(`[elise-mcp] ${msg}\n`);
}

function send(msg) {
  process.stdout.write(JSON.stringify(msg) + "\n");
}

const ok = (id, result) => ({ jsonrpc: "2.0", id, result });
const fail = (id, code, message) => ({ jsonrpc: "2.0", id, error: { code, message } });
const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

/** Handles one message; resolves to the reply, or null when none is due (notifications, responses). */
async function handle(msg) {
  if (!isObject(msg)) return fail(null, -32600, "Invalid Request");
  const hasId = typeof msg.id === "string" || typeof msg.id === "number";
  if (typeof msg.method !== "string") {
    // A response to something we never asked, or junk. Answer only junk.
    if ("result" in msg || "error" in msg) return null;
    return fail(hasId ? msg.id : null, -32600, "Invalid Request");
  }
  if (!hasId) return null; // notification: notifications/initialized, cancelled, anything else
  const { id, method } = msg;
  const params = isObject(msg.params) ? msg.params : {};

  switch (method) {
    case "initialize": {
      const wanted = params.protocolVersion;
      return ok(id, {
        protocolVersion: PROTOCOL_VERSIONS.includes(wanted) ? wanted : PROTOCOL_VERSIONS[0],
        capabilities: { tools: { listChanged: false } },
        serverInfo: SERVER_INFO,
        instructions: INSTRUCTIONS,
      });
    }
    case "ping":
      return ok(id, {});
    case "tools/list":
      return ok(id, { tools: TOOLS });
    case "tools/call": {
      const name = params.name;
      if (typeof name !== "string" || !TOOL_NAMES.has(name)) {
        return fail(id, -32602, `Unknown tool: ${typeof name === "string" ? name : "(none)"}`);
      }
      const args = params.arguments === undefined || params.arguments === null ? {} : params.arguments;
      if (!isObject(args)) return fail(id, -32602, "Tool arguments must be an object");
      return ok(id, await callDoor(name.slice("elise_".length), args));
    }
    default:
      return fail(id, -32601, `Method not found: ${method}`);
  }
}

async function handleSafe(msg) {
  try {
    return await handle(msg);
  } catch (e) {
    log(`internal error: ${e && e.stack ? e.stack : e}`);
    const id = isObject(msg) && (typeof msg.id === "string" || typeof msg.id === "number") ? msg.id : null;
    return fail(id, -32603, "Internal error");
  }
}

async function onLine(line) {
  const text = line.trim();
  if (!text) return;
  let msg;
  try {
    msg = JSON.parse(text);
  } catch {
    send(fail(null, -32700, "Parse error"));
    return;
  }
  if (Array.isArray(msg)) {
    // JSON-RPC batch (protocol 2025-03-26)
    if (msg.length === 0) {
      send(fail(null, -32600, "Invalid Request"));
      return;
    }
    const replies = (await Promise.all(msg.map(handleSafe))).filter(Boolean);
    if (replies.length) send(replies);
    return;
  }
  const reply = await handleSafe(msg);
  if (reply) send(reply);
}

// ---------- stdio ----------

const decoder = new StringDecoder("utf8");
let buffer = "";

process.stdin.on("data", (chunk) => {
  buffer += decoder.write(chunk);
  let nl;
  while ((nl = buffer.indexOf("\n")) >= 0) {
    const line = buffer.slice(0, nl);
    buffer = buffer.slice(nl + 1);
    onLine(line).catch((e) => log(`unexpected: ${e}`));
  }
});
process.stdin.on("end", () => {
  const rest = buffer + decoder.end();
  buffer = "";
  if (rest.trim()) onLine(rest).catch((e) => log(`unexpected: ${e}`));
  // No explicit exit: the process ends by itself once calls in flight have answered.
});
process.stdin.on("error", () => process.exit(0));
process.stdout.on("error", () => process.exit(0)); // the client went away
process.on("uncaughtException", (e) => log(`uncaught: ${e && e.stack ? e.stack : e}`));
process.on("unhandledRejection", (e) => log(`unhandled: ${e}`));
