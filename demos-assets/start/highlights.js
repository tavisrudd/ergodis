// The measured-speed line in the opening, counted from the same comparisons
// the Benchmarks page shows.
import { benchmarkTally } from '/ergodis/demos-assets/kit/claims.js';

const el = document.getElementById('tally');
const list = names => names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names.at(-1)}` : names[0];
try {
  const {tally, total, refusedFormulas, rivals} = await benchmarkTally();
  if (!total) throw Error('no comparisons');
  const parts = [`<strong>faster in ${tally.win} of ${total}</strong> comparisons`];
  if (tally.only) parts.push(`the only one to finish in ${tally.only}`);
  if (tally.level) parts.push(`level in ${tally.level}`);
  parts.push(`slower in ${tally.loss}`);
  if (tally.behind) parts.push(`refused or unfinished in ${tally.behind}${refusedFormulas ? `, ${refusedFormulas} of them structured SAT formulas its examples do not decide` : ''}`);
  const names = rivals.filter(n => n !== 'C search');
  el.innerHTML = `Ergodis is ${parts.slice(0, -1).join(', ')}, and ${parts.at(-1)}. Competitors: ${list(names)}.`;
} catch (error) {
  el.textContent = 'The comparison data is unavailable here; the Benchmarks page lists every result.';
  console.warn('Start page tally unavailable', error);
}
