// Reuse the canonical synthetic fixture; do not add a second bundle encoder.
import { readFile, writeFile } from 'node:fs/promises';
const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/bundles.json', import.meta.url), 'utf8'));
await writeFile(new URL('../www/example.bundle', import.meta.url), new Uint8Array(fixture.supported));
console.log('Wrote example.bundle from the supported synthetic fixture.');
