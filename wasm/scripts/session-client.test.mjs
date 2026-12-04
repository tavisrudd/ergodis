import assert from "node:assert/strict";
import { test } from "node:test";
import { CampaignSessionClient } from "../www/session-client.js";

class TestWorker extends EventTarget {
  static instances = [];
  static handshake = true;
  sent = [];
  terminated = false;
  constructor() {
    super();
    TestWorker.instances.push(this);
    if (TestWorker.handshake) queueMicrotask(() => this.emit({ type: "ready", generation: "test-generation", maxFrameBytes: (8 << 20) + 4096 }));
  }
  postMessage(message) { this.sent.push(message); }
  terminate() { this.terminated = true; }
  emit(data) { this.dispatchEvent(new MessageEvent("message", { data })); }
  answer(request, response, overrides = {}) {
    this.emit({ type: "response", generation: request.generation, id: request.id,
      responseJson: JSON.stringify(response), ...overrides });
  }
}
globalThis.Worker = TestWorker;

async function setup(options = {}) {
  const client = new CampaignSessionClient(options);
  const worker = TestWorker.instances.at(-1);
  await client.ready();
  return { client, worker };
}
const turn = () => new Promise((resolve) => setImmediate(resolve));
const view = (revision = 0) => ({ kind: "Campaign", response: { campaign_id: "c", revision, snapshot: {} } });

test("unwraps the canonical response and carries the returned revision into Apply", async () => {
  const { client, worker } = await setup();
  try {
    const created = client.create("c", {});
    await turn();
    worker.answer(worker.sent.at(-1), view(7));
    assert.deepEqual(await created, view(7));
    const applying = client.apply("c", { command: "Cancel" });
    await turn();
    const request = worker.sent.at(-1);
    assert.equal(JSON.parse(request.frame).expected_revision, 7);
    const result = { kind: "Applied", response: { campaign_id: "c", revision: 8, transition: {} } };
    worker.answer(request, result);
    assert.deepEqual(await applying, result);
  } finally { await client.close(); }
});

test("rejects concurrent sends and ignores stale correlation", async () => {
  const { client, worker } = await setup();
  try {
    const waiting = client.snapshot("c");
    await turn();
    const request = worker.sent.at(-1);
    await assert.rejects(client.snapshot("c"), /busy/i);
    assert.equal(worker.sent.filter((m) => m.type === "request").length, 1);
    worker.answer(request, view(99), { generation: "old-generation" });
    worker.answer(request, view(99), { id: request.id + 1 });
    worker.answer(request, view(2));
    assert.deepEqual(await waiting, view(2));
  } finally { await client.close(); }
});

test("bounds outbound bytes before posting and rejects malformed correlated responses", async () => {
  const { client, worker } = await setup();
  try {
    await assert.rejects(client.restore("c", "x".repeat((8 << 20) + 4097)), /limit|large/i);
    assert.equal(worker.sent.length, 0);
    const waiting = client.snapshot("c");
    await turn();
    worker.answer(worker.sent.at(-1), { kind: "Applied", response: {} });
    await assert.rejects(waiting, /response|kind/i);
    assert.equal(worker.terminated, true);
  } finally { await client.close(); }
});

test("request timeout closes the worker and never automatically replays", async () => {
  const { client, worker } = await setup({ timeoutMs: 20 });
  await assert.rejects(client.snapshot("c"), /timed out/i);
  assert.equal(worker.terminated, true);
  await assert.rejects(client.create("new", {}), /closed|unavailable/i);
  assert.equal(worker.sent.filter((m) => m.type === "request").length, 1);
  await client.close();
});

test("startup timeout terminates and explicit close rejects pending work", async () => {
  TestWorker.handshake = false;
  const stalled = new CampaignSessionClient({ timeoutMs: 20 });
  const stalledWorker = TestWorker.instances.at(-1);
  try { await assert.rejects(stalled.ready(), /ready|timed out/i); }
  finally { TestWorker.handshake = true; await stalled.close(); }
  assert.equal(stalledWorker.terminated, true);
  const { client, worker } = await setup();
  const pending = client.snapshot("c");
  const rejection = assert.rejects(pending, /closed/i);
  await turn();
  await client.close();
  await rejection;
  assert.equal(worker.terminated, true);
});

test("failed post closes immediately and prevents subsequent sends", async () => {
  const { client, worker } = await setup();
  let attempts = 0;
  worker.postMessage = () => { attempts += 1; throw new Error("transport send failed"); };
  try {
    await assert.rejects(client.snapshot("c"), /could not be sent.*transport send failed/i);
    assert.equal(client.closed, true);
    assert.equal(worker.terminated, true);
    await assert.rejects(client.snapshot("c"), /closed/i);
    assert.equal(attempts, 1);
  } finally { client.close(); }
});
