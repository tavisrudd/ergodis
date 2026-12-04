// Replay every budget through the live page's disposable module Worker.
// Usage: node precedence-capacity-smoke.mjs INSTANCES OUTPUT [BASE_URL]
import { spawn, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const [fixturesPath, outputPath, base = 'http://127.0.0.1:8765/core/'] = process.argv.slice(2);
if (!fixturesPath || !outputPath) throw Error('Expected instances and output paths');
const fixtures = JSON.parse(await readFile(fixturesPath, 'utf8'));
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const metadata = {
  source_revision: execFileSync('git', ['-C', root, 'rev-parse', 'HEAD'], {encoding:'utf8'}).trim(),
  source_dirty: Boolean(execFileSync('git', ['-C', root, 'status', '--porcelain'], {encoding:'utf8'}).trim()),
  instances_sha256: hash(await readFile(fixturesPath)),
  wasm_sha256: hash(Buffer.from(await (await fetch(new URL('pkg/ergodis_wasm_bg.wasm', base))).arrayBuffer())),
  protocol: 'One diagnostic run per capacity and instance, fresh module Worker, full independent witness replay. Browser time is not a native solver ranking.',
};
const profile = await mkdtemp(path.join(os.tmpdir(), 'precedence-browser-'));
const browser = spawn(process.env.CHROMIUM ?? 'chromium', [
  '--headless', '--no-sandbox', '--disable-gpu', '--remote-debugging-port=0',
  `--user-data-dir=${profile}`, 'about:blank',
], { stdio: 'ignore' });
let socket;
try {
  let port;
  for (let i = 0; i < 100; i++) {
    try { port = Number((await readFile(path.join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0]); break; }
    catch { await new Promise(resolve => setTimeout(resolve, 100)); }
  }
  if (!port) throw Error('Chromium did not start');
  const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  socket = new WebSocket(targets.find(target => target.type === 'page').webSocketDebuggerUrl);
  await new Promise(resolve => socket.addEventListener('open', resolve, { once: true }));
  let id = 0;
  const pending = new Map();
  socket.addEventListener('message', event => {
    const message = JSON.parse(event.data);
    if (!message.id) return;
    const item = pending.get(message.id);
    pending.delete(message.id);
    message.error ? item.reject(message.error) : item.resolve(message.result);
  });
  const send = (method, params = {}) => new Promise((resolve, reject) => {
    pending.set(++id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params }));
  });
  await send('Page.enable');
  await send('Page.navigate', { url: new URL('index.html', base).href });
  await new Promise(resolve => setTimeout(resolve, 1000));
  const records = [];
  for (const fixture of fixtures) for (const capacity of [262144, 524288]) {
    const expression = `(async () => {
      const fixture = ${JSON.stringify(fixture)};
      const {RolloutClient, STATE_CAPACITY} = await import(${JSON.stringify(new URL('rollout-model.js', base).href)});
      if (STATE_CAPACITY !== 524288) throw Error('Unexpected page capacity');
      const client = new RolloutClient();
      const cells = [];
      for (let y = 1; y <= fixture.maxima[1]; y++) for (let x = 1; x <= fixture.maxima[0]; x++) cells.push([x,y]);
      const start = performance.now();
      try {
        const result = await client.plan({predecessors:fixture.predecessors,loads:fixture.loads,maxima:fixture.maxima,state_capacity:${capacity}},cells);
        for (let cell = 0; cell < cells.length; cell++) {
          const answer = result.answers[cell];
          if (answer.slots == null) { if (answer.batches.length) throw Error('Infeasible answer has a witness'); continue; }
          if (answer.batches.length !== answer.slots || answer.lower > answer.slots) throw Error('Invalid answer bounds');
          const finished = new Int32Array(fixture.tasks).fill(-1);
          answer.batches.forEach((batch, round) => {
            if (!batch.length) throw Error('Empty round');
            const used = [0,0];
            for (const task of batch) {
              if (task < 0 || task >= fixture.tasks || finished[task] >= 0) throw Error('Invalid task occurrence');
              for (const predecessor of fixture.predecessors[task]) if (finished[predecessor] < 0 || finished[predecessor] >= round) throw Error('Precedence violation');
              finished[task] = round;
              used.forEach((_, d) => used[d] += fixture.loads[task][d]);
            }
            used.forEach((value,d) => {if(value > cells[cell][d]) throw Error('Capacity violation');});
          });
          if (finished.includes(-1)) throw Error('Missing task');
        }
        return {...result,totalMs:performance.now()-start};
      } finally {client.close();}
    })()`;
    const response = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, timeout: 180000 });
    if (response.exceptionDetails) throw Error(JSON.stringify(response.exceptionDetails));
    const result = response.result.value;
    const proved = result.answers.filter(answer => answer.slots != null && answer.slots === answer.lower).length;
    if (fixture.name === 'random-56-12' && capacity === 524288 && proved !== 16) throw Error('Target did not close');
    records.push({name:fixture.name,state_capacity:capacity,proved,...result});
    console.log(fixture.name, capacity, proved, result.counters.workspace_bytes, result.prepareMs.toFixed(1));
    await writeFile(outputPath, JSON.stringify({base_url:base,metadata,records}, null, 2) + '\n');
  }
} finally {
  socket?.close();
  browser.kill();
}
