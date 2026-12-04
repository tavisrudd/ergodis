// Syntax highlighting for the code the Demos show: Rust, MLIR, the
// WebAssembly text format and Datalog rules. `highlight(text, lang)` returns escaped HTML with
// token spans styled by demo.css; text in any other language is only escaped.
//
// Each language is an ordered list of [class, pattern] rules tried at every
// position; the first match wins, and unmatched characters pass through.

const escape = text => text.replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const words = list => new RegExp(`\\b(?:${list.split(' ').join('|')})\\b`, 'y');

const STRING = [/"(?:[^"\\\n]|\\.)*"/y];
const NUMBER = /\b(?:0x[0-9a-fA-F_]+|0b[01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)(?:[iu](?:8|16|32|64|128|size)|f32|f64)?\b/y;

const RULES = {
  datalog: [
    ['c', /%[^\n]*/y], ['c', /\/\/[^\n]*/y],
    ['s', /"(?:[^"\\\n]|\\.)*"/y],
    ['k', /:-|←/y],
    ['k', words('not min max count sum')],
    ['f', /\b[a-z_][A-Za-z0-9_]*(?=\s*\()/y],
    ['v', /\b[A-Z][A-Za-z0-9_]*\b/y],
    ['n', /\b\d+\b/y],
    ['a', /\b[a-z][A-Za-z0-9_]*\b/y],
  ],
  rust: [
    ['c', /\/\/[^\n]*/y], ['c', /\/\*[\s\S]*?\*\//y],
    ['s', STRING[0]], ['s', /b?'(?:[^'\\\n]|\\.)'/y],
    ['a', /#!?\[[^\]\n]*\]/y],
    ['a', /\b[a-z_][a-z0-9_]*!/y],
    ['k', words('as break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while')],
    ['t', words('u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 bool char str')],
    ['t', /\b[A-Z][A-Za-z0-9_]*\b/y],
    ['n', NUMBER],
    ['f', /\b[a-z_][a-z0-9_]*(?=\s*\()/y],
  ],
  mlir: [
    ['c', /\/\/[^\n]*/y],
    ['s', STRING[0]],
    ['v', /%[A-Za-z0-9_.$#-]+/y],
    ['a', /\^[A-Za-z0-9_.$-]+/y],
    ['a', /#[A-Za-z0-9_.$]+/y],
    ['v', /@[A-Za-z0-9_.$]+/y],
    ['f', /\b[a-z_][a-z0-9_]*\.[a-z_][a-z0-9_.]*/y],
    ['t', /![A-Za-z0-9_.]+/y],
    ['t', /\b(?:[iuf]\d+|si\d+|ui\d+|index|bf16|memref|tensor|vector|tuple|none)\b/y],
    ['k', words('module func return loc dense true false to step iter_args attributes')],
    ['n', NUMBER],
  ],
  wat: [
    ['c', /;;[^\n]*/y], ['c', /\(;[\s\S]*?;\)/y],
    ['s', STRING[0]],
    ['v', /\$[A-Za-z0-9_.!#$%&'*+\-/:<=>?@\\^`|~]+/y],
    ['f', /\b[a-z0-9]+\.[a-z0-9_]+(?:\/[a-z0-9]+)?\b/y],
    ['t', words('i32 i64 f32 f64 v128 funcref externref')],
    ['k', words('module func param result local global memory data export import type table elem start mut offset align')],
    ['f', words('block loop if then else end br br_if br_table return call call_indirect drop select unreachable nop')],
    ['n', /\b(?:0x[0-9a-fA-F_]+|-?\d[\d_]*(?:\.\d+)?)\b/y],
  ],
};

/** Escaped HTML for `text`, with token spans when `lang` is known. */
export function highlight(text, lang) {
  const rules = RULES[lang];
  if (!rules) return escape(text);
  let out = '', plain = '', at = 0;
  outer: while (at < text.length) {
    for (const [cls, re] of rules) {
      re.lastIndex = at;
      const m = re.exec(text);
      if (m && m[0].length) {
        out += escape(plain) + `<span class="hl-${cls}">${escape(m[0])}</span>`;
        plain = '';
        at += m[0].length;
        continue outer;
      }
    }
    // Copy a whole identifier at once so a rule cannot match inside a word.
    const word = /[A-Za-z0-9_]+/y;
    word.lastIndex = at;
    const w = word.exec(text);
    const step = w ? w[0].length : 1;
    plain += text.slice(at, at + step);
    at += step;
  }
  return out + escape(plain);
}
