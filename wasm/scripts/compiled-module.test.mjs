import assert from 'node:assert/strict';
import test from 'node:test';

const emptyModule = new Uint8Array([0,97,115,109,1,0,0,0]);
let sequence = 0;
const fresh = () => import(`../www/compiled-module.js?test=${++sequence}`);
const response = (bytes = emptyModule, type = 'application/wasm') => new Response(bytes, { headers: { 'content-type': type } });

test('concurrent callers share compiled code, with isolated instance memory', async t => {
  let calls = 0, release;
  t.mock.method(globalThis, 'fetch', () => { calls++; return new Promise(resolve => { release = resolve; }); });
  const { compiledCoreModule } = await fresh();
  const first = compiledCoreModule(), second = compiledCoreModule();
  assert.equal(first, second);
  // A one-page memory exported by a minimal real WASM module.
  release(response(new Uint8Array([...emptyModule,5,3,1,0,1,7,10,1,6,109,101,109,111,114,121,2,0])));
  const module = await first;
  assert.ok(module instanceof WebAssembly.Module);
  assert.equal(await second, module);
  assert.equal(await compiledCoreModule(), module);
  assert.equal(calls, 1);
  const a = await WebAssembly.instantiate(module), b = await WebAssembly.instantiate(module);
  new Uint8Array(a.exports.memory.buffer)[0] = 42;
  assert.equal(new Uint8Array(b.exports.memory.buffer)[0], 0);
});

test('failed download fans out; only a new explicit call starts another attempt', async t => {
  let calls = 0;
  t.mock.method(globalThis, 'fetch', async () => { calls++; return calls === 1 ? new Response('', { status: 503 }) : response(); });
  const { compiledCoreModule } = await fresh();
  const first = compiledCoreModule(), second = compiledCoreModule();
  await assert.rejects(first, /503/);
  await assert.rejects(second, /503/);
  assert.equal(calls, 1);
  assert.ok(await compiledCoreModule() instanceof WebAssembly.Module);
  assert.equal(calls, 2);
});

test('invalid code is rejected, never silently re-fetched', async t => {
  let calls = 0;
  t.mock.method(globalThis, 'fetch', async () => { calls++; return response(new Uint8Array([1])); });
  const { compiledCoreModule } = await fresh();
  await assert.rejects(compiledCoreModule(), WebAssembly.CompileError);
  assert.equal(calls, 1);
});

test('non-WASM MIME uses the same response bytes without another fetch', async t => {
  let calls = 0;
  t.mock.method(globalThis, 'fetch', async () => { calls++; return response(emptyModule, 'application/octet-stream'); });
  const { compiledCoreModule } = await fresh();
  assert.ok(await compiledCoreModule() instanceof WebAssembly.Module);
  assert.equal(calls, 1);
});

test('offline preparation deducts loading time from the existing action deadline', async t => {
  t.mock.method(globalThis, 'fetch', async () => response());
  const clock = [100, 12100, 20000, 50000];
  t.mock.method(performance, 'now', () => clock.shift());
  const { prepareOfflineModule } = await fresh();
  assert.equal((await prepareOfflineModule()).remainingMs, 18000);
  await assert.rejects(prepareOfflineModule(), /timed out during engine loading/);
  assert.equal(clock.length, 0);
});

test('loading deadline aborts shared fetch and releases the cache for a later action', async t => {
  let fire, signal, calls = 0, cleared = 0;
  t.mock.method(globalThis, 'setTimeout', fn => { fire = fn; return 17; });
  t.mock.method(globalThis, 'clearTimeout', id => { assert.equal(id, 17); cleared++; });
  t.mock.method(globalThis, 'fetch', async (_, options) => {
    calls++; signal = options.signal;
    return new Promise((resolve, reject) => signal.addEventListener('abort', () => reject(Error('aborted')), { once: true }));
  });
  const { compiledCoreModule } = await fresh();
  const first = compiledCoreModule(), second = compiledCoreModule();
  fire();
  await assert.rejects(first, /timed out/);
  await assert.rejects(second, /timed out/);
  assert.equal(signal.aborted, true);
  assert.equal(calls, 1);
  assert.equal(cleared, 1);
  t.mock.method(globalThis, 'fetch', async () => response());
  assert.ok(await compiledCoreModule() instanceof WebAssembly.Module);
});

test('late completion of timed-out loading cannot replace the next action cache', async t => {
  let fire, finishOld, calls = 0;
  let compilations = 0, observeOld;
  const oldCompiled = new Promise(resolve => { observeOld = resolve; });
  const compile = WebAssembly.compileStreaming.bind(WebAssembly);
  t.mock.method(WebAssembly, 'compileStreaming', input => {
    const result = compile(input);
    if (++compilations === 2) observeOld(result);
    return result;
  });
  t.mock.method(globalThis, 'setTimeout', fn => { fire = fn; return 1; });
  t.mock.method(globalThis, 'clearTimeout', () => {});
  // Deliberately ignore abort, as already-running compilation cannot be aborted.
  t.mock.method(globalThis, 'fetch', async () => {
    calls++;
    return calls === 1 ? new Promise(resolve => { finishOld = resolve; }) : response();
  });
  const { compiledCoreModule } = await fresh();
  const first = compiledCoreModule();
  fire();
  await assert.rejects(first, /timed out/);
  const second = compiledCoreModule(), module = await second;
  finishOld(response());
  // Let the obsolete compilation finish before inspecting the retained attempt.
  await oldCompiled;
  assert.equal(compiledCoreModule(), second);
  assert.equal(await compiledCoreModule(), module);
  assert.equal(calls, 2);
});
