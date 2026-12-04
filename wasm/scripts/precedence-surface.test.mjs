// The browser package's precedence schedule surface reproduces the fixture
// that the native boundary test checks, cell by cell. Build the package first
// with `nix run .#wasm-build`.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

const pkg = new URL('../www/pkg/', import.meta.url);
const { default: init, PrecedenceSurfaceKernel } = await import(new URL('ergodis_wasm.js', pkg));
await init({ module_or_path: await readFile(new URL('ergodis_wasm_bg.wasm', pkg)) });
const cases = JSON.parse(await readFile(new URL('../tests/fixtures/precedence_parity.json', import.meta.url), 'utf8'));

/** Capacity vectors from one to each maximum, first dimension fastest. */
function grid(maxima) {
  let cells = [[]];
  for (const maximum of maxima) cells = Array.from({ length: maximum }, (_, v) => cells.map(cell => [...cell, v + 1])).flat();
  return cells;
}

test('every cell matches the native answers', () => {
  const modes = new Set();
  for (const { input, refused = false, answers } of cases) {
    const kernel = new PrecedenceSurfaceKernel(JSON.stringify(input));
    let stopped = false;
    try { while (!kernel.advance(5)) { /* stepwise build */ } } catch (error) { assert.match(String(error), /WorkspaceLimit/); stopped = true; }
    assert.equal(stopped, refused);
    const cells = grid(input.maxima);
    assert.equal(cells.length, answers.length);
    cells.forEach((capacity, i) => assert.deepEqual(JSON.parse(kernel.queryJson(Uint16Array.from(capacity))), answers[i], `capacity ${capacity}`));
    const counters = JSON.parse(kernel.countersJson());
    assert.equal(counters.built, counters.mode === 'search' && !refused);
    assert.equal(counters.exhausted, refused);
    modes.add(`${counters.mode}:${refused}`);
    kernel.free();
  }
  assert.deepEqual([...modes].sort(), ['bounds:false', 'search:false', 'search:true']);
});

test('past the state capacity every budget keeps a schedule and a lower bound', () => {
  const { input } = cases.find(c => c.refused);
  const kernel = new PrecedenceSurfaceKernel(JSON.stringify(input));
  assert.throws(() => { while (!kernel.advance(100)) { /* search */ } }, /WorkspaceLimit/);
  assert.throws(() => kernel.advance(1), /WorkspaceLimit/);
  const gaps = grid(input.maxima).map(capacity => JSON.parse(kernel.queryJson(Uint16Array.from(capacity)))).filter(a => a.slots !== null && a.lower < a.slots);
  assert.ok(gaps.length > 0);
  kernel.free();
});
