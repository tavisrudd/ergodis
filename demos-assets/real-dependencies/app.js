// On real dependency data: two ecosystem tabs over one story. Each tab loads
// its corpus the first time it opens; npm opens first unless the address
// names Debian.

import {start as startNpm} from './npm.js';
import {start as startDebian} from './debian.js';

const ECOSYSTEMS = {npm: {tab: 'tab-npm', panel: 'panel-npm', start: startNpm}, debian: {tab: 'tab-debian', panel: 'panel-debian', start: startDebian}};

function show(name, {updateHash = true} = {}) {
  if (!ECOSYSTEMS[name]) name = 'npm';
  for (const [key, eco] of Object.entries(ECOSYSTEMS)) {
    const active = key === name;
    document.getElementById(eco.tab).setAttribute('aria-selected', String(active));
    document.getElementById(eco.panel).hidden = !active;
  }
  for (const node of document.querySelectorAll('#checked [data-eco]')) node.hidden = node.dataset.eco !== name;
  if (updateHash && location.hash.slice(1) !== name) history.replaceState(null, '', `#${name}`);
  ECOSYSTEMS[name].start();
}

for (const [key, eco] of Object.entries(ECOSYSTEMS)) document.getElementById(eco.tab).onclick = () => show(key);
window.addEventListener('hashchange', () => show(location.hash.slice(1), {updateHash: false}));
show(location.hash.slice(1) || 'npm', {updateHash: false});
