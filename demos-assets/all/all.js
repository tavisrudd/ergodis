// The Demos page: every demo of the tour by group, each group with an anchor
// that the breadcrumbs and the sidebar link to.
import { tourTracks } from '/ergodis/demos-assets/kit/tour.js';

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const slug = title => title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
const ABOUT = {
  'storage-repair': 'Read as little as possible to recover lost data, and plan repairs within a budget.',
  'datalog-over-graphs': 'Follow rules through packages, accounts and programs, and prove that nothing was missed.',
  'discovered-shortcuts': 'Watch Ergodis find a shortcut, prove it safe and use it in the same run.',
  'quantum-error-correction': 'Find out what a quantum code can detect, repair and survive.',
  'going-further': 'How it works, how it compares, your own workloads, and a game.',
};

const tracks = (await tourTracks).filter(track => track.chapters.some(c => c.route !== '/demos'));
const list = document.getElementById('demo-list');
list.innerHTML = tracks.map(track => {
  const id = slug(track.title);
  return `<section class="part demo-group" aria-labelledby="${id}">
    <header><h2 id="${id}">${escape(track.title)}</h2>${ABOUT[id] ? `<p>${ABOUT[id]}</p>` : ''}</header>
    <ul>${track.chapters.filter(c => c.route !== '/demos').map(c => `<li><a href="/ergodis${escape(c.route)}"><strong>${escape(c.title)}</strong><span>${escape(c.idea)}</span></a></li>`).join('')}</ul>
  </section>`;
}).join('');
// The groups are drawn after the address was first looked up.
const target = location.hash && document.getElementById(decodeURIComponent(location.hash.slice(1)));
if (target) target.scrollIntoView();
document.body.dataset.ready = 'true';
