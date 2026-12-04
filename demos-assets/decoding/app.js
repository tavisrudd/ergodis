// What happened: decode one recorded surface-code run with exact matching,
// show its detectors by measurement round, and re-decode as events change.
import {QecApplication, qecInput} from '/ergodis/application-client.js';
import {formatElapsedTime} from '/ergodis/evolve-progress.mjs';

const $ = id => document.getElementById(id);
const SCALE = 32; // Matching weights are 32 × ln((1 - p) / p), rounded.
const weightOf = p => Math.max(1, Math.round(SCALE * Math.log((1 - p) / p)));
const count = n => Number(n).toLocaleString('en-US');
const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);

let input, app, recorded = [], fired = new Set(), round = 0, pinned = 0, rounds = [], busy = false, queued = false, generation = 0;

const roundName = (t, last) => t === last ? 'Final readout' : `Round ${t + 1}`;

function figures(answer, elapsed) {
  $('fig-fired').textContent = count(fired.size);
  if (!answer) return;
  if (answer.overflow) { for (const id of ['fig-flip', 'fig-weight', 'fig-margin']) $(id).textContent = '—'; $('status').textContent = 'The decoder ran out of workspace for these events.'; return; }
  $('fig-flip').textContent = answer.observable ? 'Yes' : 'No';
  $('fig-weight').textContent = count(answer.weight);
  $('fig-time').textContent = `${formatElapsedTime(elapsed / 1000)} · no dense certificate: summary only`;
  const [even, odd] = answer.class_weights.map(Number), gap = Math.abs(odd - even);
  if (answer.classes_available) {
    const decades = gap / SCALE / Math.LN10;
    $('fig-margin').innerHTML = gap === 0 ? 'Tied' : decades < 3 ? `${Math.exp(gap / SCALE).toLocaleString('en-US', {maximumFractionDigits: 1})}×` : `10<sup>${Math.floor(decades)}</sup>×`;
  } else $('fig-margin').textContent = '—';
  const typical = median(input.faults.map(f => weightOf(f.p)));
  $('meaning-result').textContent = fired.size === 0
    ? 'No detector fired, so the lightest explanation is that nothing happened: weight 0, and the stored bit is unchanged.'
    : `Here the lightest set of faults that fires exactly these ${count(fired.size)} detectors weighs ${count(answer.weight)}, about ${spell(answer.weight / typical)} typical single faults, and it ${answer.observable ? 'flips' : 'leaves'} the stored bit${answer.observable ? ', so the correction flips it back' : ' alone'}.${answer.classes_available && gap ? ` The lightest set with the opposite effect weighs ${count(Math.max(even, odd))}, ${count(gap)} more, so the decoder's choice is about ${gap / SCALE / Math.LN10 >= 3 ? power(Math.floor(gap / SCALE / Math.LN10)) : Math.exp(gap / SCALE).toFixed(1)} times likelier than its best alternative.` : ''}`;
}
const SUP = '⁰¹²³⁴⁵⁶⁷⁸⁹';
const power = n => `10${String(n).split('').map(c => SUP[Number(c)]).join('')}`;
const median = values => { const s = [...values].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };
const spell = x => { const n = Math.max(1, Math.round(x)); return ['one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten'][n - 1] ?? count(n); };

async function decode() {
  if (!app?.session) return;
  if (busy) { queued = true; return; }
  busy = true; const mine = ++generation;
  try {
    do {
      queued = false;
      app.query.syndrome = [...fired].sort((a, b) => a - b);
      const result = await app.run();
      if (mine !== generation) return;
      figures(result.answer, result.elapsed_ms);
      const edited = fired.size !== recorded.length || recorded.some(id => !fired.has(id));
      $('status').textContent = edited ? 'Decoded your edited events. Toggle more detectors, or go back to the recorded run.' : 'Decoded the recorded run. Toggle detectors to see how the answer changes.';
      $('reset').disabled = !edited;
    } while (queued);
  } catch (error) { $('status').textContent = `Decoding failed: ${error.message}`; }
  finally { busy = false; }
}

function drawRounds() {
  const last = rounds.length - 1;
  $('rounds').replaceChildren(...rounds.map(t => {
    const button = document.createElement('button');
    button.type = 'button'; button.setAttribute('role', 'tab'); button.setAttribute('aria-selected', String(t === round));
    const ds = input.detectors.filter(d => d.coords[2] === t), lit = ds.filter(d => fired.has(d.id)).length;
    button.innerHTML = `${mini(ds)}<span>${roundName(t, last)}</span><small>${lit ? `${lit} fired` : 'quiet'}</small>`;
    button.onclick = () => { round = t; pinned = ds[0].id; for (const d of ds) if (fired.has(d.id)) { pinned = d.id; break; } render(); };
    return button;
  }));
}

const bounds = () => { const xs = input.detectors.map(d => d.coords[0]), ys = input.detectors.map(d => d.coords[1]); return {x0: Math.min(...xs), x1: Math.max(...xs), y0: Math.min(...ys), y1: Math.max(...ys)}; };

function mini(ds) {
  const b = bounds(), x = v => 6 + (v - b.x0) / (b.x1 - b.x0) * 48, y = v => 6 + (v - b.y0) / (b.y1 - b.y0) * 48;
  return `<svg viewBox="0 0 60 60" aria-hidden="true">${ds.map(d => `<circle cx="${x(d.coords[0])}" cy="${y(d.coords[1])}" r="${fired.has(d.id) ? 4.5 : 2.2}" class="${fired.has(d.id) ? 'fired' : 'quiet'}"/>`).join('')}</svg>`;
}

function drawGraph() {
  const ds = input.detectors.filter(d => d.coords[2] === round), b = bounds();
  const W = 520, H = 460, x = v => 50 + (v - b.x0) / (b.x1 - b.x0) * (W - 100), y = v => 40 + (v - b.y0) / (b.y1 - b.y0) * (H - 80);
  const seen = new Set(); let edges = '';
  input.faults.forEach((f, i) => {
    if (f.detectors.length !== 2) return;
    const [a, c] = f.detectors.map(id => input.detectors[id]);
    if (a.coords[2] !== round || c.coords[2] !== round) return;
    const key = [...f.detectors].sort((m, n) => m - n).join(','); if (seen.has(key)) return; seen.add(key);
    edges += `<line data-pair="${key}" x1="${x(a.coords[0])}" y1="${y(a.coords[1])}" x2="${x(c.coords[0])}" y2="${y(c.coords[1])}"/>`;
  });
  const nodes = ds.map(d => `<g data-id="${d.id}" tabindex="0" role="button" aria-label="Detector ${d.id}${fired.has(d.id) ? ', fired' : ''}"><circle cx="${x(d.coords[0])}" cy="${y(d.coords[1])}" r="${fired.has(d.id) ? 12 : 8}" class="${fired.has(d.id) ? 'fired' : 'quiet'}${d.id === pinned ? ' pinned' : ''}"/><text x="${x(d.coords[0]) + 15}" y="${y(d.coords[1]) + 4}">${d.id}</text></g>`).join('');
  $('graph').innerHTML = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="Detectors of ${roundName(round, rounds.length - 1).toLowerCase()}">${edges}${nodes}</svg>`;
  highlight(pinned);
  for (const g of $('graph').querySelectorAll('g[data-id]')) {
    const id = Number(g.dataset.id);
    g.onmouseenter = g.onfocus = () => { highlight(id); inspect(id, true); };
    g.onmouseleave = g.onblur = () => { highlight(pinned); inspect(pinned, false); };
    g.onclick = () => { pinned = id; render(); };
    g.ondblclick = event => { event.preventDefault(); pinned = id; toggle(id); };
    g.onkeydown = event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); pinned = id; render(); } };
  }
}

function highlight(id) {
  for (const line of $('graph').querySelectorAll('line')) line.classList.toggle('linked', line.dataset.pair.split(',').map(Number).includes(id));
}

function inspect(id, preview) {
  const d = input.detectors[id], faults = input.faults.filter(f => f.detectors.includes(id));
  const light = [...faults].sort((a, b) => b.p - a.p).slice(0, 4);
  const describe = f => {
    const others = f.detectors.filter(o => o !== id);
    const where = others.length === 0 ? 'fires only this detector, at the code’s edge' : `also fires detector ${others.map(o => `${o}${input.detectors[o].coords[2] !== d.coords[2] ? ` (${roundName(input.detectors[o].coords[2], rounds.length - 1).toLowerCase()})` : ''}`).join(' and ')}`;
    return `<li><strong>${weightOf(f.p)}</strong> ${where}${f.observables.length ? ', flips the stored bit' : ''}</li>`;
  };
  $('pin-state').textContent = preview ? 'Preview. Click to pin this detector.' : 'Pinned. Hover another detector to preview it.';
  $('inspect').innerHTML = `<h3>Detector ${id} <span class="${fired.has(id) ? 'tag-fired' : 'tag-quiet'}">${fired.has(id) ? 'fired' : 'quiet'}</span></h3>
    <dl class="facts"><dt>Position</dt><dd>${d.coords[0]}, ${d.coords[1]} · ${escape(roundName(d.coords[2], rounds.length - 1).toLowerCase())}</dd>
    <dt>Faults that fire it</dt><dd>${count(faults.length)}</dd>
    <dt>Of those, flip the stored bit</dt><dd>${count(faults.filter(f => f.observables.length).length)}</dd></dl>
    <p class="status">Its likeliest faults, by weight:</p><ul class="faults">${light.map(describe).join('')}</ul>`;
  $('toggle').textContent = fired.has(id) ? 'Mark this detector quiet' : 'Mark this detector fired';
}

function toggle(id) {
  fired.has(id) ? fired.delete(id) : fired.add(id);
  render(); decode();
}

function render() { drawRounds(); drawGraph(); inspect(pinned, false); figures(null); }

$('toggle').onclick = () => toggle(pinned);
$('reset').onclick = () => { fired = new Set(recorded); render(); decode(); };

async function main() {
  try {
    const response = await fetch('/ergodis/design-lab/data/application-inputs.json');
    if (!response.ok) throw Error('the recorded run is unavailable');
    const data = (await response.json()).qec;
    input = qecInput(data); recorded = [...input.syndrome]; fired = new Set(recorded);
    rounds = [...new Set(input.detectors.map(d => d.coords[2]))].sort((a, b) => a - b);
    pinned = recorded[0] ?? 0; round = input.detectors[pinned].coords[2];
    $('fig-total').textContent = count(input.detectors.length);
    const weights = input.faults.map(f => weightOf(f.p));
    $('meaning-weight').textContent = `Every possible fault has a weight of 32 × ln((1 − p) / p), where p is its probability, so a likely fault is light and a rare one heavy. In this circuit single faults weigh from ${count(Math.min(...weights))} to ${count(Math.max(...weights))}, typically ${count(median(weights))}. A set of faults weighs the sum of its members, and a set lighter by 32 is e ≈ 2.7 times likelier.`;
    render();
    app = new QecApplication(data);
    app.onPreparation = message => { $('status').textContent = message; };
    await app.prepare();
    $('toggle').disabled = false;
    await decode();
    document.body.dataset.ready = 'true';
  } catch (error) { $('status').textContent = `The decoder could not start: ${error.message}`; }
}
addEventListener('pagehide', () => app?.close());
main();
