import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {runInNewContext} from 'node:vm';
import {stripe, compositionRequest, replay} from '../www/repair-model.js';

const pkg = new URL('../www/pkg/', import.meta.url);
const {default: init, CompositionDenseRequest, composeJson} = await import(new URL('ergodis_wasm.js', pkg));
await init({module_or_path: await readFile(new URL('ergodis_wasm_bg.wasm', pkg))});

test('actual bindings preserve JSON results and retain request-bound bytes', async () => {
  for (const name of ['compose.json', 'compose-gf4.json']) {
    const document = await readFile(new URL(`../../examples/data/${name}`, import.meta.url), 'utf8');
    const request = new CompositionDenseRequest(document);
    const other = new CompositionDenseRequest(`${document}\n`);
    try {
      const bytes = request.solveDense();
      assert.ok(bytes instanceof Uint8Array);
      assert.deepEqual(JSON.parse(request.resultJson(bytes)), JSON.parse(composeJson(document)));
      assert.throws(() => request.solveDense(), /consumed/);
      assert.throws(() => other.resultJson(bytes), /source/i);
      assert.throws(() => request.resultJson(bytes.subarray(0, bytes.length - 1)));
    } finally { request.free(); other.free(); }
  }
});

test('repair page inputs keep their exact plans, costs and work counts', () => {
  for (const disks of [8, 32, 256]) {
    const fragments = stripe(disks);
    const document = JSON.stringify(compositionRequest(fragments));
    const request = new CompositionDenseRequest(document);
    try {
      const bytes = request.solveDense();
      const result = JSON.parse(request.resultJson(bytes));
      assert.deepEqual(result, JSON.parse(composeJson(document)));
      const checked = replay(fragments, result.local_labels);
      assert.ok(checked.repairs);
      assert.equal(checked.reads.length, result.cost);
      assert.equal(result.local_labels.length, disks);
    } finally { request.free(); }
  }
});

test('repair worker clocks dense output before conversion and transfers its owned bytes', async () => {
  const events = [], sent = [];
  class CompositionDenseRequest {
    constructor(input) { assert.equal(input, 'request'); events.push('prepare'); }
    solveDense() { events.push('dense'); return new Uint8Array([1, 2, 3]); }
    resultJson(bytes) { assert.equal(bytes.length, 3); events.push('json'); return '{"feasible":true}'; }
    free() { events.push('free'); }
  }
  const self = {postMessage(message, transfer) { events.push('publish'); sent.push(structuredClone(message, {transfer})); }};
  const performance = {now() { events.push('clock'); return events.length; }};
  const source = (await readFile(new URL('../www/repair-worker.js', import.meta.url), 'utf8')).replace(/^import .*;\n/, '');
  runInNewContext(source, {self, performance, CompositionDenseRequest, init: async () => {}, JSON, String});
  await self.onmessage({data: {id: 7, input: 'request'}});
  assert.deepEqual(events, ['prepare', 'clock', 'dense', 'clock', 'json', 'publish', 'free']);
  assert.equal(sent[0].id, 7);
  assert.equal(sent[0].clock_scope, 'dense certificate output');
  assert.deepEqual([...sent[0].dense], [1, 2, 3]);
  assert.deepEqual(sent[0].result, {feasible: true});
});
