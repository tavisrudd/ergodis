// Syntax highlighting for every code sample the site shows: the documentation,
// the demos and the older pages.
//
// `highlight(text, lang)` returns escaped HTML with token spans styled by
// highlight.css; its text is always `text`, and text in a language not listed
// here is only escaped. `highlightAll(root)` colours the static samples marked
// `class="language-…"`, and `highlightEditor(textarea, lang)` colours code
// while it is edited. Without JavaScript the samples stay plain.
//
// Each language is an ordered list of [class, pattern] rules tried at every
// position; the first match wins, and unmatched characters pass through. A
// rule may name another highlighter for its text in a third element. The
// classes are k keyword, t type, f function or command, v variable, s string,
// n number, a attribute, key or flag, and c comment or punctuation.

const escape = text => text.replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const words = list => new RegExp(`\\b(?:${list.split(' ').join('|')})\\b`, 'y');
// Whole names in languages whose names hold hyphens and other signs.
const atoms = (list, edge) => new RegExp(`(?<!${edge})(?:${list.split(' ').map(w => w.replace(/[.*+?^$()|]/g, '\\$&')).join('|')})(?!${edge})`, 'y');

const STRING = /"(?:[^"\\\n]|\\.)*"/y;
const SINGLE = /'(?:[^'\\\n]|\\.)*'/y;
const NUMBER = /\b(?:0x[0-9a-fA-F_]+|0b[01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)(?:[iu](?:8|16|32|64|128|size)|f32|f64)?\b/y;
const CALL = /\b[A-Za-z_]\w*(?=\s*\()/y;
const TYPE = /\b[A-Z]\w*\b/y;
const SLASHES = /\/\/[^\n]*/y;
const BLOCK = /\/\*[\s\S]*?\*\//y;
const HASH = /#[^\n]*/y;

// A shell command stands at the start of a line that continues no other line,
// or after an operator, past any variables set for it.
const COMMAND = String.raw`(?<=(?:^|(?<!\\)\n|[;|]|&&|(?<!\()\()[ \t]*(?:(?:do|then|else|if|while|until|!)[ \t]+)?(?:[A-Za-z_]\w*=\S*[ \t]+)*)`;
// The body of a here-document, in the language its first characters show.
const hereDocument = text => {
  const [, head, body, end] = /^([^\n]*\n)([\s\S]*?)(\n[^\n]*)$/.exec(text);
  const lang = /^\s*[[{]/.test(body) ? 'json' : /^\s*[(;]/.test(body) ? 'smt' : '';
  return highlight(head.slice(2), 'sh', '<<') + highlight(body, lang) + escape(end);
};
const PROMPT = /^\$ /m;
const SHELL = [
  ['c', /(?<=^|[\s;])#[^\n]*/y],
  ['', /<<-?\s*(['"]?)([A-Za-z_]\w*)\1[^\n]*\n[\s\S]*?\n[ \t]*\2(?=\n|$)/y, hereDocument],
  ['s', /\$?"(?:[^"\\]|\\[\s\S])*"/y], ['s', /\$?'[^']*'/y],
  ['v', /\$(?:\{[^}\n]*\}|\w+|[?@#*!$-])/y],
  ['k', new RegExp(`${COMMAND}(?:if|then|elif|else|fi|for|while|until|do|done|case|esac|export|set|unset|local|function)(?![\\w./-])`, 'y')],
  ['v', /\b[A-Za-z_]\w*(?==)/y],
  ['f', new RegExp(`${COMMAND}(?:<[\\w.-]+>|[\\w./~])(?:<[\\w.-]+>|[\\w./~+-])*`, 'y')],
  ['a', /(?<=[\s[(])--?[A-Za-z][\w-]*/y],
  ['n', /(?<=[\s=,:])\d+(?:\.\d+)?(?=[\s,;:)]|$)/y],
];

const JS = [
  ['c', SLASHES], ['c', BLOCK],
  ['s', STRING], ['s', SINGLE], ['s', /`(?:[^`\\]|\\[\s\S])*`/y],
  ['s', /(?<=(?:^|[=(,:!&|?;{[]|=>|\breturn)\s*)\/(?![/*])(?:[^/\\\n[]|\\.|\[(?:[^\]\\\n]|\\.)*\])+\/[a-z]*/y],
  ['k', words('as async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield')],
  ['t', TYPE], ['t', /(?<=:\s*)(?:string|number|boolean|unknown|any|bigint)\b/y],
  ['n', /\b(?:0x[0-9a-fA-F_]+|\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?)n?\b/y],
  ['f', /[A-Za-z_$][\w$]*(?=\s*\()/y],
];

const PYTHON = [
  ['c', HASH],
  ['s', /\b[rRbBfFuU]{0,2}(?:"""[\s\S]*?"""|'''[\s\S]*?''')/y], ['s', /(?:"""[\s\S]*?"""|'''[\s\S]*?''')/y],
  ['s', /\b[rRbBfFuU]{1,2}(?:"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*')/y], ['s', STRING], ['s', SINGLE],
  ['a', /@[A-Za-z_][\w.]*/y],
  ['k', words('and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return True try while with yield')],
  ['t', words('bool bytes dict float frozenset int list object set str tuple')], ['t', TYPE],
  ['n', NUMBER], ['f', CALL],
];

const SMT_EDGE = String.raw`[^\s()";|]`;
const smtAtoms = list => atoms(list, SMT_EDGE);

const RULES = {
  datalog: [
    ['c', /%[^\n]*/y], ['c', SLASHES],
    ['s', STRING],
    ['k', /:-|←/y],
    ['k', words('not min max count sum')],
    ['f', /\b[a-z_][A-Za-z0-9_]*(?=\s*\()/y],
    ['v', /\b[A-Z][A-Za-z0-9_]*\b/y],
    ['n', /\b\d+\b/y],
    ['a', /\b[a-z][A-Za-z0-9_]*\b/y],
  ],
  rust: [
    ['c', SLASHES], ['c', BLOCK],
    ['s', STRING], ['s', /b?'(?:[^'\\\n]|\\.)'/y],
    ['a', /#!?\[[^\]\n]*\]/y],
    ['a', /\b[a-z_][a-z0-9_]*!/y],
    ['k', words('as break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while')],
    ['t', words('u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 bool char str')],
    ['t', TYPE],
    ['n', NUMBER],
    ['f', /\b[a-z_][a-z0-9_]*(?=\s*\()/y],
  ],
  mlir: [
    ['c', SLASHES],
    ['s', STRING],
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
    ['s', STRING],
    ['v', /\$[A-Za-z0-9_.!#$%&'*+\-/:<=>?@\\^`|~]+/y],
    ['f', /\b[a-z0-9]+\.[a-z0-9_]+(?:\/[a-z0-9]+)?\b/y],
    ['t', words('i32 i64 f32 f64 v128 funcref externref')],
    ['k', words('module func param result local global memory data export import type table elem start mut offset align')],
    ['f', words('block loop if then else end br br_if br_table return call call_indirect drop select unreachable nop')],
    ['n', /\b(?:0x[0-9a-fA-F_]+|-?\d[\d_]*(?:\.\d+)?)\b/y],
  ],
  sh: SHELL,
  // A session: only what follows a `$ ` prompt is a command.
  console: [
    ['c', /(?<=^|\n)\$ /y],
    ['', /(?<=(?:^|(?<!\\)\n)(?!\$ ))[^\n]+/y, escape],
    ['', /(?<=(?:^|\n)\$ )(?:[^\\\n]|\\[\s\S])+/y, text => highlight(text, 'sh')],
  ],
  json: [
    ['a', /"(?:[^"\\\n]|\\.)*"(?=\s*:)/y], ['s', STRING],
    ['k', words('true false null')],
    ['n', /-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b/y],
  ],
  js: JS,
  python: PYTHON,
  smt: [
    ['c', /;[^\n]*/y], ['c', /[()]/y],
    ['s', /"(?:[^"]|"")*"/y],
    ['', /\|[^|]*\|/y, escape],
    ['a', /:[A-Za-z][\w-]*/y],
    ['k', smtAtoms('set-logic set-option set-info declare-const declare-fun declare-sort define-fun assert push pop check-sat get-model get-proof get-value model exit let forall exists')],
    ['t', smtAtoms('Int Bool Real String Array QF_UFLIA QF_UFIDL QF_LIA QF_IDL QF_UF')],
    ['v', smtAtoms('and or not xor ite distinct => <= >= < > = + - *')],
    ['k', smtAtoms('unsat true')], ['s', smtAtoms('sat false')],
    ['n', new RegExp(`(?<!${SMT_EDGE})(?:unknown|\\d+)(?!${SMT_EDGE})`, 'y')],
    // Any other name whole, so that no rule matches inside it.
    ['', new RegExp(`${SMT_EDGE}+`, 'y'), escape],
  ],
  lean: [
    ['c', /--[^\n]*/y], ['c', /\/-[\s\S]*?-\//y],
    ['s', STRING],
    ['a', /@\[[^\]\n]*\]/y], ['a', /#[a-z_]+\b/y],
    ['f', /(?<=\b(?:def|theorem|lemma|abbrev|instance)\s+)[^\s:({[]+/y],
    ['k', words('abbrev at axiom by calc class decide def deriving do else end example extends from fun have if import in inductive instance intro lemma let macro match mutable namespace noncomputable open private protected rfl section show simp structure syntax then theorem universe variable where with')],
    ['t', TYPE],
    ['n', /\b\d+(?:\.\d+)?\b/y],
  ],
  toml: [
    ['c', HASH],
    ['t', /(?<=^|\n)[ \t]*\[\[?[^\]\n]+\]\]?/y],
    ['a', /(?:"[^"\n]*"|[\w.-]+)(?=\s*=)/y],
    ['s', /"""[\s\S]*?"""/y], ['s', STRING], ['s', SINGLE],
    ['k', words('true false')], ['n', NUMBER],
  ],
  sql: [
    ['c', /--[^\n]*/y], ['c', BLOCK],
    ['s', /'(?:[^']|'')*'/y],
    ['k', new RegExp(words('all and as asc between by case cross desc distinct else end except exists from full group having in inner intersect into is join left like limit not null offset on or order outer over partition right select then union using values when where with').source, 'iy')],
    ['t', words('BIGINT BOOLEAN DOUBLE INTEGER JSON UBIGINT UINTEGER VARCHAR')],
    ['n', NUMBER], ['f', CALL],
  ],
  pyret: [
    ['c', HASH], ['s', STRING], ['s', SINGLE],
    ['k', atoms('import provide as fun end check where is if else cases data let var true false and or not js-file use context doc for from', '[\\w-]')],
    ['c', /\[[a-z][\w-]*:/y],
    ['f', /(?<![\w-])[A-Za-z_][\w-]*(?=\()/y],
    ['n', /(?<![\w-])\d+(?:\.\d+)?\b/y],
    ['', /[A-Za-z_][\w-]*/y, escape],
  ],
  // The small language of the refinement-type demo: functions with their
  // conditions, and the conditions themselves.
  liquid: [
    ['c', HASH], ['c', SLASHES],
    ['k', words('fun if else for in true false')],
    ['t', TYPE], ['n', /\b\d+\b/y], ['f', CALL],
    ['', /[A-Za-z_][\w']*/y, escape],
  ],
};

const ALIASES = {
  bash: 'sh', shell: 'sh', zsh: 'sh', prolog: 'datalog', rs: 'rust', py: 'python', pseudocode: 'python',
  javascript: 'js', mjs: 'js', jsx: 'js', ts: 'js', tsx: 'js', typescript: 'js', smt2: 'smt', 'smt-lib': 'smt', jsonc: 'json', wast: 'wat',
};
/** The name of the rules for `lang`, or undefined. */
const known = lang => Object.hasOwn(ALIASES, lang) ? ALIASES[lang] : Object.hasOwn(RULES, lang) ? lang : undefined;

/** Escaped HTML for `text`, with token spans when `lang` is known. `before` is
 * text already written, such as the start of the same line. */
export function highlight(text, lang, before = '') {
  let name = known(lang);
  if (!name) return escape(before + text);
  if (name === 'sh' && !before && PROMPT.test(text)) name = 'console';
  text = before + text;
  let out = '', plain = before, at = before.length;
  outer: while (at < text.length) {
    for (const [cls, re, inner] of RULES[name]) {
      re.lastIndex = at;
      const m = re.exec(text);
      if (m && m[0].length) {
        out += escape(plain) + (inner ? inner(m[0]) : `<span class="hl-${cls}">${escape(m[0])}</span>`);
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

/** Colour the samples under `root` whose class names a known language. */
export function highlightAll(root = document) {
  for (const el of root.querySelectorAll('pre[class*="language-"], code[class*="language-"]')) {
    const lang = /(?:^|\s)language-(\S+)/.exec(el.className)?.[1];
    if (el.dataset.highlighted || !known(lang)) continue;
    el.innerHTML = highlight(el.textContent, lang);
    el.dataset.highlighted = lang;
  }
}

/** Colour the text of `textarea` as it is edited: a copy of the text lies
 * exactly under the text box, whose own letters are transparent. Values set by
 * scripts are followed too. */
export function highlightEditor(textarea, lang) {
  const box = document.createElement('div'), back = document.createElement('pre'), copy = document.createElement('code');
  box.className = 'hl-editor';
  back.setAttribute('aria-hidden', 'true');
  textarea.before(box);
  back.append(copy);
  box.append(back, textarea);

  const scroll = () => { copy.style.transform = `translate(${-textarea.scrollLeft}px, ${-textarea.scrollTop}px)`; };
  // The copy takes the text box's own type and the width inside its scroll bar,
  // so both wrap alike.
  const fit = () => {
    // The line height in pixels on both, or its rounding would add up over
    // many lines.
    textarea.style.lineHeight = '';
    textarea.style.lineHeight = getComputedStyle(textarea).lineHeight;
    const style = getComputedStyle(textarea);
    for (const name of ['font', 'letterSpacing', 'tabSize', 'whiteSpace', 'overflowWrap', 'wordBreak']) copy.style[name] = style[name];
    copy.style.padding = style.padding;
    Object.assign(back.style, {
      left: `${textarea.offsetLeft + textarea.clientLeft}px`, top: `${textarea.offsetTop + textarea.clientTop}px`,
      width: `${textarea.clientWidth}px`, height: `${textarea.clientHeight}px`,
    });
    scroll();
  };
  const value = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value');
  const paint = () => {
    const text = value.get.call(textarea);
    // A last empty line has height only when something stands on it.
    copy.innerHTML = highlight(text, lang) + (text.endsWith('\n') ? ' ' : '');
    fit();
  };
  Object.defineProperty(textarea, 'value', {
    configurable: true, enumerable: true, get() { return value.get.call(this); }, set(text) { value.set.call(this, text); paint(); },
  });
  textarea.addEventListener('input', paint);
  textarea.addEventListener('scroll', scroll);
  new ResizeObserver(fit).observe(textarea);
  document.fonts?.ready.then(fit);
  paint();
}
