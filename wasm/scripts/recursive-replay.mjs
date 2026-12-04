// Replay native observations through a real Node-target wasm-bindgen package.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';

const [packageDir, transcriptPath] = process.argv.slice(2);
assert.ok(packageDir && transcriptPath, 'usage: node recursive-replay.mjs PACKAGE_DIR TRANSCRIPT');
const require = createRequire(import.meta.url);
const { RecursiveSession, LineageSession } = require(path.resolve(packageDir, 'ergodis_wasm.js'));
const transcript = JSON.parse(fs.readFileSync(transcriptPath, 'utf8'));
assert.equal(transcript.schema, 1);
let observations = 0;
for (const [name, construct, observe, mutate] of [
  ['recursive', data => new RecursiveSession(JSON.stringify(data.source), data.max_updates), 'snapshotJson', 'replaceJson'],
  ['lineage', data => new LineageSession(JSON.stringify(data.input)), 'readoutJson', 'setOriginJson'],
]) {
  const data = transcript[name];
  const session = construct(data);
  assert.deepEqual(JSON.parse(session[observe]()), data.initial);
  observations++;
  for (const step of data.steps) {
    if (step.error !== null) {
      assert.throws(() => session[mutate](JSON.stringify(step.request)), error => String(error) === step.error);
    } else {
      assert.deepEqual(JSON.parse(session[mutate](JSON.stringify(step.request))), step.snapshot);
    }
    assert.deepEqual(JSON.parse(session[observe]()), step.snapshot);
    observations++;
  }
  session.free();
}
console.log(JSON.stringify({schema: 1, status: 'native_wasm_exact', observations}));
