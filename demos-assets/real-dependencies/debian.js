// Debian tab: DuckDB matches a Security Tracker advisory through source
// versions, Ergodis returns the checked potential-exposure set at both archive
// dates, and DuckDB compares the two dates. Database, model and engine code
// are the Debian and npm workbenches' and the core's, used by import.

import {DatabaseClient} from '/ergodis/sbom-workbench-assets/database-client.js';
import {source} from '/ergodis/sbom-workbench-assets/model.js';
import {DatalogClient} from '/ergodis/core/datalog-client.js';
import {$, el, fmt, ms, figures, table, distanceBars, within, schemaCards, checks, Picker} from './ui.js';

const state = {db: null, loaded: null, result: null, archive: 0, busy: false};
const html = document.documentElement;
// Structural outcomes for automated page checks; no imported text.
window.realDependenciesDebian = state;

const SCHEMA = {
  archives: 'One row per archive date',
  packages: 'Binary package versions, each linked to its source package version',
  dependency_groups: 'One required dependency; alternatives stay together',
  dependency_candidates: 'Package versions or providers that can satisfy each requirement',
  security_assessments: 'Source package versions assessed by the Debian Security Tracker',
  findings: 'Binary packages matched through their source versions',
  advisories: 'Display titles, separate from the matching evidence',
  potential_exposure: 'The checked Ergodis result with its shortest distance',
};
const SHOWN_CHANGES = 12;

const date = s => `${s.slice(0, 4)}-${s.slice(4, 6)}-${s.slice(6, 8)}`;
const plural = (n, one, many = `${one}s`) => `${fmt(n)} ${n === 1 ? one : many}`;
const distance = d => d < 0 ? 'none' : d === 0 ? 'match' : plural(d, 'link');

const advisoryPicker = new Picker({
  input: $('deb-search'), list: $('deb-suggestions'), count: $('deb-search-count'), noun: 'advisories', limit: 5,
  haystack: a => `${a.id} ${a.source} ${a.title}`,
  render: a => [a.title || `Vulnerability in ${a.source}`, `${a.id} · ${a.source} · ${plural(Number(a.matches), 'package match', 'package matches')}`],
  onPick: a => run(a.id),
});

const rootPicker = new Picker({
  input: $('deb-root-search'), list: $('deb-root-suggestions'), count: null, noun: 'package versions', limit: 4,
  haystack: p => `${p.name} ${p.source}`,
  render: p => [`${p.name} @ ${p.version}`, `Source package ${p.source} · ${p.distance < 0 ? 'no path' : p.distance === 0 ? 'direct match' : `${plural(p.distance, 'dependency link')} to a match`}`],
  onPick: p => explain(p.id),
  onSearch: () => roots(),
});

function fail(id, error) {
  $(id).textContent = `The analysis stopped (${error?.message ?? error}). Reload the page or choose another advisory.`;
  html.dataset.debianState = 'error';
}

async function load() {
  html.dataset.debianState = 'loading';
  $('deb-lead').textContent = 'Loading the authenticated Debian archive indexes into DuckDB…';
  try {
    state.db = new DatabaseClient({workerURL: new URL('/ergodis/debian-workbench-assets/database-worker.js', location.href)});
    state.loaded = await within(state.db.call('load'), 240, 'loading did not finish');
    const l = state.loaded, c = l.counts;
    $('deb-lead').textContent = `Loaded ${fmt(c.projects)} source packages and ${fmt(c.versions)} binary package versions at ${l.archives.map(a => date(a.date)).join(' and ')}. Tracing the first suggested advisory…`;
    schemaCards('deb-schema', l.schema.map(normalizeSchema), SCHEMA);
    advisoryPicker.setItems(l.advisories);
    $('deb-archives').replaceChildren(...l.archives.map(a => {
      const b = el('button', `Archive of ${date(a.date)}`); b.type = 'button'; b.setAttribute('role', 'tab'); b.dataset.archive = a.id;
      b.setAttribute('aria-selected', String(a.id === 0));
      b.onclick = () => showArchive(a.id).catch(error => fail('deb-archive-summary', error));
      return b;
    }));
    $('deb-provenance').textContent = `All four archive indexes passed signature verification against pinned Debian archive keys, and each index matched the SHA-256 hash in its signed metadata. The security assessments were collected at ${l.provenance.assessed_at}, and ${fmt(l.provenance.unknown_assessments)} source-version assessments are unknown.`;
    const first = l.advisories[0];
    if (!first) throw Error('No advisory matches the loaded archive');
    advisoryPicker.selected = first.id; advisoryPicker.draw();
    void repair();
    await run(first.id);
  } catch (error) { fail('deb-lead', error); }
}

const normalizeSchema = t => ({name: t.name, rows: t.rows, columns: t.columns.map(c => ({name: c.column_name, type: c.data_type}))});

function busy(on) {
  state.busy = on;
  advisoryPicker.setDisabled(on);
  for (const b of $('deb-archives').querySelectorAll('button')) b.disabled = on;
}

async function run(advisory) {
  if (state.busy) return;
  busy(true);
  html.dataset.debianState = 'running';
  state.result = null;
  $('deb-download').disabled = true;
  $('deb-explorer').hidden = true; $('deb-compare-more').hidden = true;
  for (const id of ['deb-figures', 'deb-exposure-figures', 'deb-compare-figures', 'deb-compare-table']) $(id).replaceChildren();
  $('deb-lead').textContent = 'DuckDB is selecting matches; Ergodis is following candidate dependencies at both dates and checking the result…';
  $('deb-compare-answer').textContent = 'Waiting for the affected set.';
  const datalog = new DatalogClient();
  try {
    const input = await state.db.call('source', {advisory});
    const edges = input.edges.length / 2, matches = input.vulnerable.length;
    if (!matches) throw Error('No package version matches this advisory');
    const answer = await datalog.evaluate(source(input.total, input.edges, input.vulnerable));
    const checked = await datalog.check(), omitted = await datalog.check({omitted: answer.certificate.rules.length - 1});
    if (!checked.accepted || !checked.confirmed || omitted.accepted) throw Error('Certificate check failed');
    const replay = await state.db.call('check', {advisory, certificate: answer.certificate});
    const comparison = await state.db.call('comparison');
    state.result = {...replay, advisory, matches, edges, total: input.total, comparison, evaluate_ms: answer.evaluateMs, check_ms: checked.checkMs, record: checked.record, omission_rejected: !omitted.accepted};
    $('deb-download').disabled = false;
    const row = state.loaded.advisories.find(a => a.id === advisory);
    const [before, after] = replay.summaries, c = comparison.totals;

    $('deb-match').textContent = `${plural(matches, 'binary package version')} match ${advisory} through their source.`;
    schemaCards('deb-schema', replay.schema.map(normalizeSchema), SCHEMA);
    figures('deb-exposure-figures', [
      ['With a potential path, earlier date', fmt(before.potential), true],
      ['With a potential path, later date', fmt(after.potential)],
      ['Source packages reached, earlier date', fmt(before.projects)],
      ['Ergodis evaluation', ms(answer.evaluateMs)],
      ['Certificate check', ms(checked.checkMs)],
    ]);
    $('deb-explorer').hidden = false;
    await showArchive(0);

    figures('deb-compare-figures', [
      ['Package names at both dates', fmt(c.shared)],
      ['Direct matches removed', fmt(c.cleared_direct_matches)],
      ['Potential paths removed', fmt(c.cleared_paths), true],
      ['New potential paths', fmt(c.new_paths)],
    ]);
    $('deb-compare-answer').textContent = `${fmt(c.cleared_paths)} package names have a potential path to ${advisory} at the earlier date and none at the later one; ${plural(c.new_paths, 'package')} gained one.`;
    const rows = comparison.rows.map(r => ({package: r.name, 'source package': r.source, before: r.before_version, after: r.after_version, 'path before': distance(r.before_distance), 'path after': distance(r.after_distance), 'source version before': r.before_source_version, 'source version after': r.after_source_version}));
    table('deb-compare-table', rows.slice(0, SHOWN_CHANGES), {caption: rows.length ? 'Packages whose path or version changed, packages that lost their path first.' : 'No shared package changed its version or path for this advisory.'});
    if (rows.length > SHOWN_CHANGES) {
      $('deb-compare-more-title').textContent = `Show ${fmt(rows.length - SHOWN_CHANGES)} more changed packages${rows.length >= 300 ? ' (the first 300 are listed)' : ''}`;
      table('deb-compare-rest', rows.slice(SHOWN_CHANGES));
      $('deb-compare-more').hidden = false;
    }

    $('deb-lead').textContent = `${row?.title || advisory} (${advisory}): ${fmt(before.direct)} binary package versions match directly at ${date(state.loaded.archives[0].date)} and ${fmt(before.potential - before.direct)} more could depend on them, across ${plural(before.projects, 'source package')}. After the security updates, ${fmt(c.cleared_paths)} of those packages no longer have a path.`;
    figures('deb-figures', [
      ['Potential paths, earlier date', fmt(before.potential), true],
      ['Potential paths, later date', fmt(after.potential)],
      ['Paths removed by updates', fmt(c.cleared_paths)],
      ['New paths', fmt(c.new_paths)],
    ]);
    checks('deb-checks', [
      [true, `The checker accepted the certificate for the whole list, ${plural(before.potential + after.potential, 'package version')} at the two dates.`],
      [true, 'It rejected a copy with one package version removed.'],
      [true, 'A separate graph search finds the same list.'],
      [true, 'The archive files carry valid Debian signatures.'],
    ]);
    table('deb-timings', [
      {stage: 'DuckDB: select matches and extract the graph', time: ms(input.query_ms)},
      {stage: 'Ergodis: module startup', time: ms(answer.moduleMs)},
      {stage: 'Ergodis: prepare the graph workspace', time: ms(answer.loadMs)},
      {stage: 'Ergodis: evaluate the rules', time: ms(answer.evaluateMs)},
      {stage: 'Ergodis: build the certificate', time: ms(answer.certificateMs)},
      {stage: 'Independent certificate check', time: ms(checked.checkMs)},
      {stage: 'Separate traversal and DuckDB import', time: ms(replay.replay_ms)},
    ], {numeric: ['time']});
    html.dataset.debianState = 'ready';
  } catch (error) { fail('deb-lead', error); }
  finally { datalog.close(); busy(false); }
}

async function showArchive(id) {
  if (!state.result) return;
  state.archive = id;
  for (const b of $('deb-archives').querySelectorAll('button')) b.setAttribute('aria-selected', String(Number(b.dataset.archive) === id));
  const a = state.loaded.archives[id], r = state.result.summaries[id];
  $('deb-archive-summary').textContent = `On ${date(a.date)}, the archive has ${fmt(r.direct)} direct matches and ${fmt(r.potential - r.direct)} other package versions with a potential path, across ${plural(r.projects, 'source package')}.`;
  distanceBars('deb-distance', state.result.histogram.filter(h => h.archive === id).sort((x, y) => x.links - y.links));
  await roots();
  if (state.roots?.rows.length) await explain(state.roots.rows[0].id);
  else { $('deb-path').replaceChildren(); $('deb-path-caption').textContent = 'No package version in this archive has a path for this advisory.'; }
}

async function roots() {
  if (!state.result) return;
  const token = state.rootRequest = (state.rootRequest || 0) + 1;
  const r = await state.db.call('roots', {archive: state.archive, filter: $('deb-root-search').value.trim(), mode: $('deb-mode').value});
  if (token !== state.rootRequest) return;
  state.roots = r;
  $('deb-root-count').textContent = `${plural(r.total, 'package version')} in this archive. ${r.total > 4 ? 'Longest paths first; type to search.' : ''}`;
  rootPicker.setItems(r.rows, state.selected);
}

async function explain(id) {
  const token = state.pathRequest = (state.pathRequest || 0) + 1;
  state.selected = id; rootPicker.selected = id; rootPicker.draw();
  const p = state.roots.rows.find(x => x.id === id);
  if (!p) return;
  $('deb-path').replaceChildren();
  if (p.distance < 0) { $('deb-path-caption').textContent = `${p.name} @ ${p.version} has no potential path to this advisory.`; return; }
  $('deb-path-caption').textContent = 'Following the checked candidate links…';
  try {
    const result = await state.db.call('chain', {id_package: id});
    if (token !== state.pathRequest) return;
    const nodes = [], last = result.path.length - 1;
    result.path.forEach((node, i) => {
      const li = el('li', undefined, i === last ? 'node hit' : 'node');
      li.append(el('span', `${node.name} @ ${node.version}`, 'pkg'), el('span', i === last ? 'matches through its source' : `source ${node.source}`, 'layer'));
      nodes.push(li);
      if (i < last) {
        const link = el('li', undefined, 'link'), list = el('ul');
        link.append(el('span', `requires ${node.requirement}`));
        if (node.alternatives.length > 1) {
          for (const c of node.alternatives) list.append(el('li', `${c.name} @ ${c.version}${c.virtual ? ' (provider)' : ''}${c.id === result.path[i + 1].id ? ' · this path' : ''}`, c.id === result.path[i + 1].id ? 'this' : undefined));
          link.append(list);
        }
        nodes.push(link);
      }
    });
    $('deb-path').replaceChildren(...nodes);
    const fix = result.source_matches.find(f => f.fixed_version)?.fixed_version;
    $('deb-path-caption').textContent = `The path has ${plural(result.links, 'link')}. Where a requirement lists alternatives, the path follows one of them, which may not be the one installed. ${fix ? `Debian records a source fix at ${fix}.` : 'Debian records no fixed source version.'}`;
  } catch (error) { if (token === state.pathRequest) fail('deb-path-caption', error); }
}

/** The recorded repair of one example installation, for the archive loaded here. */
async function repair() {
  try {
    const response = await fetch('/ergodis/debian-remediation-probe.json');
    if (!response.ok) throw Error(`HTTP ${response.status}`);
    const r = await response.json();
    if (r.schema !== 'debian-remediation-probe.v1' || r.corpus_sha256 !== state.loaded.hash || !r.source_replay_passed) throw Error('it belongs to another archive');
    $('deb-repair-answer').textContent = `Changing ${plural(r.reference_optimum, 'package')} is enough, and no repair changes fewer. A separate check confirmed that every dependency is met and nothing conflicts.`;
    figures('deb-repair-figures', [
      ['Packages installed', fmt(r.baseline_packages)],
      ['Versions to choose from', fmt(r.candidate_versions)],
      ['Dependency requirements', fmt(r.dependency_clauses)],
      ['Of those, with alternatives', fmt(r.alternative_clauses)],
      ['Conflicting pairs', fmt(r.conflict_pairs)],
      ['Fewest packages changed', fmt(r.reference_optimum), true],
    ]);
  } catch (error) { $('deb-repair-answer').textContent = `The recorded repair could not be shown: ${error.message}.`; }
}

$('deb-download').onclick = () => {
  if (!state.result) return;
  const {record, advisory, summaries, evaluate_ms, check_ms, omission_rejected} = state.result;
  const report = {schema: 'debian-browser-analysis.v1', corpus_sha256: state.loaded.hash, advisory, summaries, evaluate_ms, check_ms, omission_rejected, record};
  const url = URL.createObjectURL(new Blob([JSON.stringify(report, null, 2)], {type: 'application/json'})), a = el('a');
  a.href = url; a.download = 'debian-checked-analysis.json'; a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
};
$('deb-mode').onchange = () => roots().catch(error => fail('deb-root-count', error));

let started = false;
export function start() { if (!started) { started = true; void load(); } }
window.addEventListener('pagehide', () => state.db?.close());
