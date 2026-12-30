import { CampaignSessionClient } from "./session-client.js";
import { highlightEditor } from "./highlight.js";
import { campaignSpec, CHECK_BUDGET, PLANS } from "./shortcut-model.js";

const $ = (id) => document.getElementById(id);
for (const id of ["campaign-spec", "input"]) highlightEditor($(id), "json");
const client = new CampaignSessionClient();
const maxCheckpointBytes = 4 << 20;
// Default problem: the four-rack stripe, proposing that no rack reads its
// neighbour-stripe parity. The limits leave room for several checks and runs.
const defaultCoordinate = 3;
let campaignId;
let created = false;
let lastCheckpoint;
let sessionFailed = false;
let inFlight = false;
let acceptedCandidate;
let problemLabels;

function identifierBytes(id) {
  const value = $(id).value.trim();
  if (!/^[0-9a-fA-F]{64}$/.test(value)) throw new Error(`${$(id).labels[0].textContent} must contain exactly 64 hexadecimal characters.`);
  return Array.from(value.match(/.{2}/g), (byte) => Number.parseInt(byte, 16));
}

function provenance(generatorId, runId) {
  return { kind: "Human", parents: [], generator: identifierBytes(generatorId), run: identifierBytes(runId) };
}

function candidate() {
  return {
    parameters: { coordinate: Number($("campaign-coordinate").value), value: Number($("campaign-value").value) },
    theorem_origin: provenance("campaign-theorem-generator", "campaign-theorem-run"),
    parameter_origin: provenance("campaign-parameter-generator", "campaign-parameter-run"),
  };
}

function sampleSpec() {
  const spec = campaignSpec(defaultCoordinate);
  spec.initial_candidate = candidate();
  spec.mode = $("campaign-mode").value;
  spec.limits = {
    max_events: 32,
    max_check_assignments: 4 * PLANS,
    max_check_cell_updates: 4 * CHECK_BUDGET.max_cell_updates,
    max_executions: 16,
  };
  return spec;
}

// Checker choices index the problem's labels after removing duplicate values
// (keeping the cheapest) and sorting the values lexicographically.
function canonicalLabels(problem) {
  if (!Array.isArray(problem?.labels)) return undefined;
  const labels = new Map();
  for (const label of problem.labels) {
    const key = JSON.stringify(label.values);
    const prior = labels.get(key);
    if (prior === undefined || label.cost < prior.cost) labels.set(key, label);
  }
  return [...labels.values()].map((label) => label.values)
    .sort((left, right) => JSON.stringify(left).localeCompare(JSON.stringify(right)));
}

function describeLabels(labels) {
  return labels.map((values, block) => `block ${block}: ${Array.isArray(values) ? values.join("") : "?"}`).join(" · ");
}

function describeChoices(snapshot) {
  const lines = [];
  const refutation = snapshot.refutation;
  if (refutation && Array.isArray(refutation.choices)) {
    const labels = problemLabels && refutation.choices.map((index) => problemLabels[index]);
    const shown = labels && labels.every(Boolean) ? describeLabels(labels) : `label indices ${refutation.choices.join(", ")}`;
    lines.push(`Valid answer the restriction would lose (rejected at block ${refutation.rejected_block}): ${shown}`);
  }
  const result = snapshot.result;
  if (result && result.cost !== null && Array.isArray(result.local_labels)) lines.push(`Prior run: ${describeLabels(result.local_labels)}`);
  else if (result) lines.push("Prior run found no choices that meet the target.");
  return lines.join("\n") || "—";
}

function nextCampaignId(prefix = "campaign") {
  return `${prefix}-${crypto.randomUUID()}`;
}

function setBusy(busy, message) {
  for (const button of $("campaign-controls").querySelectorAll("button")) button.disabled = busy;
  $("campaign-checkpoint-file").disabled = busy;
  $("campaign-mode").disabled = busy || created;
  $("campaign-spec").disabled = busy || created;
  if (message) $("campaign-status").textContent = message;
}

function hexadecimal(bytes) {
  return Array.isArray(bytes) ? bytes.map((byte) => Number(byte).toString(16).padStart(2, "0")).join("") : "unknown";
}

function formatOrigin(origin) {
  if (!origin || typeof origin !== "object") return "unknown";
  const parents = Array.isArray(origin.parents) ? origin.parents.map(hexadecimal).join(", ") || "none" : "unknown";
  return `${origin.kind ?? "unknown"}; generator ${hexadecimal(origin.generator)}; run ${hexadecimal(origin.run)}; parents ${parents}`;
}

function parseCheckpoint(checkpointText) {
  try { return JSON.parse(checkpointText); } catch { return undefined; }
}

function acceptedCandidateFromCheckpoint(checkpoint) {
  let accepted = checkpoint?.spec?.initial_candidate;
  if (!accepted) return undefined;
  for (const record of checkpoint.records ?? []) {
    if (record?.command?.command === "Propose" && record?.transition?.outcome === "Proposed" && record.command.candidate) {
      accepted = record.command.candidate;
    }
  }
  return accepted;
}

function resetState() {
  for (const id of ["current-mode", "current-evidence", "latest-outcome", "prior-coverage", "budget", "cost", "choices", "provenance"]) {
    $(`campaign-${id}`).textContent = "—";
  }
}

function show(kind, response) {
  const snapshot = response?.snapshot ?? response?.transition?.snapshot;
  if (snapshot) {
    $("campaign-current-mode").textContent = snapshot.mode ?? "—";
    $("campaign-current-evidence").textContent = snapshot.evidence ?? "—";
    $("campaign-prior-coverage").textContent = snapshot.result?.coverage ?? "No completed run";
    $("campaign-budget").textContent = `${snapshot.spent_assignments ?? 0} assignments · ${snapshot.spent_cell_updates ?? 0} cell updates · ${snapshot.executions ?? 0} executions`;
    $("campaign-cost").textContent = !snapshot.result ? "—" : snapshot.result.cost === null ? "No feasible choice" : String(snapshot.result.cost);
    $("campaign-choices").textContent = describeChoices(snapshot);
  }
  const outcome = response?.transition?.outcome ?? kind ?? "—";
  $("campaign-latest-outcome").textContent = typeof outcome === "string" ? outcome : JSON.stringify(outcome);
  $("campaign-provenance").textContent = acceptedCandidate
    ? `Theorem: ${formatOrigin(acceptedCandidate.theorem_origin)}\nParameter: ${formatOrigin(acceptedCandidate.parameter_origin)}`
    : "unknown (the imported checkpoint does not expose a safely decoded accepted candidate)";
  $("campaign-output").textContent = JSON.stringify({ kind, response }, null, 2);
  $("campaign-status").textContent = "Ready";
}

async function perform(message, action, requiresCreated = true) {
  if (inFlight) {
    $("campaign-status").textContent = "A Worker request is already running.";
    return undefined;
  }
  if (requiresCreated && !created) {
    const error = "Create a campaign first.";
    $("campaign-status").textContent = error;
    $("campaign-output").textContent = error;
    return undefined;
  }
  inFlight = true;
  setBusy(true, message);
  try { return await action(); }
  catch (error) {
    const detail = String(error);
    const failedSession = client.closed;
    sessionFailed ||= failedSession;
    $("campaign-status").textContent = failedSession
      ? "Session failed. Reload this page before making another request."
      : `Request failed: ${detail}`;
    $("campaign-output").textContent = failedSession && lastCheckpoint
      ? `${detail}\n\nThe last opaque checkpoint is retained only in the already exported or imported file. Reload, then import that file into a new campaign.`
      : detail;
    return undefined;
  }
  finally { inFlight = false; setBusy(sessionFailed); }
}

async function createCampaign() {
  let spec;
  try { spec = JSON.parse($("campaign-spec").value); }
  catch { throw new Error("Specification JSON is invalid."); }
  spec.mode = $("campaign-mode").value;
  spec.initial_candidate = candidate();
  const newCampaignId = nextCampaignId();
  const result = await client.create(newCampaignId, spec);
  campaignId = newCampaignId;
  created = true;
  acceptedCandidate = spec.initial_candidate;
  problemLabels = canonicalLabels(spec.problem);
  $("campaign-mode").disabled = true;
  $("campaign-spec").disabled = true;
  show(result.kind, result.response);
}

async function apply(command) {
  const result = await client.apply(campaignId, command);
  if (result.response.transition.outcome === "Proposed") acceptedCandidate = command.candidate;
  show(result.kind, result.response);
  return result;
}

$("campaign-spec").value = JSON.stringify(sampleSpec(), null, 2);
$("campaign-create").addEventListener("click", () => perform("Creating campaign…", createCampaign, false));
$("campaign-new").addEventListener("click", () => {
  if (inFlight || sessionFailed) return;
  campaignId = undefined; created = false; acceptedCandidate = undefined; problemLabels = undefined;
  $("campaign-mode").disabled = false; $("campaign-spec").disabled = false;
  resetState();
  $("campaign-output").textContent = ""; $("campaign-status").textContent = "Configure a new campaign. Existing local campaigns remain bounded in this Worker session.";
});
$("campaign-propose").addEventListener("click", () => perform("Proposing restriction…", () => apply({ command: "Propose", candidate: candidate() })));
$("campaign-check").addEventListener("click", () => perform("Checking finite restriction…", () => apply({ command: "Check", budget: CHECK_BUDGET })));
$("campaign-execute").addEventListener("click", () => perform("Executing bounded campaign…", () => apply({ command: "Execute" })));
$("campaign-cancel").addEventListener("click", () => perform("Cancelling future commands…", () => apply({ command: "Cancel" })));
$("campaign-resume").addEventListener("click", () => perform("Reopening command gate…", () => apply({ command: "Resume" })));

$("campaign-checkpoint-export").addEventListener("click", () => perform("Preparing checkpoint…", async () => {
  const result = await client.checkpoint(campaignId);
  lastCheckpoint = result.response.checkpoint;
  const blob = new Blob([lastCheckpoint], { type: "application/json" });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob); link.download = `${campaignId}.checkpoint.json`; link.click(); URL.revokeObjectURL(link.href);
  show(result.kind, result.response);
}));

$("campaign-checkpoint-file").addEventListener("change", async ({ target }) => {
  const [file] = target.files;
  target.value = "";
  if (!file) return;
  if (file.size > maxCheckpointBytes) { $("campaign-status").textContent = "Import rejected: checkpoint exceeds the bounded file size."; return; }
  await perform("Replaying imported checkpoint…", async () => {
    const checkpoint = await file.text();
    const newCampaignId = nextCampaignId("imported-campaign");
    const result = await client.restore(newCampaignId, checkpoint);
    const decoded = parseCheckpoint(checkpoint);
    lastCheckpoint = checkpoint;
    campaignId = newCampaignId;
    created = true; $("campaign-mode").disabled = true; $("campaign-spec").disabled = true;
    $("campaign-mode").value = result.response.snapshot.mode;
    acceptedCandidate = acceptedCandidateFromCheckpoint(decoded);
    problemLabels = canonicalLabels(decoded?.spec?.problem);
    show(result.kind, result.response);
  }, false);
});

window.addEventListener("beforeunload", () => client.close());
setBusy(true);
client.ready().then(() => setBusy(false, "Ready to create a local campaign")).catch((error) => { $("campaign-status").textContent = `Worker failed: ${String(error)}`; });
