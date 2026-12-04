// The run page as a report: finding first, then the evidence for it, each
// section labelled in the margin. Shared by the theme and layout studies.
import {el, fmt, lineChart, barList, splitBar, classTable, ledgerList, expression, tag, responsive, fieldScatter, planFields} from '/ergodis/workspace/charts.js';

function section(title, note, ...content) {
  return el('section', {class: 'rsec'}, el('header', {}, el('h2', {}, title), note ? el('p', {}, note) : null), el('div', {class: 'rsec-body'}, ...content));
}

/** Typeset a predicate: field names in the text face, operators in the accent. */
export function formula(text) {
  const node = el('div', {class: 'formula'});
  for (const part of text.split(/([=≠<>≤≥∧∨()¬+−×])/)) {
    if (!part) continue;
    node.append(/[=≠<>≤≥∧∨+−×¬]/.test(part) ? el('span', {class: 'op'}, ` ${part} `) : /[()]/.test(part) ? el('span', {class: 'paren'}, part) : el('span', {class: 'term'}, part.trim()));
  }
  return node;
}

export function runReport(s) {
  const best = s.best, exact = best.falsePositive + best.falseNegative === 0;
  const firstSeen = best.firstSeenGeneration;
  const markers = [];
  for (const point of s.discovery) if (!markers.length || markers.at(-1).generation !== point.generation) markers.push({x: point.x, label: `g${point.generation}`, generation: point.generation});

  const header = el('header', {class: 'rhead'},
    el('h1', {}, s.title.split(' · ')[0]),
    s.title.includes(' · ') ? el('p', {class: 'subtitle'}, s.title.split(' · ').slice(1).join(' · ').replace(/^./, c => c.toUpperCase())) : null,
    el('p', {class: 'facts num'}, [s.live ? el('span', {class: 'live'}, el('span', {class: 'dot live'}), `live · epoch ${s.epoch ?? '—'}`) : 'stopped',
      `${fmt.int(s.rowCount)} cells`, `${s.fieldCount} fields`, `${fmt.int(s.weighted)} weighted roots`, `run ${fmt.short(s.runId)}`].flatMap((v, i) => i ? [el('span', {class: 'sep'}, '·'), v] : [v])),
    el('p', {class: 'authority'}, tag('caution', 'Discovery only'), ' ', s.authority));

  const finding = el('section', {class: 'finding'},
    el('p', {class: 'caption'}, 'Best predicate'),
    formula(expression(best.plan)),
    el('p', {class: 'finding-text'},
      exact ? `Exact on all ${fmt.int(s.rowCount)} cells, ${fmt.int(s.weighted)} weighted roots. ` : `${fmt.pct(s.bestShare, 2)} of weighted roots correct. `,
      `${best.complexity} operations, first found in generation ${firstSeen}; ${fmt.int(best.members)} candidates share this behaviour.`),
    el('div', {class: 'tags'}, exact ? tag('good', 'Exact on corpus') : tag('neutral', 'Approximate'), tag('caution', 'No pruning authority'), tag('neutral', `${fmt.int(s.classes)} behaviour classes found`)));

  const readouts = el('dl', {class: 'readouts'},
    [['Candidates tested', fmt.int(s.tested), s.maxCandidates ? `of ${fmt.int(s.maxCandidates)} budgeted` : ''],
     ['Behaviour classes', fmt.int(s.classes), `over ${s.generations} generations`],
     ['Exact predicates', s.perfect !== undefined ? fmt.int(s.perfect) : '—', 'candidates with no weighted error'],
     ['Excluded by the reduction', fmt.pct(s.reduction.weighted_exclusions / s.reduction.weighted_roots), `${fmt.int(s.reduction.weighted_exclusions)} roots`]]
      .map(([k, v, n]) => el('div', {}, el('dt', {}, k), el('dd', {class: 'num'}, v), el('dd', {class: 'note'}, n))));

  return el('article', {class: 'report'}, header, finding, readouts,
    ...whyItWorks(s),
    section('Search', 'Distinct behaviour classes as the evolutionary search tests candidates. Ticks mark the start of each generation.',
      responsive(width => lineChart(s.discovery, {width, height: 260, xLabel: 'tested', yLabel: 'classes', markers, endLabel: `${fmt.int(s.classes)} classes`}))),
    section('Leading classes', 'Each class groups candidates with identical behaviour on the corpus. Weighted correct is near 100% for all of them, so the error is what separates them.',
      el('div', {class: 'scroll'}, classTable(s.outcomes, s.weighted, 6))),
    section('Operators', 'How the candidates tested were produced.', barList(s.operators, {limit: 6})),
    section('Reduction', s.reduction.provenance ? 'The exclusion this corpus records. Its labels come from exact computation; the evolved predicates do not inherit that authority.' : '',
      splitBar([{label: 'Excluded', value: s.reduction.weighted_exclusions, color: 'var(--accent)'}, {label: 'Survivors', value: s.reduction.weighted_survivors, color: 'var(--rule-2)'}])),
    section('Ledger', 'Most recent controller events.', ledgerList(s.ledger)));
}

/** When the best predicate compares two fields, show every cell on them. */
function whyItWorks(s) {
  const fields = planFields(s.best.plan);
  if (fields.length !== 2 || !s.rows?.length) return [];
  const excluded = s.rows.filter(r => r.expected).length;
  return [section('Why it works', `Every cell on the two fields the predicate compares. The ${fmt.int(excluded)} excluded cells are highlighted; the diagonal is where the fields are equal.`,
    responsive(width => fieldScatter(s.rows, s.fields, fields, {width: Math.min(width, 640), height: 320})))];
}

export function rail(s, runs) {
  const link = (text, current) => el('li', {}, el('a', {href: '#', 'aria-current': current ? 'page' : undefined}, text));
  return el('nav', {class: 'rail', 'aria-label': 'Workspace'},
    el('a', {class: 'brand', href: '/'}, el('span', {class: 'mark-wrap'}), 'ergodis'),
    el('section', {}, el('h2', {}, 'Campaigns'), el('ul', {}, link('Native runs', true), link('Evolve races'), link('Application workspace'))),
    el('section', {}, el('h2', {}, 'Runs'), el('ul', {}, runs.slice(-6).reverse().map(r => el('li', {}, el('a', {href: '#', 'aria-current': r.id === s.id ? 'page' : undefined}, el('span', {class: `dot${r.live ? ' live' : ''}`}), el('span', {class: 'run-name'}, r.id)))))),
    el('section', {}, el('h2', {}, 'Library'), el('ul', {}, link('Run bundles'), link('Campaign-spec sessions'))),
    el('section', {}, el('h2', {}, 'Learn'), el('ul', {}, link('Find an optimum'), link('Check a shortcut'))));
}
