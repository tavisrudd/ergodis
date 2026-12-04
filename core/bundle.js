import { BundleClient } from "./bundle-client.js";
import { IndexedRepository } from './repository-client.js';
import { newRunId } from "./run-id.js";

const client = new BundleClient();
let currentFile;
let currentView;
const issuedIds = new Set();
const get = (name) => document.getElementById(`bundle-${name}`);
const text = (parent, value) => {
  const p = document.createElement("p");
  p.textContent = value;
  parent.append(p);
};
async function openBundle(file, selected) {
  if (!file || get("file").disabled) return;
  get("file").disabled = true;
  get("example").disabled = true;
  get("download").disabled = true;
  currentFile = undefined;
  currentView = undefined;
  get("action-status").textContent = "";
  get("action-output").textContent = "";
  get("view").hidden = true;
  get("output").textContent = "";
  get("records").replaceChildren();
  get("missing").replaceChildren();
  get("status").textContent = "Inspecting bundle…";
  try {
    const view = await client.inspect(file);
    currentFile = file;
    currentView = view;
    const m = view.manifest;
    get("manifest").textContent = `${m.specs} specifications · ${m.records} records · ${m.blobs} content blobs`;
    for (const r of view.records) {
      const article = document.createElement("article");
      text(article, `${r.kind} · Run ${r.run_id} · Sequence ${r.sequence}`);
      text(article, `Record: ${r.record_id}`);
      text(article, `Specification: ${r.spec_id}`);
      text(article, `Declared search mode: ${r.declared_mode ?? "Unknown (specification missing)"}`);
      if (r.predecessor) text(article, `Predecessor: ${r.predecessor}`);
      if (r.fork_parent) text(article, `Fork parent: run ${r.fork_parent.run_id}, sequence ${r.fork_parent.sequence}, record ${r.fork_parent.record_id}`);
      get("records").append(article);
    }
    if (!view.records.length) text(get("records"), "No run records included.");
    for (const id of view.missing.specs) text(get("missing"), `Missing specification: ${id}`);
    for (const id of view.missing.parents) text(get("missing"), `Absent parent (unresolved ancestry): ${id}`);
    for (const r of view.missing.content) text(get("missing"), `Missing ${r.kind} (${r.format}): ${r.id}`);
    if (!Object.values(view.missing).some((items) => items.length)) text(get("missing"), "No missing dependencies declared by included metadata. Opaque payloads may reference additional material.");
    get("output").textContent = JSON.stringify(view, null, 2);
    get("view").hidden = false;
    get("status").textContent = "Bundle opened. Choose an action below.";
    choices(get("record"), view.records.map((r) => [r.record_id, `${r.kind === "Fork" ? "Derived run" : r.kind === "Update" ? "Later step" : "Original run"} · ${r.run_id.slice(-8)} · record ${r.sequence}`]));
    get("record-picker").hidden = view.records.length < 2;
    choices(get("spec"), view.specifications.map((s) => [s.id, `${s.mode} · ${s.id}`]));
    if (selected) get("record").value = selected;
    selectedRecord();
  } catch (error) {
    get("status").textContent = `Bundle rejected: ${error.message}`;
  } finally {
    get("file").disabled = false;
    get("example").disabled = false;
    get("download").disabled = !currentFile;
    get("file").value = "";
  }
}
get("file").addEventListener("change", () => openBundle(get("file").files[0]));
get("example").addEventListener("click", async () => {
  get("example").disabled = true;
  get("file").disabled = true;
  get("view").hidden = true;
  get("status").textContent = "Loading example…";
  currentFile = undefined;
  currentView = undefined;
  try {
    const response = await fetch('./example.bundle');
    if (!response.ok) throw new Error("The example file could not be loaded");
    const blob = await response.blob();
    get("file").disabled = false;
    await openBundle(new File([blob], 'Example run.bundle'));
    get("view").scrollIntoView({ behavior: 'smooth', block: 'start' });
  } catch (error) { get("status").textContent = error.message; }
  finally { get("example").disabled = false; get("file").disabled = false; }
});


function choices(select, items) {
  select.replaceChildren();
  for (const [value, label] of items) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    select.append(option);
  }
}
function clearReport() {
  get("action-status").textContent = "";
  get("action-output").textContent = "";
}
function selectedEvidence() {
  clearReport();
  const record = currentView?.records.find((r) => r.record_id === get("record").value);
  const ref = record?.evidence.find((r) => r.id === get("evidence").value);
  get("check-state").textContent = ref ? "Not checked" : "No evidence attached";
  get("check-state").dataset.checked = 'false';
  get("verify").disabled = !ref?.supported || !ref?.included;
  get("support").textContent = !ref ? "This record has no saved evidence to check." : !ref.supported
    ? "Unsupported evidence format. You can still explore and save this run."
    : !ref.included ? "Missing evidence data. Open a file that includes the snapshot to check it."
    : "A snapshot is included and ready to check.";
}
function selectedSpec() {
  get("mode").value = currentView?.specifications.find((s) => s.id === get("spec").value)?.mode ?? "ProofGenerating";
}
function selectedRecord() {
  const record = currentView?.records.find((r) => r.record_id === get("record").value);
  choices(get("evidence"), (record?.evidence ?? []).map((r, index) => [r.id, `Snapshot ${index + 1} · ${r.format}`]));
  get("title").textContent = currentFile?.name?.replace(/\.bundle$/i, '') || `Saved run ${record?.run_id.slice(-8) ?? ''}`;
  const missing = Object.values(currentView?.missing ?? {}).reduce((n, items) => n + items.length, 0);
  get("summary").textContent = `${record?.kind === 'Fork' ? 'New run linked to its parent' : 'Saved run record'} · ${currentView?.manifest.records ?? 0} ${currentView?.manifest.records === 1 ? "record" : "records"} in this file.${missing ? ' Some referenced data is missing; see file contents below.' : ''}`;
  if (currentView?.specifications.some((s) => s.id === record?.spec_id)) get("spec").value = record.spec_id;
  selectedSpec();
  selectedEvidence();
  get("fork").disabled = !record || !get("spec").value;
  get("save").disabled = !record;
  get("save-child").disabled = get("fork").disabled;
}
get("record").addEventListener("change", selectedRecord);
get("evidence").addEventListener("change", selectedEvidence);
get("spec").addEventListener("change", () => { clearReport(); selectedSpec(); });
get("mode").addEventListener("change", clearReport);

async function action(work) {
  clearReport();
  const controls = ["file", "record", "evidence", "spec", "mode", "verify", "fork", "save", "save-child", "library-open", "library-create", "example", "download"];
  const disabled = controls.map((id) => get(id).disabled);
  controls.forEach((id) => { get(id).disabled = true; });
  get("action-status").textContent = "Working…";
  try { await work(); }
  catch (error) { get("action-status").textContent = `Action rejected: ${error.message}`; }
  finally {
    controls.forEach((id, index) => { get(id).disabled = disabled[index]; });
    if (repository) {
      get("library-open").disabled = !get("library-runs").options.length;
      get("library-create").disabled = true;
    }
  }
}
get("verify").addEventListener("click", () => action(async () => {
  const record = get("record").value;
  const evidence = get("evidence").value;
  const report = await client.verify(currentFile, record, evidence);
  get("action-output").textContent = JSON.stringify({ record, evidence, ...report }, null, 2);
  get("action-status").textContent = report.status === "Verified"
    ? "Verified selected snapshot. Its supplied summaries match its root."
    : `${report.status}: ${report.reason}`;
  get("check-state").textContent = report.status === 'Verified' ? 'Snapshot checked' : report.status;
  get("check-state").dataset.checked = String(report.status === 'Verified');
}));
async function makeChild(saveLocally) {
  if (issuedIds.size >= 4096) throw new Error("This page has issued 4096 child IDs; reload before creating more");
  const runId = newRunId();
  if (issuedIds.has(runId) || currentView.records.some((r) => r.run_id === runId)) throw new Error("Run ID collision; retry to generate a fresh ID");
  issuedIds.add(runId);
  const parent = get("record").value;
  const bytes = await client.fork(currentFile, parent, runId, get("spec").value, get("mode").value);
  const blob = new Blob([bytes], { type: "application/octet-stream" });
  if (saveLocally) {
    const view = await client.inspect(blob);
    await saveRun(blob, view.records.find((r) => r.run_id === runId));
    get("action-status").textContent = "Child saved locally. Parent preserved; reopen the child from the library.";
    return;
  }
  download(blob, `${runId}.bundle`);
  get("action-output").textContent = JSON.stringify({ run_id: runId, parent, verification: "Not checked", execution: "Not started" }, null, 2);
  get("action-status").textContent = "Child bundle downloaded. Parent preserved; no execution or verification authority transferred.";
 }
function download(blob, filename) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url; link.download = filename;
  try { link.click(); } finally { setTimeout(() => URL.revokeObjectURL(url), 1000); }
}
get("download").addEventListener("click", () => {
  if (currentFile) download(currentFile, currentFile.name || 'saved-runs.bundle');
});
get("fork").addEventListener("click", () => action(() => makeChild(false)));
get("save-child").addEventListener("click", () => action(() => makeChild(true)));

let repository;
async function refreshLibrary() {
  const view = await repository.snapshot();
  choices(get("library-runs"), view.runs.map((r) => [r.head, `Run ${r.run.slice(-8)} · revision ${r.revision}`]));
  get("library-open").disabled = !view.runs.length;
  get("library-picker").hidden = !view.runs.length;
  get("library-create").disabled = true;
  get("save").disabled = !currentFile;
  get("save-child").disabled = get("fork").disabled;
  get("library-status").textContent = `${view.runs.length} saved runs. ${view.runs.length ? "Choose one below to continue exploring." : "Save an opened run to see it here."}`;
}
async function openLibrary() {
  try { repository = await IndexedRepository.open(); await refreshLibrary(); }
  catch (error) {
    get("library-status").textContent = /missing or was removed/.test(error.message)
      ? "No saved runs found. Open the example, then save it here."
      : `Local storage is unavailable: ${error.message}. You can still open and download files.`;
  }
  finally { get("library-create").disabled = !!repository; }
}
get("library-create").addEventListener("click", async () => {
  get("library-create").disabled = true;
  try { repository = await IndexedRepository.create(); await refreshLibrary(); }
  catch (error) { get("library-status").textContent = `Storage unavailable: ${error.message}`; get("library-create").disabled = false; }
});
get("library-open").addEventListener("click", async () => {
  get("library-open").disabled = true;
  try {
    const selected = get("library-runs").value;
    const file = await repository.exportBundle();
    await openBundle(file, selected);
  } catch (error) { get("library-status").textContent = error.message; }
  finally { get("library-open").disabled = !get("library-runs").options.length; }
});
async function saveRun(file, record) {
  if (!repository) {
    // Clicking Save explicitly requests local persistence, including first-use setup.
    try { repository = await IndexedRepository.open(); }
    catch (error) {
      if (!/missing or was removed/.test(error.message)) throw error;
      repository = await IndexedRepository.create();
    }
  }
  if (!record || record.sequence !== '0') throw new Error("This record is a later step. Choose its original or derived starting record to save it.");
  await repository.publish(file);
  const view = await repository.snapshot();
  const existing = view.runs.find((r) => r.run === record.run_id);
  if (existing && existing.head !== record.record_id) throw new Error("A different step of this run is already saved. Create a new run to keep this version separately.");
  if (!existing) await repository.apply(newRunId(), { Create: {
    run: record.run_id, initial: record.record_id, limit: { logical: '0', physical: '0' },
  } });
  await refreshLibrary();
}
get("save").addEventListener("click", () => action(async () => {
  await saveRun(currentFile, currentView.records.find((r) => r.record_id === get("record").value));
  get("action-status").textContent = "Run saved locally. Reopening requires fresh explicit verification.";
}));
void openLibrary();
