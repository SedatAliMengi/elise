// Self-contained test of elise-mcp.mjs against a FAKE door. No dependencies.
// Run: node connector/test-mcp.mjs
//
// It starts a small HTTP server that behaves like Elise's door (token, Host and Origin rules,
// canned replies), points the MCP program at it through ELISE_CONNECTOR_FILE, and talks to the
// program over real stdio.

import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SERVER = path.join(HERE, "elise-mcp.mjs");
const TOKEN = "ab".repeat(32);
const NOT_RUNNING = "Elise isn't running. Start Elise (she can stay in the tray) and try again.";

// ---------- fake door ----------

const seen = []; // every request the door accepted or refused
let port = 0;

const door = http.createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    const raw = Buffer.concat(chunks).toString("utf8");
    let body = null;
    try {
      body = raw ? JSON.parse(raw) : null;
    } catch {
      /* stays null */
    }
    const rec = { method: req.method, url: req.url, headers: req.headers, raw, body, status: 0 };
    seen.push(rec);
    const reply = (status, obj) => {
      rec.status = status;
      const data = Buffer.from(JSON.stringify(obj), "utf8");
      res.writeHead(status, { "Content-Type": "application/json", "Content-Length": data.length });
      res.end(data);
    };
    if (req.headers.authorization !== `Bearer ${TOKEN}`) return reply(401, { ok: false, error: "unauthorized" });
    if (req.headers.host !== `127.0.0.1:${port}` && req.headers.host !== `localhost:${port}`) {
      return reply(403, { ok: false, error: "forbidden host" });
    }
    if (req.headers.origin !== undefined) return reply(403, { ok: false, error: "forbidden origin" });
    if (req.url === "/v1/ping") {
      if (req.method !== "GET") return reply(405, { ok: false, error: "method not allowed" });
      return reply(200, { ok: true, app: "elise", version: "0.0.0-fake" });
    }
    if (req.url !== "/v1/call") return reply(404, { ok: false, error: "not found" });
    if (req.method !== "POST") return reply(405, { ok: false, error: "method not allowed" });
    if (!body || typeof body.tool !== "string") return reply(200, { ok: false, error: "bad request" });

    const input = body.input || {};
    switch (body.tool) {
      case "context":
        return reply(200, {
          ok: true,
          text: "Now: 2030-01-07T09:30:00 (Monday, week 2).\nNext days: Mon 2030-01-07 (today), Tue 2030-01-08 (tomorrow).\nEvents from 3 days ago to 45 days ahead:\n(none)",
          changes: [],
        });
      case "find_events":
        if (input.query === "__hang__") return; // never answers: the client must time out
        return reply(200, { ok: true, text: "id=ev1 | Diş hekimi | Tue 2030-01-08T15:00:00 | lasts 60 min", changes: [] });
      case "create_event":
        return reply(200, {
          ok: true,
          text: `Created. id=ev2 | ${input.title} | Tue 2030-01-08T15:00:00 | lasts 60 min`,
          changes: [`Added: ${input.title}, Tue 8 Jan 2030 15:00`, "Reminder: 1d before"],
        });
      case "delete_event":
        return reply(200, { ok: false, error: `No event with id ${input.event_id}.` });
      case "undo":
        return reply(200, { ok: true, text: "Nothing to undo.", changes: [] });
      default:
        return reply(200, { ok: true, text: `fake ${body.tool}`, changes: [] });
    }
  });
});

// ---------- MCP client over stdio ----------

class Client {
  constructor(env) {
    this.child = spawn(process.execPath, [SERVER], { env: { ...process.env, ...env }, stdio: ["pipe", "pipe", "pipe"] });
    this.waiting = new Map(); // id -> resolve
    this.orphans = []; // replies with id null
    this.orphanWaiters = [];
    this.badLines = []; // anything on stdout that is not a JSON-RPC message
    this.stderr = "";
    this.nextId = 1;
    this.exited = new Promise((r) => this.child.on("exit", (code) => r(code)));
    let buf = "";
    this.child.stdout.setEncoding("utf8");
    this.child.stdout.on("data", (d) => {
      buf += d;
      let nl;
      while ((nl = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, nl);
        buf = buf.slice(nl + 1);
        if (!line.trim()) continue;
        let msg;
        try {
          msg = JSON.parse(line);
        } catch {
          this.badLines.push(line);
          continue;
        }
        if (!msg || msg.jsonrpc !== "2.0") {
          this.badLines.push(line);
        } else if (msg.id === null || msg.id === undefined) {
          const w = this.orphanWaiters.shift();
          if (w) w(msg);
          else this.orphans.push(msg);
        } else {
          const w = this.waiting.get(msg.id);
          this.waiting.delete(msg.id);
          if (w) w(msg);
          else this.badLines.push(line);
        }
      }
    });
    this.child.stderr.setEncoding("utf8");
    this.child.stderr.on("data", (d) => (this.stderr += d));
  }
  raw(text) {
    this.child.stdin.write(text);
  }
  notify(method, params) {
    this.raw(JSON.stringify({ jsonrpc: "2.0", method, params }) + "\n");
  }
  request(method, params, ms = 8000) {
    const id = this.nextId++;
    const p = withTimeout(new Promise((r) => this.waiting.set(id, r)), ms, `no reply to ${method}`);
    this.raw(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    return p;
  }
  nextOrphan(ms = 8000) {
    if (this.orphans.length) return Promise.resolve(this.orphans.shift());
    return withTimeout(new Promise((r) => this.orphanWaiters.push(r)), ms, "no reply with id null");
  }
  call(name, args) {
    return this.request("tools/call", { name, arguments: args });
  }
  close() {
    this.child.stdin.end();
    return this.exited;
  }
}

function withTimeout(promise, ms, what) {
  let t;
  return Promise.race([
    promise,
    new Promise((_, rej) => (t = setTimeout(() => rej(new Error(what)), ms))),
  ]).finally(() => clearTimeout(t));
}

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
}
const textOf = (reply) => reply?.result?.content?.[0]?.text ?? "";

async function main() {
  await new Promise((r) => door.listen(0, "127.0.0.1", r));
  port = door.address().port;
  const dir = await mkdtemp(path.join(os.tmpdir(), "elise-mcp-test-"));
  const file = path.join(dir, "connector.json");
  const writeDiscovery = (p = port, token = TOKEN) =>
    writeFile(file, JSON.stringify({ port: p, token, pid: process.pid, version: "0.0.0-fake" }), "utf8");
  await writeDiscovery();

  const c = new Client({ ELISE_CONNECTOR_FILE: file, ELISE_CONNECTOR_TIMEOUT_MS: "700" });
  let r;
  try {
    // --- handshake
    r = await c.request("initialize", { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "test", version: "0" } });
    check("initialize: echoes a known protocolVersion", r.result?.protocolVersion === "2025-03-26", r);
    check("initialize: serverInfo is elise 0.1.0", r.result?.serverInfo?.name === "elise" && r.result?.serverInfo?.version === "0.1.0", r);
    check("initialize: announces tools", typeof r.result?.capabilities?.tools === "object", r);
    c.notify("notifications/initialized");
    r = await c.request("initialize", { protocolVersion: "1999-01-01", capabilities: {} });
    check("initialize: unknown protocolVersion answers 2025-06-18", r.result?.protocolVersion === "2025-06-18", r);
    r = await c.request("ping");
    check("ping: empty result (and the notification got no reply)", r.result && Object.keys(r.result).length === 0 && c.orphans.length === 0, r);

    // --- tools/list
    r = await c.request("tools/list", {});
    const tools = r.result?.tools ?? [];
    const names = tools.map((t) => t.name);
    const expected = ["elise_context", "elise_find_events", "elise_create_event", "elise_update_event", "elise_delete_event", "elise_briefing", "elise_free_time", "elise_projects", "elise_products", "elise_undo"];
    check("tools/list: exactly the 10 tools", names.length === 10 && expected.every((n) => names.includes(n)), names);
    check(
      "tools/list: every tool has a title, a description and an object schema",
      tools.every((t) => t.title && t.description && t.inputSchema?.type === "object" && typeof t.inputSchema.properties === "object"),
    );
    const tool = (n) => tools.find((t) => t.name === n) ?? {};
    const readTools = ["elise_context", "elise_find_events", "elise_briefing", "elise_free_time", "elise_projects", "elise_products"];
    check("tools/list: read tools carry readOnlyHint", readTools.every((n) => tool(n).annotations?.readOnlyHint === true));
    check(
      "tools/list: change tools are not marked read only",
      ["elise_create_event", "elise_update_event", "elise_delete_event", "elise_undo"].every((n) => tool(n).annotations?.readOnlyHint !== true),
    );
    check("tools/list: delete carries destructiveHint", tool("elise_delete_event").annotations?.destructiveHint === true);
    const cs = tool("elise_create_event").inputSchema ?? {};
    check(
      "tools/list: create_event schema matches Elise's (required, recurrence, reminders)",
      JSON.stringify(cs.required) === '["title","start"]' &&
        JSON.stringify(cs.properties?.recurrence?.type) === '["object","null"]' &&
        JSON.stringify(cs.properties?.recurrence?.required) === '["freq"]' &&
        cs.properties?.reminders?.type === "array" &&
        "days_before" in (cs.properties?.reminders?.items?.properties ?? {}) &&
        "at" in (cs.properties?.reminders?.items?.properties ?? {}),
      cs,
    );
    const us = tool("elise_update_event").inputSchema ?? {};
    check(
      "tools/list: update/delete schemas have event_id, occurrence_start and scope",
      JSON.stringify(us.required) === '["event_id"]' &&
        JSON.stringify(us.properties?.scope?.enum) === '["this","following","all"]' &&
        "occurrence_start" in (tool("elise_delete_event").inputSchema?.properties ?? {}),
    );
    check("tools/list: projects says READ ONLY", /read only/i.test(tool("elise_projects").description ?? ""));
    check("tools/list: products says READ ONLY", /read only/i.test(tool("elise_products").description ?? ""));
    check(
      "tools/list: briefing and free_time schemas",
      JSON.stringify(tool("elise_briefing").inputSchema?.properties?.period?.enum) === '["day","week"]' &&
        JSON.stringify(tool("elise_free_time").inputSchema?.required) === '["minutes"]',
    );

    // --- a read call
    seen.length = 0;
    r = await c.call("elise_context", {});
    check("read call: text comes back, not an error", r.result?.isError === false && textOf(r).startsWith("Now: 2030-01-07T09:30:00"), r);
    const req = seen[0] ?? {};
    check("forwarded: POST /v1/call", req.method === "POST" && req.url === "/v1/call", { method: req.method, url: req.url });
    check("forwarded: Authorization is the bearer token", req.headers?.authorization === `Bearer ${TOKEN}`);
    check("forwarded: Host is 127.0.0.1:<port>, no Origin header", req.headers?.host === `127.0.0.1:${port}` && req.headers?.origin === undefined, req.headers);
    check("forwarded: body is {tool, input}", JSON.stringify(req.body) === '{"tool":"context","input":{}}', req.raw);

    // --- a change call
    seen.length = 0;
    const args = { title: "Diş hekimi — kontrol", start: "2030-01-08T15:00:00", reminders: [{ days_before: 1 }], recurrence: null };
    r = await c.call("elise_create_event", args);
    const t = textOf(r);
    check(
      "change call: text ends with the changes lines",
      r.result?.isError === false && t === "Created. id=ev2 | Diş hekimi — kontrol | Tue 2030-01-08T15:00:00 | lasts 60 min\nAdded: Diş hekimi — kontrol, Tue 8 Jan 2030 15:00\nReminder: 1d before",
      t,
    );
    check("change call: input forwarded untouched (UTF-8 too)", JSON.stringify(seen[0]?.body) === JSON.stringify({ tool: "create_event", input: args }), seen[0]?.raw);

    r = await c.request("tools/call", { name: "elise_undo" });
    check("call without arguments: forwarded with an empty input", textOf(r) === "Nothing to undo." && JSON.stringify(seen[1]?.body) === '{"tool":"undo","input":{}}', r);

    // --- door says no
    r = await c.call("elise_delete_event", { event_id: "missing" });
    check("door ok:false: isError with the door's message", r.result?.isError === true && textOf(r) === "No event with id missing.", r);

    // --- protocol errors
    r = await c.request("resources/list", {});
    check("unknown method: error -32601", r.error?.code === -32601 && r.result === undefined, r);
    r = await c.call("elise_delete_files", {});
    check("unknown tool: error -32602", r.error?.code === -32602, r);
    r = await c.request("tools/call", { name: "elise_context", arguments: [1, 2] });
    check("arguments that are not an object: error -32602", r.error?.code === -32602, r);
    c.notify("notifications/something_unknown", {});
    c.raw('{"jsonrpc":"2.0","id":77,"method":"ping"\n');
    r = await c.nextOrphan();
    check("malformed JSON: error -32700 with id null", r.error?.code === -32700 && r.id === null, r);
    c.raw("\n   \n");
    r = await c.request("ping");
    check("after bad input the server still answers (unknown notification ignored)", r.result !== undefined && c.orphans.length === 0, r);
    c.raw("42\n");
    r = await c.nextOrphan();
    check("a message that is not an object: error -32600", r.error?.code === -32600, r);
    c.raw(JSON.stringify([{ jsonrpc: "2.0", id: 9001, method: "ping" }, { jsonrpc: "2.0", method: "notifications/initialized" }]) + "\n");
    // A batch reply is an array: it has no id, so the client parks it as a "bad line".
    await withTimeout((async () => { while (!c.badLines.length) await new Promise((x) => setTimeout(x, 10)); })(), 8000, "no batch reply");
    const batch = JSON.parse(c.badLines.shift());
    check("batch: one array reply, nothing for the notification", Array.isArray(batch) && batch.length === 1 && batch[0].id === 9001 && batch[0].result !== undefined, batch);

    // --- split delivery: one message in two chunks, cut inside a multi-byte character
    const bytes = Buffer.from(JSON.stringify({ jsonrpc: "2.0", id: 5000, method: "tools/call", params: { name: "elise_find_events", arguments: { query: "ş" } } }) + "\n", "utf8");
    const cut = bytes.indexOf(Buffer.from("ş", "utf8")) + 1;
    const split = withTimeout(new Promise((res) => c.waiting.set(5000, res)), 8000, "no reply to the split message");
    seen.length = 0;
    c.child.stdin.write(bytes.subarray(0, cut));
    await new Promise((x) => setTimeout(x, 60));
    c.child.stdin.write(bytes.subarray(cut));
    r = await split;
    check("a message split inside a UTF-8 character is put back together", textOf(r).includes("Diş hekimi") && seen[0]?.body?.input?.query === "ş", seen[0]?.raw);

    // --- Elise not reachable
    r = await c.call("elise_find_events", { query: "__hang__" });
    check("door does not answer: a 'didn't answer in time' error, not 'isn't running'", r.result?.isError === true && textOf(r).startsWith("Elise didn't answer in time") && textOf(r) !== NOT_RUNNING, r);

    await writeDiscovery(port, "cd".repeat(32));
    r = await c.call("elise_context", {});
    check("wrong token (401): 'isn't running' plus the restart hint", r.result?.isError === true && textOf(r) === NOT_RUNNING + " (she may have just restarted; try once more)", r);

    await writeDiscovery();
    r = await c.call("elise_context", {});
    check("discovery file is read again on every call", r.result?.isError === false, r);

    await writeFile(file, "{ not json", "utf8");
    r = await c.call("elise_context", {});
    check("unreadable discovery file: 'isn't running'", r.result?.isError === true && textOf(r) === NOT_RUNNING, r);

    // a port nobody listens on
    const spare = http.createServer();
    await new Promise((x) => spare.listen(0, "127.0.0.1", x));
    const deadPort = spare.address().port;
    await new Promise((x) => spare.close(x));
    await writeDiscovery(deadPort);
    r = await c.call("elise_briefing", { period: "day" });
    check("connection refused (stale file): 'isn't running'", r.result?.isError === true && textOf(r) === NOT_RUNNING, r);

    await rm(file);
    r = await c.call("elise_context", {});
    check("discovery file deleted: 'isn't running'", r.result?.isError === true && textOf(r) === NOT_RUNNING, r);
    r = await c.request("tools/list", {});
    check("tools/list still works while Elise is closed", r.result?.tools?.length === 10, r);

    // --- hygiene
    check("stdout carried protocol messages only", c.badLines.length === 0, c.badLines);
    check("the token never appears in the logs", !c.stderr.includes(TOKEN), c.stderr);
    const code = await withTimeout(c.close(), 8000, "the server did not exit after stdin closed");
    check("exits cleanly when stdin closes", code === 0, code);
  } catch (e) {
    failed++;
    console.log(`FAIL  test run stopped: ${e && e.stack ? e.stack : e}`);
    if (c.stderr) console.log(`      server stderr: ${c.stderr.trim()}`);
  } finally {
    c.child.kill();
    door.closeAllConnections?.();
    door.close();
    await rm(dir, { recursive: true, force: true });
  }

  console.log(`\n${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}

main();
