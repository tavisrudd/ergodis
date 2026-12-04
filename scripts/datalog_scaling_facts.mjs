#!/usr/bin/env node
// Write the facts of one Datalog scaling instance from the browser examples'
// own generators, so the native comparison runs exactly the instances the
// pages run at the same size.
//
// usage: datalog_scaling_facts.mjs QUERY SIZE FACT_DIR
//   QUERY is blast-core, blast-mid, blast-closure or access.
//
// Each input relation is written as FACT_DIR/<relation>.facts, tab-separated
// unsigned decimal tuples, one per line. FACT_DIR/meta.json records the
// Datalog domain, the row bound the page hands the evaluator (`max_rows`,
// absent where there is no page), the fact count of each relation and the
// instance's parameters. `blast-core` marks the most popular core library vulnerable and
// `blast-mid` the most popular framework, a package in the middle layer;
// `blast-closure` writes the dependency facts alone.
import { mkdirSync, openSync, writeSync, closeSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const here = new URL('../wasm/www/', import.meta.url);
const [query, sizeText, factDir] = process.argv.slice(2);
if (!query || !sizeText || !factDir) {
  console.error('usage: datalog_scaling_facts.mjs QUERY SIZE FACT_DIR');
  process.exit(2);
}
const size = Number(sizeText);
if (!Number.isSafeInteger(size) || size <= 0) throw Error(`bad size ${sizeText}`);
mkdirSync(factDir, { recursive: true });

/** Write a flat column of `arity`-wide tuples as tab-separated decimals. */
function writeFacts(name, flat, arity) {
  const fd = openSync(join(factDir, `${name}.facts`), 'w');
  const chunk = Buffer.allocUnsafe(1 << 20);
  let at = 0;
  const digits = Buffer.allocUnsafe(10);
  for (let i = 0; i < flat.length; i++) {
    let value = flat[i];
    if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) throw Error(`${name}: bad value ${value}`);
    let n = 0;
    do { digits[n++] = 48 + (value % 10); value = Math.floor(value / 10); } while (value);
    if (at + n + 1 > chunk.length) { writeSync(fd, chunk, 0, at); at = 0; }
    while (n) chunk[at++] = digits[--n];
    chunk[at++] = (i + 1) % arity ? 9 : 10;
  }
  writeSync(fd, chunk, 0, at);
  closeSync(fd);
  return flat.length / arity;
}

/** A relation given as `[a, b]` pairs or as one flat column. */
const flatten = rows => (ArrayBuffer.isView(rows) ? rows : Uint32Array.from(rows.flat()));

const meta = { query, size, generator: null, facts: {} };
if (query.startsWith('blast')) {
  const model = await import(new URL('blast-model.js', here));
  const registry = model.ecosystem(size);
  meta.generator = 'wasm/www/blast-model.js ecosystem(total)';
  meta.domain = registry.total;
  // The page's row bound: every package can be affected. The closure has no
  // page, and so no bound of its own.
  if (query !== 'blast-closure') meta.max_rows = registry.total;
  meta.layer_counts = registry.counts;
  meta.facts.depends = writeFacts('depends', registry.edges, 2);
  if (query !== 'blast-closure') {
    // Position 0 of a layer is its most popular package.
    const layer = { 'blast-core': 0, 'blast-mid': 2 }[query];
    if (layer === undefined) throw Error(`unknown query ${query}`);
    meta.vulnerable = registry.starts[layer];
    meta.vulnerable_layer = layer;
    meta.facts.vulnerable = writeFacts('vulnerable', Uint32Array.of(meta.vulnerable), 1);
  }
} else if (query === 'access') {
  const model = await import(new URL('access-model.js', here));
  const org = model.organisation(size);
  // The prepared source the page evaluates: its domain and fact columns.
  const src = model.source(org);
  meta.generator = 'wasm/www/access-model.js organisation(total), source(org)';
  meta.domain = src.domain;
  // The page's row bound, computed by the generator from the group nesting.
  meta.max_rows = src.max_rows;
  meta.users = org.users;
  meta.groups = org.groups;
  src.relations.forEach((relation, i) => {
    if (relation.input) meta.facts[relation.name] = writeFacts(relation.name, flatten(src.facts[i]), relation.arity);
  });
} else {
  throw Error(`unknown query ${query}`);
}
writeFileSync(join(factDir, 'meta.json'), `${JSON.stringify(meta)}\n`);
console.log(JSON.stringify(meta));
