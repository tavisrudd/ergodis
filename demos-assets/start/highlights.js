// The totals beside the selected comparisons, counted from the same data
// the Benchmarks page shows.
import { benchmarkTally } from '/ergodis/demos-assets/kit/claims.js';

/** Fill in the sentence with the totals. */
export async function showTally() {
  const el = document.getElementById('tally');
  try {
    const {tally, total, refusedFormulas} = await benchmarkTally();
    if (!total) throw Error('no comparisons');
    const parts = [`<strong>faster in ${tally.win} of ${total}</strong> comparisons`];
    if (tally.only) parts.push(`the only one to finish in ${tally.only}`);
    if (tally.level) parts.push(`level in ${tally.level}`);
    parts.push(`slower in ${tally.loss}`);
    const refused = tally.behind ? ` It refused ${tally.behind}${refusedFormulas ? `, of which ${refusedFormulas} are SAT formulas of kinds it does not handle` : ''}.` : '';
    el.innerHTML = `Ergodis is ${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}.${refused}`;
  } catch (error) {
    el.textContent = 'The comparison data is unavailable here.';
    console.warn('Start page tally unavailable', error);
  }
}
