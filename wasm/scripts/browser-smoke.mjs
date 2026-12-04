import { spawn, spawnSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { openSync, closeSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { repositorySmoke } from './repository-smoke.mjs';
import { campaignUiSmoke } from "./campaign-ui-smoke.mjs";
import { showcaseSmoke } from "./showcase-smoke.mjs";
import { hoverStabilitySmoke } from "./hover-stability.mjs";
import { observeBrowserNetwork } from './browser-network-diagnostics.mjs';

const scriptDirectory = path.dirname(fileURLToPath(import.meta.url));
const webRoot = path.resolve(scriptDirectory, "../www");
const dataTests = spawnSync(process.execPath, ['--test', path.join(webRoot, 'overview-data.test.mjs')], { stdio: 'inherit' });
if (dataTests.error) throw dataTests.error;
if (dataTests.status !== 0) throw new Error('Overview comparison-data tests failed');
const admissionFixture = path.resolve(scriptDirectory, "../../tests/fixtures/admission_semantics.json");
const campaignFixture = path.resolve(scriptDirectory, "../../crates/session/tests/fixtures/campaign_semantics.json");
const chromium = process.env.CHROMIUM ?? "chromium";
const diagnosticArgs = process.env.ERGODIS_BROWSER_NET_LOG ? [`--log-net-log=${process.env.ERGODIS_BROWSER_NET_LOG}`] : [];
const diagnosticFd = process.env.ERGODIS_BROWSER_STDERR ? openSync(process.env.ERGODIS_BROWSER_STDERR, 'a') : null;
const browserStdio = ['ignore', 'ignore', diagnosticFd ?? 'ignore'];
const loadingOnly = process.env.ERGODIS_BROWSER_LOADING_ONLY === '1';
const showcaseOnly = process.env.ERGODIS_BROWSER_SHOWCASE_ONLY === '1';
if (loadingOnly && !Number(process.env.ERGODIS_BROWSER_LOADING_STRESS)) throw Error('Loading-only mode requires a stress count');

function reservePort() {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.once("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
}

function contentType(file) {
  return new Map([
    [".css", "text/css"],
    [".html", "text/html; charset=utf-8"],
    [".js", "text/javascript"],
    [".wasm", "application/wasm"],
  ]).get(path.extname(file)) ?? "application/octet-stream";
}

function serve(port) {
  const server = http.createServer(async (request, response) => {
    try {
      const requested = new URL(request.url, `http://${request.headers.host}`).pathname;
      const relative = requested === "/" ? "index.html" : requested.slice(1);
      const file = relative === "admission_semantics.json"
        ? admissionFixture
        : relative === "campaign_semantics.json"
        ? campaignFixture
        : path.resolve(webRoot, relative);
      if (file !== admissionFixture && file !== campaignFixture && !file.startsWith(`${webRoot}${path.sep}`)) {
        throw new Error("path escapes web root");
      }
      const body = await readFile(file);
      response.writeHead(200, { "content-type": contentType(file), "content-length": body.length,
        ...(process.env.ERGODIS_BROWSER_NO_CACHE ? { 'cache-control': 'no-store' } : {}) });
      response.end(body);
    } catch {
      if (!response.headersSent) response.writeHead(404);
      if (!response.writableEnded) response.end("not found");
    }
  });
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => resolve(server));
  });
}

async function campaignSmoke(webSocketUrl) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => { socket.addEventListener("open", resolve, { once: true }); socket.addEventListener("error", reject, { once: true }); });
  socket.send(JSON.stringify({ id: 3, method: "Runtime.evaluate", params: { awaitPromise: true, returnByValue: true, expression: `(async () => {
    const fixture = ${await readFile(campaignFixture, "utf8")};
    const wasm = await import(new URL('pkg/ergodis_wasm.js', location.href).href);
    await wasm.default();
    for (const [caseIndex, testCase] of fixture.cases.entries()) {
      const sessionId = 'campaign-smoke-' + caseIndex;
      const campaignId = 'campaign-' + caseIndex;
      const session = new wasm.CampaignSession(sessionId);
      let requestId = 1;
      const envelope = () => ({ schema: 1, session_id: sessionId, request_id: requestId++ });
      const create = { operation: 'Create', envelope: envelope(), campaign_id: campaignId, spec: testCase.spec };
      const created = JSON.parse(session.dispatchJson(JSON.stringify(create)));
      if (created.kind !== 'Campaign') throw new Error('create failed: ' + testCase.name);
      for (const [index, command] of testCase.commands.entries()) {
        const request = { operation: 'Apply', envelope: envelope(), campaign_id: campaignId,
          expected_revision: index, command };
        const encoded = JSON.stringify(request);
        const reply = session.dispatchJson(encoded);
        if (caseIndex === 0 && index === 0 && session.dispatchJson(encoded) !== reply) {
          throw new Error('retry changed response');
        }
        const applied = JSON.parse(reply);
        const expected = testCase.expected[index];
        if (applied.kind !== 'Applied' || applied.response.transition.outcome !== expected.outcome) {
          throw new Error('outcome mismatch: ' + testCase.name + ':' + index);
        }
        const snapshot = applied.response.transition.snapshot;
        for (const key of ['candidate_revision', 'evidence', 'executions', 'phase', 'spent_assignments', 'spent_cell_updates']) {
          if (snapshot[key] !== expected[key]) throw new Error('snapshot mismatch ' + key + ': ' + testCase.name);
        }
        if ((snapshot.result === null) !== (expected.result === null)) throw new Error('result presence mismatch');
        if (expected.result !== null && (snapshot.result.cost !== expected.result.cost || snapshot.result.coverage !== expected.result.coverage)) {
          throw new Error('result mismatch: ' + testCase.name);
        }
      }
      const checkpoint = JSON.parse(session.dispatchJson(JSON.stringify({ operation: 'Checkpoint', envelope: envelope(), campaign_id: campaignId })));
      const restored = new wasm.CampaignSession(sessionId + '-restored');
      const restore = JSON.parse(restored.dispatchJson(JSON.stringify({ operation: 'Restore', envelope: { schema: 1, session_id: sessionId + '-restored', request_id: 1 }, campaign_id: campaignId, checkpoint: checkpoint.response.checkpoint })));
      if (restore.kind !== 'Campaign' || restore.response.snapshot.evidence !== testCase.expected.at(-1).evidence) throw new Error('restore mismatch: ' + testCase.name);
    }
    return { passed: true, cases: fixture.cases.length };
  })()` } }));
  const reply = await new Promise((resolve, reject) => { socket.addEventListener("message", ({ data }) => { const message = JSON.parse(data); if (message.id === 3) resolve(message); }); socket.addEventListener("error", reject, { once: true }); });
  socket.close();
  if (!reply.result?.result?.value?.passed) throw new Error(`campaign smoke failed: ${JSON.stringify(reply)}`);
}

async function debuggingTarget(port, expectedUrl) {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const targets = await fetch(`http://127.0.0.1:${port}/json`).then((response) => response.json());
      const page = targets.find((target) => target.type === "page" && (!expectedUrl || target.url === expectedUrl));
      if (page) return page;
    } catch { /* Chromium is still starting. */ }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error("Chromium debugging target did not start");
}

async function smoke(webSocketUrl) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { awaitPromise: true, returnByValue: true, expression: `new Promise((resolve, reject) => { const until = performance.now() + 10000; const poll = () => { const state = document.documentElement?.dataset.smoke; if (state) resolve({ state, result: document.querySelector('#result').textContent }); else if (performance.now() >= until) reject(new Error('smoke timed out')); else setTimeout(poll, 25); }; poll(); })` } }));
  const reply = await new Promise((resolve, reject) => {
    socket.addEventListener("message", ({ data }) => { const message = JSON.parse(data); if (message.id === 1) resolve(message); });
    socket.addEventListener("error", reject, { once: true });
  });
  socket.close();
  const outcome = reply.result?.result?.value;
  if (outcome?.state !== "passed") throw new Error(`browser smoke failed: ${JSON.stringify(reply)}`);
  const result = JSON.parse(outcome.result);
  if (result.cost !== 1 || result.local_labels.length !== 2) throw new Error(`unexpected result: ${outcome.result}`);
}

async function reductionSmoke(webSocketUrl) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  socket.send(JSON.stringify({ id: 2, method: "Runtime.evaluate", params: {
    awaitPromise: true,
    returnByValue: true,
    expression: `(async () => {
      const fixture = ${await readFile(admissionFixture, "utf8")};
      const rejectionCases = [
        ['unsupported schema', (document) => { document.schema = 2; }],
        ['proof skip', (document) => { document.validation = 'Skip'; }],
        ['zero assignment budget', (document) => { document.budget.max_assignments = 0; }],
      ];
      for (const [name, mutate] of rejectionCases) {
        const document = structuredClone(fixture.cases[0].document);
        mutate(document);
        await window.ergodisRunReduction(document).then(
          () => { throw new Error('rejection accepted: ' + name); },
          () => undefined,
        );
      }
      const canonicalLabels = (document) => {
        const labels = new Map();
        for (const label of document.problem.labels) {
          const key = JSON.stringify(label.values);
          const prior = labels.get(key);
          if (prior === undefined || label.cost < prior.cost) {
            labels.set(key, { values: label.values, cost: label.cost });
          }
        }
        return [...labels.values()].sort((left, right) =>
          JSON.stringify(left.values).localeCompare(JSON.stringify(right.values)));
      };
      const compose = (document, labels) => {
        const problem = document.problem;
        const output = Array(problem.output_rows * problem.inner_cols).fill(0);
        for (let block = 0; block < problem.blocks.length; block += 1) {
          const matrix = problem.blocks[block];
          const label = labels[block];
          for (let row = 0; row < problem.output_rows; row += 1) {
            for (let column = 0; column < problem.inner_cols; column += 1) {
              for (let inner = 0; inner < problem.inner_rows; inner += 1) {
                output[row * problem.inner_cols + column] ^=
                  matrix[row * problem.inner_rows + inner] & label[inner * problem.inner_cols + column];
              }
            }
          }
        }
        return output;
      };
      for (const testCase of fixture.cases) {
        const result = await window.ergodisRunReduction(testCase.document);
        const expected = testCase.expected;
        const canonical = canonicalLabels(testCase.document);
        const retained = canonical.filter((label) =>
          label.values[testCase.document.candidate.parameters.coordinate] ===
          testCase.document.candidate.parameters.value);
        const checkedInvalid = testCase.document.validation === 'Check' && !expected.valid_restriction;
        if (checkedInvalid) {
          const choicesCanonical = result.choices?.every((choice) =>
            Number.isInteger(choice) && choice >= 0 && choice < canonical.length);
          const labelsMatch = choicesCanonical && result.local_labels.length === result.choices.length &&
            result.local_labels.every((label, index) =>
              JSON.stringify(label) === JSON.stringify(canonical[result.choices[index]].values));
          if (result.status !== 'Refuted' || !choicesCanonical || !labelsMatch ||
              compose(testCase.document, result.local_labels)
                .some((value, index) => value !== testCase.document.problem.target[index]) ||
              result.local_labels[result.rejected_block][testCase.document.candidate.parameters.coordinate] ===
                testCase.document.candidate.parameters.value) {
            throw new Error('refutation fixture mismatch: ' + testCase.name);
          }
        } else {
          const expectedValidation = testCase.document.validation === 'Check' ? 'Admitted' : 'Unchecked';
          const expectedCoverage = testCase.document.validation === 'Check'
            ? 'CompleteFiniteProblem'
            : 'RestrictedOnly';
          const answerMatches = expected.restricted_cost === null
            ? result.answer === null
            : result.answer !== null && result.answer.cost === expected.restricted_cost &&
              result.answer.local_labels.length === testCase.document.problem.blocks.length &&
              result.answer.local_labels.every((label) => retained.some((entry) =>
                JSON.stringify(entry.values) === JSON.stringify(label))) &&
              result.answer.local_labels.reduce((cost, label) => cost + canonical.find((entry) =>
                JSON.stringify(entry.values) === JSON.stringify(label)).cost, 0) === expected.restricted_cost &&
              compose(testCase.document, result.answer.local_labels)
                .every((value, index) => value === testCase.document.problem.target[index]);
          if (result.status !== 'Solved' || result.validation !== expectedValidation ||
              result.coverage !== expectedCoverage || result.retained_labels !== expected.retained_labels ||
              retained.length !== expected.retained_labels || !answerMatches) {
            throw new Error('admission fixture mismatch: ' + testCase.name);
          }
        }
      }
      return { passed: true, cases: fixture.cases.length };
    })()`,
  } }));
  const reply = await new Promise((resolve, reject) => {
    socket.addEventListener("message", ({ data }) => { const message = JSON.parse(data); if (message.id === 2) resolve(message); });
    socket.addEventListener("error", reject, { once: true });
  });
  socket.close();
  const outcome = reply.result?.result?.value;
  if (!outcome?.passed) throw new Error(`reduction smoke failed: ${JSON.stringify(reply)}`);
}

// ERGODIS_BROWSER_BASE_URL points the smoke at pages an already-running
// server publishes, for example http://127.0.0.1:8765/core, instead of the
// built-in static server.
const externalBase = process.env.ERGODIS_BROWSER_BASE_URL?.replace(/\/+$/, "");
const webPort = externalBase ? null : await reservePort();
const webOrigin = externalBase ?? `http://127.0.0.1:${webPort}`;
const debugPort = await reservePort();
const profile = await mkdtemp(path.join(os.tmpdir(), "ergodis-wasm-smoke-"));
const server = externalBase ? null : await serve(webPort);
let browser = spawn(chromium, ["--headless", "--no-sandbox", "--disable-gpu", ...diagnosticArgs, `--remote-debugging-port=${debugPort}`, `--user-data-dir=${profile}`, `${webOrigin}/${loadingOnly ? 'bundle.html' : 'campaign.html?smoke'}`], { stdio: browserStdio, detached: true });
let networkObserver;
try {
  const target = await debuggingTarget(debugPort);
  networkObserver = await observeBrowserNetwork(debugPort, process.env.ERGODIS_BROWSER_REQUEST_LOG);
  if (showcaseOnly) {
    await showcaseSmoke(target.webSocketDebuggerUrl, webOrigin, { onlyPages: process.env.ERGODIS_SHOWCASE_PAGES?.split(','), accessPageUrl: process.env.ERGODIS_ACCESS_PAGE_URL });
    console.log('browser-smoke: selected live showcase pages passed');
  } else if (loadingOnly) {
    await campaignUiSmoke(target.webSocketDebuggerUrl, webOrigin);
    console.log('browser-smoke: isolated disposable-worker loading stress passed');
  } else {
  let transientError;
  for (let attempt = 0; attempt < 20; attempt += 1) {
    try {
      await smoke(target.webSocketDebuggerUrl);
      await reductionSmoke(target.webSocketDebuggerUrl);
      await campaignSmoke(target.webSocketDebuggerUrl);
      transientError = undefined;
      break;
    } catch (error) {
      // Cross-origin isolation can swap the page into a new process while it
      // loads; both messages mean the page context is not ready yet.
      if (!/Execution context was destroyed|Cannot find default execution context/.test(String(error))) throw error;
      transientError = error;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }
  if (transientError) throw transientError;
  // The campaign UI smoke leaves the bundle page open for the repository smoke.
  await showcaseSmoke(target.webSocketDebuggerUrl, webOrigin, { onlyPages: process.env.ERGODIS_SHOWCASE_PAGES?.split(','), accessPageUrl: process.env.ERGODIS_ACCESS_PAGE_URL });
  // Hovering or focusing any element never resizes a panel or the page.
  await hoverStabilitySmoke(target.webSocketDebuggerUrl, webOrigin);
  await campaignUiSmoke(target.webSocketDebuggerUrl, webOrigin);
  await repositorySmoke(target.webSocketDebuggerUrl, 'prepare', webOrigin);
  // Kill our entire owned Chromium process group, then reopen the same profile
  // and origin. This is a browser-process crash gate, not a power-loss test.
  const crashed = new Promise(resolve => browser.once('exit', resolve));
  process.kill(-browser.pid, 'SIGKILL');
  await crashed;
  networkObserver?.close();
  browser = spawn(chromium, ["--headless", "--no-sandbox", "--disable-gpu", ...diagnosticArgs, `--remote-debugging-port=${debugPort}`, `--user-data-dir=${profile}`, `${webOrigin}/bundle.html`], { stdio: browserStdio, detached: true });
  const recovered = await debuggingTarget(debugPort, `${webOrigin}/bundle.html`);
  networkObserver = await observeBrowserNetwork(debugPort, process.env.ERGODIS_BROWSER_REQUEST_LOG);
  await repositorySmoke(recovered.webSocketDebuggerUrl, 'recover', webOrigin);
  console.log("browser-smoke: passed (composition, reduction/runtime corpora, campaign controls/Worker checkpoints, live showcase pages, hover layout stability, offline bundle inspection)");
  }
} finally {
  networkObserver?.close();
  if (browser.exitCode === null) {
    const exited = new Promise((resolve) => browser.once("exit", resolve));
    process.kill(-browser.pid, "SIGTERM");
    await exited;
  }
  if (server) await new Promise((resolve) => server.close(resolve));
  await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  if (diagnosticFd !== null) closeSync(diagnosticFd);
}
