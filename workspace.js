import { CampaignSessionClient } from '/ergodis/core/session-client.js';

const $ = id => document.getElementById(id);
const show = (id, value) => { $(id).textContent = value; };
const json = value => JSON.stringify(value, null, 2);
const options = (id, rows) => $(id).replaceChildren(...rows.map(([value, label]) => {
  const option = document.createElement('option'); option.value = value; option.textContent = label; return option;
}));
function summary(id, rows) {
  $(id).replaceChildren(...rows.flatMap(([key, value]) => {
    const dt = document.createElement('dt'), dd = document.createElement('dd');
    dt.textContent = key; dd.textContent = value ?? '—'; return [dt, dd];
  }));
}
function download(blob, name) {
  const url = URL.createObjectURL(blob), a = document.createElement('a');
  a.href = url; a.download = name; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000);
}
let busy = false;
async function action(status, work) {
  if (busy) return;
  busy = true;
  const controls = [...document.querySelectorAll('.workspace button,.workspace input,.workspace select')];
  const disabled = controls.map(c => c.disabled);
  controls.forEach(c => { c.disabled = true; });
  show(status, 'Working…');
  try { await work(); }
  catch (error) { show(status, `Rejected: ${error.message}`); }
  finally {
    controls.forEach((c, i) => { c.disabled = disabled[i]; }); busy = false;
  }
}
let session;
const campaigns = new Map();
const selectedCampaign = () => campaigns.get($('campaigns').value);
async function runtime() {
  if (!session || session.closed) {
    if (campaigns.size) throw new Error('Worker unavailable. Reload and restore an exported checkpoint; tab sessions cannot be silently recreated.');
    session = new CampaignSessionClient();
  }
  await session.ready(); return session;
}
async function fileText(file) {
  if (!file || file.size > (4 << 20)) throw new Error('JSON import exceeds 4 MiB');
  return file.text();
}
function renderSessionList() {
  $('catalog-sessions').replaceChildren(...[...campaigns.values()].map(c => {
    const row = document.createElement('div'); row.className = 'campaign-row';
    const name = document.createElement('strong'); name.textContent = c.name;
    const payload = c.response.response, snapshot = payload.snapshot ?? payload.transition?.snapshot;
    const state = document.createElement('span'); state.textContent = snapshot?.phase ?? 'Loaded';
    const open = document.createElement('button'); open.textContent = 'Open';
    open.onclick = () => { $('campaigns').value = c.id; renderCampaign(); };
    row.append(name, state, open); return row;
  }));
}
function renderCampaign() {
  const c = selectedCampaign(); if (!c) return;
  renderSessionList();
  const payload = c.response.response;
  const s = payload.snapshot ?? payload.transition?.snapshot;
  $('wasm-content').hidden = false; show('wasm-title', c.name);
  summary('wasm-summary', [['State', s?.phase], ['Mode', s?.mode], ['Evidence', s?.evidence], ['Result', s?.result ? `Cost ${s.result.cost ?? 'unreachable'} · ${s.result.coverage}` : 'No completed execution']]);
  show('wasm-inspector', json(c.response));
  $('wasm-events').replaceChildren(...c.events.map(event => { const li = document.createElement('li'); li.textContent = event; return li; }));
  show('wasm-status', `Session ${c.id} · revision ${payload.revision}`);
}
function remember(c, response) {
  c.response = response; c.events.push(response.response.transition?.outcome ?? response.kind);
  if (c.events.length > 128) c.events.shift();
  renderCampaign();
}
async function importCampaign(file, checkpoint) {
  const text = await fileText(file), api = await runtime(), id = `campaign-${crypto.randomUUID()}`;
  const response = checkpoint ? await api.restore(id, text) : await api.create(id, JSON.parse(text));
  const c = {id, name:file.name, response, events:[]}; campaigns.set(id, c);
  options('campaigns', [...campaigns.values()].map(c => [c.id, c.name])); $('campaigns').value = id; remember(c, response);
}
for (const [input, checkpoint] of [['spec-file', false], ['checkpoint-file', true]]) $(input).onchange = () => {
  const file = $(input).files[0]; if (file) void action('wasm-status', () => importCampaign(file, checkpoint)); $(input).value = '';
};
$('campaigns').onchange = renderCampaign;
async function command(value) { const c = selectedCampaign(); if (!c) throw new Error('Load a campaign first'); remember(c, await (await runtime()).apply(c.id, value)); }
for (const button of document.querySelectorAll('[data-command]')) button.onclick = () => action('wasm-status', () => command({command:button.dataset.command}));
$('wasm-check').onclick = () => action('wasm-status', async () => {
  const max_assignments = Number($('assignments').value), max_cell_updates = Number($('updates').value);
  if (![max_assignments, max_cell_updates].every(n => Number.isSafeInteger(n) && n >= 0)) throw new Error('Budgets must be nonnegative integers');
  await command({command:'Check', budget:{max_assignments, max_cell_updates}});
});
$('candidate-file').onchange = () => {
  const file = $('candidate-file').files[0];
  if (file) void action('wasm-status', async () => command({command:'Propose', candidate:JSON.parse(await fileText(file))}));
  $('candidate-file').value = '';
};
$('checkpoint-export').onclick = () => action('wasm-status', async () => {
  const c = selectedCampaign(), response = await (await runtime()).checkpoint(c.id);
  download(new Blob([response.response.checkpoint], {type:'application/json'}), `${c.name.replace(/\.json$/, '')}.checkpoint.json`);
  show('wasm-status', 'Checkpoint exported. Restore replays it through the runtime.');
});
addEventListener('pagehide', () => { session?.close(); });
