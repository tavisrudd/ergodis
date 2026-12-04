import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
import test from 'node:test';

globalThis.crypto ??= webcrypto;
const wasmPath = process.env.ERGODIS_DATALOG_WASM;
test('public ModuleProvider loads the WASM ABI and verifies its Datalog formats', async t => {
  assert.ok(wasmPath, 'set ERGODIS_DATALOG_WASM to the built provider wasm');
  const hostSource = await readFile(new URL('../../../wasm/www/module-host.js', import.meta.url), 'utf8');
  const {ModuleProvider} = await import('data:text/javascript;base64,' + Buffer.from(hostSource).toString('base64'));
  const wasm = await readFile(wasmPath);
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', wasm)), byte => byte.toString(16).padStart(2, '0')).join('');
  const manifest = {
    abi: 1,
    capability: 'finite.datalog',
    schema: 'finite-boolean-datalog-rules.v1',
    target: 'wasm32-unknown-unknown',
    artifact: 'ergodis_datalog_module.wasm',
    sha256: digest,
    imports: [],
  };
  const provider = await ModuleProvider.load(manifest, wasm, 1 << 20);
  t.after(() => provider.close());

  const selector = name => {
    const readout = provider.descriptor.execution_contract.readouts.find(row => row.name === name);
    assert.ok(readout, `missing readout ${name}`);
    return readout.id;
  };
  const readout = name => provider.descriptor.execution_contract.readouts.find(row => row.name === name);
  assert.equal(readout('ranked-round-blocks-certificate').output_format, 'finite-boolean-ranked-round-blocks.v1');

  const source = {
    schema: 'finite-boolean-datalog-rules.v1',
    semiring: 'boolean',
    stability: 0,
    domain: 4,
    relations: [
      {name: 'edge', arity: 2, input: true},
      {name: 'path', arity: 2, input: false},
    ],
    facts: [
      {relation: 'edge', tuple: [0, 1], cost: 1},
      {relation: 'edge', tuple: [1, 2], cost: 1},
      {relation: 'edge', tuple: [2, 3], cost: 1},
    ],
    rules: [
      {head: {relation: 'path', terms: [{variable: 'X'}, {variable: 'Y'}]}, body: [{relation: 'edge', terms: [{variable: 'X'}, {variable: 'Y'}]}]},
      {head: {relation: 'path', terms: [{variable: 'X'}, {variable: 'Z'}]}, body: [{relation: 'path', terms: [{variable: 'X'}, {variable: 'Y'}]}, {relation: 'edge', terms: [{variable: 'Y'}, {variable: 'Z'}]}]},
    ],
    symmetries: [],
  };
  const call = (operation, handle, input, capacity = 1 << 20) => provider.call(operation, handle, input, capacity);
  const callHandle = (operation, handle, input) => {
    const response = call(operation, handle, input, 8);
    assert.equal(response.status, 0);
    assert.equal(response.output.length, 8);
    return new DataView(response.output.buffer, response.output.byteOffset, 8).getBigUint64(0, true);
  };
  const exec = (name, handle, value = undefined) => {
    const body = value === undefined ? new Uint8Array() : new TextEncoder().encode(JSON.stringify(value));
    const input = new Uint8Array(4 + body.length);
    new DataView(input.buffer).setUint32(0, selector(name), true);
    input.set(body, 4);
    return call(3, handle, input);
  };
  const json = response => {
    assert.equal(response.status, 0);
    return JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(response.output));
  };

  const plan = callHandle(1, 0n, new TextEncoder().encode(JSON.stringify(source)));
  const workspace = callHandle(2, plan, new Uint8Array());
  const summary = json(exec('evaluate-summary', workspace));
  assert.equal(summary.schema, 'datalog-result-summary.v1');
  assert.equal(summary.derived, 6);
  assert.deepEqual(summary.relations.map(row => row.tuples), [3, 6]);
  const page = json(exec('relation-page', workspace, {relation: 1, start: 0, count: 256}));
  assert.deepEqual(page.tuples, [[0, 1], [1, 2], [2, 3], [0, 2], [1, 3], [0, 3]]);

  const forms = [
    ['derivation-certificate', 'finite-boolean-derivation-certificate.v1', false],
    ['ranked-certificate', 'finite-boolean-ranked-certificate.v1', false],
    ['ranked-runs-certificate', 'finite-boolean-ranked-runs-certificate.v1', false],
    ['ranked-round-blocks-certificate', 'finite-boolean-ranked-round-blocks.v1', true],
  ];
  for (const [name, format, binary] of forms) {
    const result = exec(name, workspace);
    assert.equal(result.status, 0);
    const certificate = binary ? Array.from(result.output) : JSON.parse(new TextDecoder().decode(result.output));
    if (!binary) assert.equal(certificate.schema, format);
    const checked = json(exec('check-certificate', plan, {format, certificate}));
    assert.equal(checked.schema, 'finite-boolean-datalog-verification.v1');
    assert.equal(checked.certificate_schema, format);
    const replay = json(exec('replay-record', plan, {format, certificate, record: checked}));
    assert.equal(replay.confirmed, true);
  }

  assert.equal(call(4, plan, new Uint8Array(), 0).status, 5, 'plan release is BUSY while workspace is live');
  assert.equal(call(4, workspace, new Uint8Array(), 0).status, 0);
  assert.equal(call(4, plan, new Uint8Array(), 0).status, 0);
  assert.equal(exec('evaluate-summary', workspace).status, 2, 'released nonce-bound handles are stale');
  const rejected=provider.callWithDiagnostic(1,0n,new TextEncoder().encode('{}'),8);
  assert.equal(rejected.status,1);
  assert.equal(rejected.output.length,0);
  assert.equal(rejected.diagnostic.schema,'ergodis-diagnostic.v1');
  assert.equal(rejected.diagnostic.code,'ERG.CORE.SOURCE');
  assert.equal(rejected.diagnostic.operation,'prepare');
  assert.equal(exec('last-diagnostic',0n).status,2,'host retrieval consumes the diagnostic once');
});
