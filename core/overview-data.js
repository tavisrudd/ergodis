// Summary units are measured inputs within a cohort, never presentation rows.
export const measured = arm => arm?.status === 'ok' && Number.isFinite(arm.ms) && arm.ms > 0;
export const comparisonUnavailable = 'No completed timing comparison is available.';
export function solverName(arm) {
  const label = arm.label.replace(/, (?:fastest(?: measured)? thread count|one thread)$/, '');
  return arm.threads ? `${label} (${arm.threads} ${arm.threads === 1 ? 'thread' : 'threads'})` : label;
}
export function comparison(row) {
  const ours = row.arms.find(arm => arm.id === 'ergodis');
  const best = row.arms.filter(arm => !arm.id.startsWith('ergodis') && arm.eligible !== false && measured(arm)).sort((a, b) => a.ms - b.ms)[0];
  if (!measured(ours) || !best) return null;
  return { ours, best, ratio: best.ms / ours.ms };
}
export function summarizeComparisons(groups) {
  const summary = { wins: 0, ties: 0, total: 0, incomplete: 0, losses: [] };
  // Historical and mixed-date groups are excluded from the current-results total.
  for (const group of groups.filter(group => !group.historical && !group.id.endsWith('-reference'))) {
    for (const row of group.rows) {
      const result = comparison(row);
      if (!result) { summary.incomplete++; continue; }
      summary.total++;
      if (result.ratio > 1) summary.wins++;
      else if (result.ratio === 1) summary.ties++;
      else summary.losses.push({ solver: solverName(result.best), input: row.label, cohort: group.title });
    }
  }
  return summary;
}

export function comparisonOutcome(input) {
  const result = input && comparison(input);
  if (!result) return { className: '', winner: 'Comparison unavailable', ratio: null, text: comparisonUnavailable };
  const { ours, best, ratio } = result;
  if (ratio === 1) return { ...result, className: '', winner: 'Equal reported times', ratio: null };
  const winner = ratio > 1 ? ours : best;
  return { ...result, className: ratio > 1 ? 'win' : 'loss', winner: solverName(winner), ratio: ratio > 1 ? ratio : 1 / ratio };
}
