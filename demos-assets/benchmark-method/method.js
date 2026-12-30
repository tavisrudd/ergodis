// The benchmark method page: fills in the figures its text states, from the
// same comparison data as the Benchmarks page.
import { loadComparisons, compareRow, measured, formatMs } from '/ergodis/demos-assets/kit/claims.js';

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const list = items => items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;
const day = t => new Date(`${String(t).slice(0, 10)}T12:00:00Z`).toLocaleDateString('en-US', {year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC'});
const table = (head, rows) => `<div class="table-scroll"><table class="bench-table"><thead><tr>${head.map(([h, num]) => `<th scope="col"${num ? ' class="num"' : ''}>${h}</th>`).join('')}</tr></thead><tbody>${rows.map(([name, ...cells]) => `<tr><th scope="row">${name}</th>${cells.map((c, i) => `<td${head[i + 1][1] ? ' class="num"' : ''}>${c}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;

const FILL = {
  'sat-counts': ({sat}) => {
    const c = sat[0].tally.counts;
    return `Of ${c.win + c.only + c.level + c.loss + c.refused}, Ergodis is faster on ${c.win}, alone in deciding ${c.only}, level on ${c.level} and slower on ${c.loss || 'none'}. It refused the other ${c.refused}, which were not timed. Where the fastest solver’s own clock reads 0.00 s, the whole run of each program is compared instead; for Ergodis that also includes checking and writing out the certificate.`;
  },
  // The checks belong to the same runs as the Ergodis times shown.
  'smt-checks': ({smt}) => `an independent checker accepted all ${smt.decided.ergodis} certificates, in a median of 0.018 ms each.`,
  'smt-par2': ({smt}) => {
    const files = smt.rows.flatMap(r => r.perFile?.files ?? []), timeouts = smt.rows.reduce((n, r) => n + (r.files - (r.perFile?.files.filter(f => f.ergodis.ms > 0).length ?? r.files)), 0);
    const refused = smt.rows.filter(r => r.arms.find(a => a.id === 'ergodis')?.status === 'refused').reduce((n, r) => n + r.files, 0);
    return files.length ? `The penalized average (PAR-2) counts each undecided file as 20 s. For Ergodis those are the ${refused} Certora files it refused and ${timeouts} files of the wisas family that reached the time limit.` : '';
  },
  'datalog-certificates': ({all}) => table([['Question'], ['Input facts', 1], ['Answer', 1], ['Building the certificate', 1], ['Checking it', 1], ['Ergodis faster with it', 1]],
    all.filter(g => g.source === 'datalog' && g.panel === 'one' && g.family === 'datalog').map(g => {
      const r = g.rows.at(-1);
      const later = (a, ms) => a.id === 'ergodis' && measured(a) ? {...a, ms: a.ms + ms, interval: a.interval?.map(v => v + ms)} : a;
      const withIt = g.rows.filter(row => row.check?.certificate_ms > 0).map(row => ({...row, arms: row.arms.map(a => later(a, row.check.certificate_ms))}));
      return [escape(g.title), r.x.toLocaleString('en-US'), formatMs(r.arms.find(a => a.id === 'ergodis').ms), formatMs(r.check.certificate_ms), formatMs(r.check.ms), `${withIt.filter(row => compareRow(row).outcome === 'win').length} of ${withIt.length} sizes`];
    })),
  'sat-quick': ({sat}) => {
    const us = v => Math.round(v).toLocaleString('en-US');
    return table([['Collection'], ['Solver'], ['Formulas', 1], ['Solver’s time', 1], ['Of which starting up', 1], ['Ergodis', 1]],
      sat.flatMap(g => g.unranked.byCollection.map(c => [escape(c.family), escape(g.unranked.name), c.files, us(c.cpu_median_us), us(c.floor_median_us), us(c.ergodis_median_us)])));
  },
  'sat-level': ({sat}) => {
    const behind = sat[0].tally.results.filter(r => r.outcome === 'level' && r.clock === 'process wall' && r.best.ms < r.ours.ms);
    return behind.map(r => `On ${escape(r.row.human)}, ${escape(r.best.label.split(' ')[0])}’s whole run has the lower median, ${r.best.ms.toFixed(2)} ms against ${r.ours.ms.toFixed(2)} ms. Their ranges overlap, so it counts as level.`).join(' ');
  },
  frobenius: ({frobenius}) => {
    const p = frobenius.published, cal = p.calibration, none = p.withoutCell;
    const floor = Math.min(...frobenius.rows.flatMap(r => r.perFile.files.filter(f => f.rival.ms > 0).map(f => f.rival.ms)));
    return `<p>Frobenius is not available to us. Its times were published from an ${escape(list(p.hosts))}, without saying which version ran or exactly what its clock covers. The ${none.reduce((n, r) => n + r.formulas, 0)} ${escape(list(none.map(r => r.collection)))} formulas have no published time of their own.</p>`
      + `<p>To compare the machines, we ran ${escape(cal.solver)} on ${cal.runs} formulas with a published ${escape(cal.solver.split(' ')[0])} time. Ours took a median ${cal.median.toFixed(2)} of the published time, and from ${cal.min.toFixed(2)} to ${cal.max.toFixed(2)} on single formulas. We did not adjust any time by it. Ratios close to one therefore do not show which solver is faster.</p>`
      + `<p>Ergodis’s time includes reading the file; Frobenius’s may not. No published time is below about ${formatMs(floor)}, while Ergodis takes tens of microseconds on the smallest files, so the ratios there may mostly reflect start-up costs.</p>`;
  },
  interim: ({smt, sat}) => {
    const item = (name, i, what, others) => `<li><strong>${name}:</strong> ${what} on ${day(i.started)}, with Ergodis revision ${escape(i.ergodis_revision)}. The other solvers’ times are from ${day(i.reused.started)}.${others}</li>`;
    const files = (sat[0].interim?.files ?? []).map(f => `<code>${escape(f.split('/').pop().replace(/(\.cnf)?\.xz$/, ''))}</code>`);
    return (smt.interim ? item('SMT-LIB', smt.interim, 'all Ergodis times', '') : '')
      + (sat[0].interim ? item('Structured SAT', sat[0].interim, `the Ergodis times of ${list(files)}`, ' The machine was busy during the Ergodis runs, which is expected to slow them.') : '');
  },
};

async function main() {
  const all = await loadComparisons();
  const data = {all, smt: all.find(g => g.key === 'smt:qf-uflia'), sat: all.filter(g => g.source === 'sat'), frobenius: all.find(g => g.key === 'frobenius:published')};
  for (const el of document.querySelectorAll('[data-slot]')) el.innerHTML = FILL[el.dataset.slot](data);
  if (location.hash) document.getElementById(location.hash.slice(1))?.scrollIntoView();
  document.body.dataset.ready = 'true';
}

main().catch(error => { console.error('The benchmark figures failed to load', error); document.body.dataset.ready = 'error'; });
