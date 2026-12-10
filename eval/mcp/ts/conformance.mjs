#!/usr/bin/env node
// The TypeScript side of eval/mcp/conformance.py: `sage mcp` driven by the official TypeScript
// SDK clients, which most MCP hosts embed:
//   ts-sdk1  @modelcontextprotocol/sdk 1.x (Claude Code's v1 runtime, Electron apps such as
//            Claude Desktop and Cursor), at every handshake protocol version
//   ts-sdk2  @modelcontextprotocol/client 2.x (Claude Code's v2 runtime), in its default legacy
//            mode and in dual-era auto mode (server/discover probe, then initialize)
//
// Usage: node conformance.mjs <spec.json>   (conformance.py writes the spec: the sage binary,
// the environment of a seeded sandbox, the facts to look for). Prints the results as JSON.

import { readFileSync } from "node:fs";
import { Client as Client1 } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport as Stdio1 } from "@modelcontextprotocol/sdk/client/stdio.js";
import { Client as Client2 } from "@modelcontextprotocol/client";
import { StdioClientTransport as Stdio2 } from "@modelcontextprotocol/client/stdio";

const spec = JSON.parse(readFileSync(process.argv[2], "utf8"));
const results = [];
const CASE_TIMEOUT_MS = 90_000;

function check(cond, msg) {
  if (!cond) throw new Error(msg);
}

async function run(group, name, fn, expectedFailure = false) {
  const t = Date.now();
  let timer;
  try {
    const detail = await Promise.race([
      fn(),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`timed out after ${CASE_TIMEOUT_MS} ms`)), CASE_TIMEOUT_MS);
      }),
    ]);
    results.push({ group, name, ok: true, ms: Date.now() - t, detail: detail ?? "", expected_failure: expectedFailure });
  } catch (e) {
    results.push({ group, name, ok: false, ms: Date.now() - t, detail: String(e?.stack ?? e).slice(0, 1500), expected_failure: expectedFailure });
  } finally {
    clearTimeout(timer);
  }
}

// Every message both ways, so the cases can see the wire (the negotiated version, the probe).
function tap(transport) {
  const wire = [];
  let handler;
  Object.defineProperty(transport, "onmessage", {
    configurable: true,
    get() {
      return handler && ((m, extra) => {
        wire.push({ in: m });
        handler(m, extra);
      });
    },
    set(h) {
      handler = h;
    },
  });
  const send = transport.send.bind(transport);
  transport.send = (m, opts) => {
    wire.push({ out: m });
    return send(m, opts);
  };
  return wire;
}

// The version the server answered initialize with.
function negotiated(wire) {
  const init = wire.find((w) => w.out?.method === "initialize");
  const reply = init && wire.find((w) => w.in && w.in.id === init.out.id && w.in.result);
  return reply?.in.result.protocolVersion;
}

// Ask for `version` in initialize: the SDK always offers its newest; this rewrites the offer.
function offer(transport, version) {
  const send = transport.send.bind(transport);
  transport.send = (m, opts) =>
    send(m.method === "initialize" ? { ...m, params: { ...m.params, protocolVersion: version } } : m, opts);
}

const serverParams = { command: spec.sage, args: ["mcp"], env: spec.env, cwd: spec.cwd, stderr: "ignore" };

async function connect1(version) {
  const transport = new Stdio1(serverParams);
  if (version) offer(transport, version);
  const wire = tap(transport);
  const client = new Client1({ name: "ts-sdk1-conformance", version: "1" }, { capabilities: { roots: { listChanged: true } } });
  await client.connect(transport);
  return { client, wire };
}

// The 2.x client's version probe doesn't go through transport.send, so the dual-era case runs
// the server under record.sh and reads the traffic from its log.
async function connect2(mode, recordTo) {
  const params = recordTo
    ? { ...serverParams, command: spec.record, args: [recordTo, spec.sage, "mcp"] }
    : serverParams;
  const transport = new Stdio2(params);
  const wire = tap(transport);
  const opts = { capabilities: { roots: { listChanged: true }, elicitation: { form: {}, url: {} } } };
  if (mode) opts.versionNegotiation = { mode };
  const client = new Client2({ name: "ts-sdk2-conformance", version: "1" }, opts);
  await client.connect(transport);
  return { client, wire };
}

const text = (r) => r.content[0].text;

// Every tool's happy path and an error path, an unknown tool, ping.
async function exercise(client) {
  const tools = (await client.listTools()).tools.map((t) => t.name);
  check(JSON.stringify(tools) === JSON.stringify(spec.tools), `tools: ${tools}`);
  let r = await client.callTool({ name: "search", arguments: { query: spec.fact_query } });
  check(!r.isError && text(r).includes(spec.fact), "search finds the fact");
  r = await client.callTool({ name: "recall", arguments: { question: `What is the ${spec.fact_query}?` } });
  check(!r.isError && JSON.parse(text(r)).answer.includes(spec.fact), `recall: ${text(r).slice(0, 300)}`);
  r = await client.callTool({ name: "remember", arguments: { text: "TS SDK note: the Ashby weir gauge reads 3.2 metres." } });
  check(!r.isError, "remember");
  for (const tool of ["sources", "status"]) check(!(await client.callTool({ name: tool, arguments: {} })).isError, tool);
  for (const [tool, args] of [
    ["search", {}],
    ["search", { query: "x", limit: 0 }],
    ["learn", { paths: [spec.docs] }],
    ["forget", { source: "note:000000000000" }],
  ]) {
    r = await client.callTool({ name: tool, arguments: args });
    check(r.isError === true, `${tool} ${JSON.stringify(args)} is an isError result`);
  }
  let code;
  try {
    await client.callTool({ name: "teleport", arguments: {} });
  } catch (e) {
    code = e.code;
  }
  check(code === -32602, `unknown tool: JSON-RPC error -32602, got ${code}`);
  await client.ping();
}

for (const v of spec.versions) {
  await run("ts-sdk1", `TS SDK 1.x, initialize at ${v}: every tool, happy and error paths`, async () => {
    const { client, wire } = await connect1(v);
    try {
      check(negotiated(wire) === v, `negotiated ${negotiated(wire)}`);
      check(client.getServerVersion()?.name === "sage", "serverInfo");
      await exercise(client);
      return `negotiated ${negotiated(wire)}`;
    } finally {
      await client.close();
    }
  });
}

await run("ts-sdk1", "TS SDK 1.x: 30 concurrent requests (tool calls, ping, tools/list)", async () => {
  const { client } = await connect1();
  try {
    const qs = [spec.fact_query, "Pellworth irrigation valve", "orchard valve code"];
    const jobs = [];
    for (let i = 0; i < 30; i++) {
      if (i % 3 === 0) jobs.push(client.ping().then(() => "ping"));
      else if (i % 5 === 0) jobs.push(client.listTools().then((r) => `${r.tools.length}`));
      else jobs.push(client.callTool({ name: "search", arguments: { query: qs[i % 3] } }).then(text));
    }
    const out = await Promise.all(jobs);
    check(out.length === 30 && out.filter((o) => o.includes(spec.fact)).length >= 10, "all answered");
  } finally {
    await client.close();
  }
});

await run("ts-sdk1", "TS SDK 1.x: a request timeout (notifications/cancelled racing the reply) leaves the session usable", async () => {
  const { client, wire } = await connect1();
  try {
    let timedOut = 0;
    for (let i = 0; i < 5; i++) {
      try {
        await client.callTool({ name: "search", arguments: { query: spec.fact_query } }, undefined, { timeout: 1 });
      } catch {
        timedOut++;
      }
    }
    const r = await client.callTool({ name: "search", arguments: { query: spec.fact_query } });
    check(text(r).includes(spec.fact), "the next call is answered");
    const cancels = wire.filter((w) => w.out?.method === "notifications/cancelled").length;
    return `${timedOut} of 5 timed out, ${cancels} cancellations sent`;
  } finally {
    await client.close();
  }
});

await run("ts-sdk1", "TS SDK 1.x: Unicode round trip including U+2028", async () => {
  const { client } = await connect1();
  try {
    for (const [note, q] of [
      [spec.unicode_note, "Zoë–Øresund café 🍐"],
      [spec.separator_note, "Quillane depot note"],
    ]) {
      await client.callTool({ name: "remember", arguments: { text: note } });
      const hits = JSON.parse(text(await client.callTool({ name: "search", arguments: { query: q } }))).hits;
      check(hits[0]?.text === note, `round trip: ${JSON.stringify(hits[0]?.text)}`);
    }
  } finally {
    await client.close();
  }
});

await run("ts-sdk2", "TS SDK 2.x, default (legacy) mode: every tool, happy and error paths", async () => {
  const { client, wire } = await connect2();
  try {
    await exercise(client);
    return `negotiated ${negotiated(wire)}`;
  } finally {
    await client.close();
  }
});

await run("ts-sdk2", "TS SDK 2.x dual-era auto mode: server/discover probe, falls back to initialize", async () => {
  const log = `${spec.wire_log}-ts-sdk2-auto`;
  const { client } = await connect2("auto", log);
  try {
    await exercise(client);
  } finally {
    await client.close();
  }
  const lines = (f) => readFileSync(f, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  const sent = lines(`${log}.in`);
  const got = lines(`${log}.out`);
  check(sent[0]?.method === "server/discover", `first message: ${JSON.stringify(sent[0])}`);
  const reply = got.find((m) => m.id === sent[0].id);
  check(reply?.error && reply.error.code !== -32022, `probe answer: ${JSON.stringify(reply)}`);
  const init = sent.find((m) => m.method === "initialize");
  const version = got.find((m) => m.id === init?.id)?.result?.protocolVersion;
  check(version === spec.latest, `negotiated ${version}`);
  return `probe got ${reply.error.code}; then initialize, negotiated ${version}`;
});

console.log(JSON.stringify(results));
process.exit(0);
