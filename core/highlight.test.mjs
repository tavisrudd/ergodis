// Run with `node --test wasm/www/highlight.test.mjs`.
import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import test from 'node:test';
import { highlight } from './highlight.js';

const root = new URL('../../', import.meta.url);
const plain = html => html.replace(/<\/?span[^>]*>/g, '').replace(/&(amp|lt|gt|quot);/g, (_, name) => ({ amp: '&', lt: '<', gt: '>', quot: '"' })[name]);
/** The tokens of `text` as `class:text`, in order. */
const tokens = (text, lang) => [...highlight(text, lang).matchAll(/<span class="hl-(\w)">(.*?)<\/span>/gs)].map(([, cls, body]) => `${cls}:${plain(body)}`);

/** Fenced blocks of a Markdown text, as [language, text]. */
function fences(markdown) {
  const blocks = [], lines = markdown.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const open = /^\s*```(\S*)\s*$/.exec(lines[i]);
    if (!open) continue;
    const from = ++i;
    while (i < lines.length && !lines[i].trim().startsWith('```')) i++;
    blocks.push([open[1], lines.slice(from, i).join('\n')]);
  }
  return blocks;
}

// What each language must colour, written by hand.
const EXPECTED = {
  sh: [
    ['cargo run --release -- schedule --input a.json  # one', ['f:cargo', 'a:--release', 'a:--input', 'c:# one']],
    ['nix run path:./nix#serve', ['f:nix']],
    ['nix develop path:./nix -c \\\n  cargo build', ['f:nix', 'a:-c']],
    ['export BIN="$(realpath ../x)"\nROUNDS=9 scripts/run.sh | jq -r .a', ['k:export', 'v:BIN', 's:"$(realpath ../x)"', 'v:ROUNDS', 'n:9', 'f:scripts/run.sh', 'f:jq', 'a:-r']],
    [`echo '{"a": 1}' | ergodis assign`, ['f:echo', `s:'{"a": 1}'`, 'f:ergodis']],
    ['n=$((count + 1))\nm=$(wc -l)', ['v:n', 'n:1', 'v:m', 'f:wc', 'a:-l']],
    ['uv venv <venv>\n<venv>/bin/python -m pip', ['f:uv', 'f:<venv>/bin/python', 'a:-m']],
    ["ergodis smt <<'EOF'\n(check-sat)\nEOF\nls", ['f:ergodis', "s:'EOF'", 'c:(', 'k:check-sat', 'c:)', 'f:ls']],
    ["ergodis css --input - <<'EOF'\n{\"a\": 5}\nEOF", ['f:ergodis', 'a:--input', "s:'EOF'", 'a:"a"', 'n:5']],
    // Prompts and output are not commands.
    ['$ ergodis smt a.smt2\nunsat 12\n$ ls \\\n  -l\nfile --flag', ['c:$ ', 'f:ergodis', 'c:$ ', 'f:ls', 'a:-l']],
  ],
  json: [['{"a": [1, -2.5e3, true], "b": "x: \\"y\\""}', ['a:"a"', 'n:1', 'n:-2.5e3', 'k:true', 'a:"b"', 's:"x: \\"y\\""']]],
  python: [
    ['from ergodis import Client  # note', ['k:from', 'k:import', 't:Client', 'c:# note']],
    ["@cache\ndef f(x: int):\n    return f'{x}' + \"\"\"a\nb\"\"\" + g(2)", ['a:@cache', 'k:def', 'f:f', 't:int', 'k:return', "s:f'{x}'", 's:"""a\nb"""', 'f:g', 'n:2']],
  ],
  pseudocode: [['cost = load(table, key)\nreturn cost', ['f:load', 'k:return']]],
  js: [
    ["import { smt } from 'ergodis'; // x", ['k:import', 'k:from', "s:'ergodis'", 'c:// x']],
    ['const r = await solve(`a${b}`, /x"\\/y/g, 3 / 2);', ['k:const', 'k:await', 'f:solve', 's:`a${b}`', 's:/x"\\/y/g', 'n:3', 'n:2']],
  ],
  ts: [['let n: number = new Map();', ['k:let', 't:number', 'k:new', 't:Map']]],
  rust: [["let x: Vec<u8> = vec![b'a', 1u8]?; // y", ['k:let', 't:Vec', 't:u8', 'a:vec!', "s:b'a'", 'n:1u8', 'c:// y']]],
  prolog: [['path(X, z) :- edge(X, 3). % c', ['f:path', 'v:X', 'a:z', 'k::-', 'f:edge', 'v:X', 'n:3', 'c:% c']]],
  smt: [
    ['(declare-const len_x Int) ; a (b)', ['c:(', 'k:declare-const', 't:Int', 'c:)', 'c:; a (b)']],
    ['(assert (=> (<= x1 12) true))', ['c:(', 'k:assert', 'c:(', 'v:=>', 'c:(', 'v:<=', 'n:12', 'c:)', 'k:true', 'c:)', 'c:)']],
    ['(set-option :produce-models true)\nunsat\nsat\nunsat-core', ['c:(', 'k:set-option', 'a::produce-models', 'k:true', 'c:)', 'k:unsat', 's:sat']],
  ],
  lean: [["theorem a_b' : P := by decide -- c", ['k:theorem', "f:a_b'", 't:P', 'k:by', 'k:decide', 'c:-- c']], ['/- x\n y -/\n#eval 2', ['c:/- x\n y -/', 'a:#eval', 'n:2']]],
  toml: [['[dependencies]\nergodis = { version = "0.9", default-features = false } # c', ['t:[dependencies]', 'a:ergodis', 'a:version', 's:"0.9"', 'a:default-features', 'k:false', 'c:# c']]],
  sql: [["SELECT count(*) AS n FROM t WHERE a='it''s' LIMIT 10", ['k:SELECT', 'f:count', 'k:AS', 'k:FROM', 'k:WHERE', "s:'it''s'", 'k:LIMIT', 'n:10']]],
  pyret: [['import js-file("a.js") as E\nx-is = E.slice-program([list: 1, "s"]) # c', ['k:import', 'k:js-file', 's:"a.js"', 'k:as', 'f:slice-program', 'c:[list:', 'n:1', 's:"s"', 'c:# c']]],
  liquid: [
    ['fun f(xs) -> {v: Int | ???}:  # len(xs) >= 1', ['k:fun', 'f:f', 't:Int', 'c:# len(xs) >= 1']],
    ["2*mid <= lo && bal_a' == if1 // note", ['n:2', 'c:// note']],
  ],
  mlir: [['%0 = arith.constant 1 : i32', ['v:%0', 'f:arith.constant', 'n:1', 't:i32']]],
  wat: [['(func $f (param i32) i32.const 7) ;; c', ['k:func', 'v:$f', 'k:param', 't:i32', 'f:i32.const', 'n:7', 'c:;; c']]],
};

for (const [lang, cases] of Object.entries(EXPECTED)) test(`${lang} tokens`, () => {
  for (const [text, expected] of cases) {
    assert.equal(plain(highlight(text, lang)), text);
    assert.deepEqual(tokens(text, lang), expected, text);
  }
});

test('an unknown language is only escaped', () => {
  for (const lang of ['text', '', undefined, 'constructor']) assert.equal(highlight('a < "b" & 1', lang), 'a &lt; &quot;b&quot; &amp; 1');
});

test('unfinished code keeps its text in every language', () => {
  for (const lang of Object.keys(EXPECTED)) for (const text of ['"', "'a", '`', '/* x', '(; y', '<<EOF\nx', '\\', '$', '|a', '"""', '\n\n', '<b>&amp;</b>', '/-', '[', 'é ⟨β₀⟩ 𝔽']) {
    assert.equal(plain(highlight(text, lang)), text, `${lang}: ${text}`);
  }
});

test('every sample of the documentation keeps its text and has tokens', async () => {
  const docs = (await readdir(new URL('docs/', root), { recursive: true })).filter(f => f.endsWith('.md')).map(f => `docs/${f}`);
  const files = [...docs, 'README.md', 'DESIGN.md', 'OPTIMIZATION.md', 'BENCHMARKS.md', 'python/README.md', 'python/PYPI.md', 'wasm/README.md', 'wasm/npm/package/README.md', 'lean/README.md'];
  let samples = 0;
  for (const file of files) for (const [lang, text] of fences(await readFile(new URL(file, root), 'utf8'))) {
    assert.notEqual(lang, '', `${file}: a block has no language: ${text.slice(0, 60)}`);
    assert.equal(plain(highlight(text, lang)), text, file);
    if (['text', 'math', 'mermaid'].includes(lang)) continue;
    assert(tokens(text, lang).length, `${file}: no tokens in a ${lang} block: ${text.slice(0, 60)}`);
    samples++;
  }
  assert(samples > 0);
});

test('every static sample of the browser pages names a language and keeps its text', async () => {
  const here = new URL('./', import.meta.url);
  let samples = 0;
  for (const file of (await readdir(here)).filter(f => f.endsWith('.html'))) {
    for (const [, attributes, body] of (await readFile(new URL(file, here), 'utf8')).matchAll(/<pre\b[^>]*><code([^>]*)>([\s\S]*?)<\/code>/g)) {
      const lang = /language-([\w-]+)/.exec(attributes)?.[1], text = plain(body);
      assert(lang, `${file}: a sample names no language`);
      assert.equal(plain(highlight(text, lang)), text, file);
      assert(tokens(text, lang).length, file);
      samples++;
    }
  }
  assert(samples > 0);
});
