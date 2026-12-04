import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { comparison, comparisonOutcome, comparisonUnavailable, solverName, summarizeComparisons } from './overview-data.js';

const arm = (id, ms, extra = {}) => ({ id, label: id, status: 'ok', ms, ...extra });
const row = (...arms) => ({ label: 'input', arms });
test('count measured inputs against completed eligible controls, retaining losses and ties', () => {
  const groups = [{ id: 'current', title: 'Current', rows: [
    row(arm('ergodis', 2), arm('ergodis-1', 1), arm('control', 4)),
    row(arm('ergodis', 2), arm('control', 1), arm('ineligible', .1, { eligible: false })),
    row(arm('ergodis', 2), arm('control', 2)),
    row(arm('ergodis', 2), arm('control', .1, { status: 'bounded' })),
    row(arm('ergodis', null), arm('control', 2)),
    row(arm('ergodis', 2), arm('control', 0)),
  ] }, { id: 'old-reference', rows: [row(arm('ergodis', 2), arm('control', 4))] },
  { id: 'older-cohort', historical: true, rows: [row(arm('ergodis', 2), arm('control', 4))] }];
  assert.deepEqual(summarizeComparisons(groups), {
    wins: 1, ties: 1, total: 3, incomplete: 3,
    losses: [{ solver: 'control', input: 'input', cohort: 'Current' }],
  });
  groups[0].rows[0].arms.at(-1).ms = 1;
  assert.equal(summarizeComparisons(groups).wins, 0);
});

test('threaded summary separates the refreshed and retained thread counts', async () => {
  const data = JSON.parse(await readFile(new URL('./matched-solver-comparisons.json', import.meta.url)));
  const threaded = data.groups.find(group => group.id === 'datalog-threads');
  assert.deepEqual(threaded.measurement_dates, { ergodis: '2026-12-03', souffle: '2026-10', z3: '2026-10' });
  assert.equal(threaded.historical, true);
  for (const shown of threaded.rows) {
    const ours = shown.arms.find(arm => arm.id === 'ergodis');
    const souffle = shown.arms.find(arm => arm.id === 'souffle-n');
    for (const [selected, counts] of [[ours, shown.thread_counts.ergodis], [souffle, shown.thread_counts.souffle]]) {
      const fastest = counts.filter(arm => arm.status === 'ok').sort((a, b) => a.ms - b.ms)[0];
      assert.equal(selected.threads, fastest.threads);
      assert.equal(selected.ms, fastest.ms);
    }
    const compared = comparison(shown);
    assert.equal(compared.ratio, compared.best.ms / ours.ms);
  }
});

test('unavailable, tied and reversed timings never imply an Ergodis win', () => {
  assert.equal(comparisonOutcome(null).text, comparisonUnavailable);
  const unavailable = comparisonOutcome(row(arm('ergodis', 2), arm('souffle-n', 1, { status: 'bounded' })));
  assert.equal(unavailable.className, '');
  assert.equal(unavailable.ratio, null);
  const control = arm('souffle-n', 1, { label: 'Soufflé 2.5, fastest thread count', threads: 12 });
  const loss = comparisonOutcome(row(arm('ergodis', 2), control));
  assert.equal(loss.winner, 'Soufflé 2.5 (12 threads)');
  assert.equal(loss.className, 'loss');
  assert.equal(loss.ratio, 2);
  const tie = comparisonOutcome(row(arm('ergodis', 1), control));
  assert.equal(tie.winner, 'Equal reported times');
  assert.equal(tie.className, '');
  assert.equal(tie.ratio, null);
  assert.equal(solverName({ label: 'Soufflé 2.5, one thread', threads: 1 }), 'Soufflé 2.5 (1 thread)');
});
