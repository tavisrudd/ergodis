import init, { CampaignSession } from "./pkg/ergodis_wasm.js";

const MAX_FRAME_BYTES = (8 << 20) + 4096;
const encoder = new TextEncoder();
let session;
let generation;
let busy = false;

function boundedBytes(value) {
  if (typeof value !== "string" || value.length > MAX_FRAME_BYTES) throw new Error("session frame exceeds byte limit");
  const bytes = encoder.encode(value).byteLength;
  if (bytes > MAX_FRAME_BYTES) throw new Error("session frame exceeds byte limit");
  return bytes;
}
function errorText(error) { const value = String(error); return value.length <= 4096 ? value : `${value.slice(0, 4096)}…`; }
function newGeneration() { const bytes = new Uint8Array(16); crypto.getRandomValues(bytes); return `browser-${Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("")}`; }

try {
  await init();
  generation = newGeneration();
  session = new CampaignSession(generation);
  self.postMessage({ type: "ready", generation, maxFrameBytes: MAX_FRAME_BYTES });
} catch (error) { self.postMessage({ type: "fatal", error: errorText(error) }); }

self.addEventListener("message", ({ data }) => {
  if (!data || typeof data !== "object") return;
  if (data.type === "dispose") { session?.free?.(); session = undefined; self.postMessage({ type: "disposed", generation }); self.close(); return; }
  if (data.type !== "request" || busy || !session) { self.postMessage({ type: "error", generation: data.generation, id: data.id, error: busy ? "session worker is busy" : "session worker is unavailable" }); return; }
  if (data.generation !== generation || !Number.isInteger(data.id) || data.id < 0 || data.id > 0xffff_ffff || typeof data.frame !== "string") { self.postMessage({ type: "error", generation: data.generation, id: data.id, error: "invalid session request correlation" }); return; }
  busy = true;
  try {
    boundedBytes(data.frame);
    const request = JSON.parse(data.frame);
    if (!request?.envelope || request.envelope.session_id !== generation || request.envelope.request_id !== data.id) throw new Error("inner session request correlation differs from frame");
    const responseJson = session.dispatchJson(data.frame);
    boundedBytes(responseJson);
    const response = JSON.parse(responseJson);
    if (!response || typeof response.kind !== "string") throw new Error("session response has no kind");
    self.postMessage({ type: "response", generation, id: data.id, responseJson });
  } catch (error) {
    const fatal = error instanceof WebAssembly.RuntimeError;
    self.postMessage({ type: fatal ? "fatal" : "error", generation, id: data.id, error: errorText(error) });
    if (fatal) self.close();
  }
  finally { busy = false; }
});
