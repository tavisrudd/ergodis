// Reader level for the opening: the same page explained for anyone, for
// software engineers or for optimization researchers. The choice is kept in
// ?level= and, where storage is available, remembered for the next visit.
const LEVELS = ['newcomer', 'engineer', 'researcher'];
const KEY = 'ergodis.demos.level';
const main = document.querySelector('main');
const buttons = [...document.querySelectorAll('.levels [data-level]')];

function apply(level) {
  main.dataset.level = level;
  for (const b of buttons) b.setAttribute('aria-checked', String(b.dataset.level === level));
}

function choose(level) {
  apply(level);
  try { localStorage.setItem(KEY, level); } catch {}
  const url = new URL(location.href);
  url.searchParams.set('level', level);
  history.replaceState(null, '', url);
}

let initial = new URL(location.href).searchParams.get('level');
if (!LEVELS.includes(initial)) { try { initial = localStorage.getItem(KEY); } catch {} }
apply(LEVELS.includes(initial) ? initial : 'engineer');
for (const b of buttons) b.addEventListener('click', () => choose(b.dataset.level));
// Arrow keys move between levels, as in a radio group.
document.querySelector('.levels').addEventListener('keydown', e => {
  const step = {ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1}[e.key];
  if (!step) return;
  const at = LEVELS.indexOf(main.dataset.level);
  const next = LEVELS[(at + step + LEVELS.length) % LEVELS.length];
  choose(next);
  buttons.find(b => b.dataset.level === next).focus();
  e.preventDefault();
});
