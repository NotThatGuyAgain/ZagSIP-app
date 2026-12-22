import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer as httpServer } from "node:http";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import { createServer } from "../mcp/server";
import { desktopClient } from "../mcp/client";
import { execFile, spawn } from "node:child_process";
import { promisify } from "node:util";
import { createInterface } from "node:readline";
import { once } from "node:events";
import { fileURLToPath } from "node:url";

test(
  "every MCP tool maps to the Rust command catalog and crosses the real bridge",
  { timeout: 300_000 },
  async () => {
    const manifest = fileURLToPath(
      new URL("../native/Cargo.toml", import.meta.url),
    );
    const { stdout } = await promisify(execFile)(
      "cargo",
      [
        "build",
        "--manifest-path",
        manifest,
        "--no-default-features",
        "--features",
        "test-fixture",
        "--bin",
        "zagsip-mcp-fixture",
        "--message-format=json",
        "-j",
        "2",
      ],
      { maxBuffer: 10 * 1024 * 1024, timeout: 240_000 },
    );
    const artifacts = stdout
      .trim()
      .split(/\r?\n/)
      .map(
        (line) =>
          JSON.parse(line) as {
            target?: { name: string };
            executable?: string;
          },
      );
    const executable = (name: string) => {
      const path = artifacts.find(
        (artifact) => artifact.target?.name === name && artifact.executable,
      )?.executable;
      assert.ok(path, `cargo did not build ${name}`);
      return path;
    };
    const directory = await mkdtemp(join(tmpdir(), "zagsip-contract-"));
    const bridge = spawn(executable("zagsip-mcp-fixture"), [directory], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    const exited = once(bridge, "exit");
    const startupTimeout = setTimeout(() => bridge.kill(), 15_000);
    startupTimeout.unref();
    let diagnostics = "";
    bridge.stderr.on("data", (chunk: Buffer) => {
      diagnostics += chunk.toString();
    });
    const lines = createInterface({ input: bridge.stdout });
    let client: Client | undefined;
    let server: ReturnType<typeof createServer> | undefined;
    try {
      const ready = await Promise.race([
        once(lines, "line").then(
          ([line]) =>
            JSON.parse(String(line)) as {
              discovery: string;
              catalog: { method: string; tool: string }[];
            },
        ),
        exited.then(() => {
          throw new Error(`Rust bridge exited before ready: ${diagnostics}`);
        }),
      ]);
      clearTimeout(startupTimeout);
      const dispatch = desktopClient(ready.discovery);
      let lastMethod = "";
      server = createServer(async (method, args) => {
        lastMethod = method;
        return dispatch(method, args);
      });
      const [clientTransport, serverTransport] =
        InMemoryTransport.createLinkedPair();
      client = new Client({ name: "rust-contract", version: "1" });
      await server.connect(serverTransport);
      await client.connect(clientTransport);
      const tools = (await client.listTools()).tools;
      assert.deepEqual(
        tools.map((tool) => tool.name).sort(),
        ready.catalog.map((entry) => entry.tool).sort(),
      );
      const examples: Record<string, Record<string, unknown>> = {
        get_status: {},
        list_sip_accounts: {},
        make_call: { target: "204" },
        answer_call: {},
        set_hold: { held: true },
        set_mute: { muted: true },
        send_dtmf: { digits: "12#" },
        get_sip_logs: { direction: "system", limit: 1 },
        get_call_history: {},
        end_call: {},
      };
      const call = async (tool: string) => {
        const result = await client!.callTool({
          name: tool,
          arguments: examples[tool],
        });
        assert.equal(
          lastMethod,
          ready.catalog.find((entry) => entry.tool === tool)?.method,
          `${tool} dispatch drift`,
        );
        return result;
      };
      const status = await call("get_status");
      const snapshot = JSON.parse(
        (status.content as { text: string }[])[0].text,
      ) as Record<string, unknown>;
      assert.equal(snapshot.engine, "connected");
      assert.equal(snapshot.registration, "Registered");
      assert.equal(snapshot.registrationReason, "");
      assert.deepEqual(snapshot.registrationState, { state: "registered" });
      assert.deepEqual(snapshot.accountApply, { state: "applied" });
      assert.equal(snapshot.accountPending, false);
      const listed = JSON.parse(
        ((await call("list_sip_accounts")).content as { text: string }[])[0]
          .text,
      ) as { accounts: { id: string; active: boolean }[] };
      assert.equal(listed.accounts.length, 1);
      assert.equal(listed.accounts[0].id, snapshot.activeAccountId);
      assert.equal(snapshot.selectedAccountId, snapshot.activeAccountId);
      assert.equal(snapshot.pendingAccountId, null);
      assert.doesNotMatch(JSON.stringify(listed), /fixture-only/);
      examples.switch_sip_account = { accountId: listed.accounts[0].id };
      const unchanged = await call("switch_sip_account");
      assert.deepEqual(
        JSON.parse((unchanged.content as { text: string }[])[0].text),
        { switch: "unchanged" },
      );
      examples.make_call = { target: "204", accountId: "another-account" };
      const mismatch = await call("make_call");
      assert.equal(mismatch.isError, true);
      assert.match(
        JSON.stringify(mismatch.content),
        /not the requested account/,
      );
      examples.make_call = { target: "204", accountId: listed.accounts[0].id };
      const dial = await call("make_call");
      assert.equal(dial.isError, undefined);
      for (let attempt = 0; ; attempt++) {
        const state = (await dispatch("status")) as {
          calls: { state: string }[];
          logs: { callId?: string }[];
        };
        if (
          state.calls.some((call) => call.state === "active") &&
          state.logs.some((log) => log.callId === "fixture-call-1")
        ) {
          break;
        }
        assert.ok(attempt < 100, "fixture call did not become active");
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
      const selected = (await dispatch("status")) as { currentCallId: string };
      assert.equal(selected.currentCallId, "fixture-call-1");
      const captured = await client.callTool({
        name: "get_sip_logs",
        arguments: { callId: selected.currentCallId, direction: "outbound" },
      });
      const [packet] = JSON.parse(
        (captured.content as { text: string }[])[0].text,
      );
      assert.equal(packet.source, "192.0.2.10:5060");
      assert.equal(packet.destination, "192.0.2.20:5080");
      assert.equal(
        Math.floor(packet.capturedAtUs / 1000),
        Date.parse(packet.time),
      );
      const filtered = await client.callTool({
        name: "get_sip_logs",
        arguments: { callId: "not-a-captured-call", limit: 1000 },
      });
      assert.deepEqual(
        JSON.parse((filtered.content as { text: string }[])[0].text),
        [],
      );
      const answer = await call("answer_call");
      assert.equal(answer.isError, true);
      assert.match(JSON.stringify(answer.content), /incoming ringing/);
      for (const tool of [
        "set_hold",
        "set_mute",
        "send_dtmf",
        "get_sip_logs",
        "get_call_history",
        "end_call",
      ]) {
        assert.equal((await call(tool)).isError, undefined, tool);
      }
      await assert.rejects(dispatch("connect", {}), /unavailable through MCP/);
      await assert.rejects(
        dispatch("hold", { held: "yes" }),
        /Invalid command arguments/,
      );
      await assert.rejects(dispatch("not-a-command", {}), /Unknown operation/);
    } finally {
      clearTimeout(startupTimeout);
      await client?.close();
      await server?.close();
      lines.close();
      bridge.stdin.end();
      const shutdownTimeout = setTimeout(() => bridge.kill(), 10_000);
      shutdownTimeout.unref();
      try {
        await exited;
      } finally {
        clearTimeout(shutdownTimeout);
      }
      await rm(directory, { recursive: true, force: true });
    }
  },
);

test("get_status preserves typed line and account outcomes with legacy desktop fields", async () => {
  const status = {
    engine: "connected",
    registration: "Registered",
    registrationReason: "",
    registrationState: { state: "registered" },
    accountPending: false,
    accountApply: { state: "failed", error: "Header rejected" },
    calls: [],
  };
  const server = createServer(async () => status);
  const [clientTransport, serverTransport] =
    InMemoryTransport.createLinkedPair();
  const client = new Client({ name: "zagsip-status-test", version: "1" });
  await server.connect(serverTransport);
  await client.connect(clientTransport);
  try {
    const result = await client.callTool({ name: "get_status", arguments: {} });
    assert.equal(result.isError, undefined);
    const content = result.content as { type: string; text: string }[];
    assert.equal(content[0].type, "text");
    assert.deepEqual(JSON.parse(content[0].text), status);
  } finally {
    await client.close();
    await server.close();
  }
});

test("MCP discovery, validation, and actions use the desktop dispatch seam", async () => {
  const calls: { method: string; args: Record<string, unknown> }[] = [];
  const server = createServer(async (method, args = {}) => {
    calls.push({ method, args });
    if (method === "answer")
      throw new Error("Only an incoming ringing call can be answered");
    return { accepted: true, engine: "connected" };
  });
  const [clientTransport, serverTransport] =
    InMemoryTransport.createLinkedPair();
  const client = new Client({ name: "zagsip-test", version: "1" });
  await server.connect(serverTransport);
  await client.connect(clientTransport);
  try {
    const tools = await client.listTools();
    assert.equal(tools.tools.length, 11);
    assert.equal(
      tools.tools.find((t) => t.name === "list_sip_accounts")?.annotations
        ?.readOnlyHint,
      true,
    );
    const switching = tools.tools.find((t) => t.name === "switch_sip_account");
    assert.equal(switching?.annotations?.readOnlyHint, false);
    assert.equal(switching?.annotations?.idempotentHint, true);
    assert.equal(
      tools.tools.find((t) => t.name === "get_status")?.annotations
        ?.readOnlyHint,
      true,
    );
    assert.equal(
      tools.tools.find((t) => t.name === "make_call")?.annotations
        ?.readOnlyHint,
      false,
    );
    const result = await client.callTool({
      name: "make_call",
      arguments: { target: "sip:204@example.test" },
    });
    assert.equal(result.isError, undefined);
    assert.deepEqual(calls.at(-1), {
      method: "dial",
      args: { target: "sip:204@example.test" },
    });
    const invalid = await client.callTool({
      name: "send_dtmf",
      arguments: { digits: "x\n/quit" },
    });
    assert.equal(invalid.isError, true);
    assert.equal(calls.length, 1);
    for (const args of [{ accountId: "a", mode: "now" }, { mode: "ifIdle" }]) {
      const rejected = await client.callTool({
        name: "switch_sip_account",
        arguments: args,
      });
      assert.equal(rejected.isError, true);
    }
    assert.equal(calls.length, 1);
    await client.callTool({
      name: "switch_sip_account",
      arguments: { accountId: "lab", mode: "afterCallsEnd", connect: true },
    });
    assert.deepEqual(calls.at(-1), {
      method: "switchAccount",
      args: { accountId: "lab", mode: "afterCallsEnd", connect: true },
    });
    await client.callTool({ name: "list_sip_accounts", arguments: {} });
    assert.deepEqual(calls.at(-1), { method: "listAccounts", args: {} });
    await client.callTool({
      name: "make_call",
      arguments: { target: "204", accountId: "lab" },
    });
    assert.deepEqual(calls.at(-1), {
      method: "dial",
      args: { target: "204", accountId: "lab" },
    });
    const error = await client.callTool({ name: "answer_call", arguments: {} });
    assert.equal(error.isError, true);
    assert.match(JSON.stringify(error.content), /incoming ringing/);
  } finally {
    await client.close();
    await server.close();
  }
});

test("desktop adapter reads discovery afresh, sends bearer auth, and surfaces desktop errors", async () => {
  const directory = await mkdtemp(join(tmpdir(), "zagsip-mcp-"));
  const path = join(directory, "mcp.json");
  const received: unknown[] = [];
  const server = httpServer(async (request, response) => {
    assert.equal(request.headers.authorization, `Bearer ${"a".repeat(64)}`);
    let raw = "";
    for await (const chunk of request) raw += chunk;
    const body = JSON.parse(raw) as { method: string };
    received.push(body);
    response.setHeader("Content-Type", "application/json");
    if (body.method === "dial") {
      response.statusCode = 400;
      response.end(JSON.stringify({ error: "AI access is disabled" }));
    } else response.end(JSON.stringify({ result: { engine: "connected" } }));
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  try {
    await writeFile(
      path,
      JSON.stringify({
        url: `http://127.0.0.1:${address.port}/dispatch`,
        token: "a".repeat(64),
      }),
    );
    const dispatch = desktopClient(path);
    assert.deepEqual(await dispatch("status"), { engine: "connected" });
    await assert.rejects(
      dispatch("dial", { target: "204" }),
      /AI access is disabled/,
    );
    assert.equal(received.length, 2);
    await writeFile(
      path,
      JSON.stringify({
        url: "https://example.test/dispatch",
        token: "a".repeat(64),
      }),
    );
    await assert.rejects(dispatch("status"), /valid ZagSIP discovery/);
    assert.equal(received.length, 2);
  } finally {
    await new Promise<void>((resolve, reject) =>
      server.close((e) => (e ? reject(e) : resolve())),
    );
    await rm(directory, { recursive: true });
  }
});
