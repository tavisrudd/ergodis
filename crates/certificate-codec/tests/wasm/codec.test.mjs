import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const instance = new WebAssembly.Instance(module);
assert.equal(instance.exports.certificate_codec_fixture_suite(), 11);
assert.equal(instance.exports.certificate_scheduler_fixture_suite(), 9);
assert.equal(instance.exports.certificate_subset_fixture_suite(), 9);
assert.equal(instance.exports.certificate_scheduler_cardinality_suite(), 1);
assert.equal(instance.exports.certificate_dominance_source_suite(), 2);
assert.equal(instance.exports.certificate_composition_fixture_suite(), 4);
console.log('PASS: native-shared dense codec golden bytes, malformed frames, limits and I/O cases, plus scheduling root/partition, subset, dominance and composition source-binding cases in actual WASM');
