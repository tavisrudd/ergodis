import { prepareOfflineModule } from './compiled-module.js';
import { MAX_BUNDLE_BYTES } from './bundle-limits.js';
export { MAX_BUNDLE_BYTES } from './bundle-limits.js';
const contentId = (value) => typeof value === "string" && /^[0-9a-f]{64}$/i.test(value);

// One inspection at a time per client. Each Worker is disposed after completion,
// releasing both the input and the WASM heap, including after errors/timeouts.
export class BundleClient {
  #busy = false;
  async capture({runId, mode, model, query, representation, semantics, sourceState, snapshot = null, packages = [], evidence = [], parentBundle = null, parentRecord = null}) {
    if (!Array.isArray(packages) || packages.length > 64 || !Array.isArray(evidence) || evidence.length > 64) throw new Error("Capture reference limit");
    const pieces = []; let total = 0;
    const segment = value => {
      if (!value || typeof value.format !== "string" || !value.format || new TextEncoder().encode(value.format).length > 96 || !(value.bytes instanceof Uint8Array || value.bytes instanceof Blob)) throw new Error("Invalid capture segment");
      const length = value.bytes instanceof Blob ? value.bytes.size : value.bytes.byteLength;
      total += length;
      if (length > 4 * 1024 * 1024 || total > MAX_BUNDLE_BYTES) throw new Error("Capture payload capacity");
      pieces.push(value.bytes);return {format: value.format, length};
    };
    const metadata = {schema: 1, run_id: runId, mode, model: segment(model), query: segment(query),
      representation: segment(representation), semantics: segment(semantics), source_state: segment(sourceState),
      snapshot: snapshot ? segment(snapshot) : null, packages: packages.map(segment), evidence: evidence.map(segment)};
    const encoded = JSON.stringify(metadata);
    if (new TextEncoder().encode(encoded).length > 65536) throw new Error("Capture metadata capacity");
    // Blob snapshots mutable caller buffers before the first asynchronous step.
    if ((parentBundle === null) !== (parentRecord === null)) throw new Error("Child capture requires both parent bundle and boundary");
    if (parentBundle !== null) {
      if (!(parentBundle instanceof Blob) || parentBundle.size > MAX_BUNDLE_BYTES || !contentId(parentRecord)) throw new Error("Invalid parent bundle or boundary");
      const payloadBlob = new Blob(pieces);
      return this.#request(parentBundle, {operation: "capture-child", metadata: encoded, parentRecord, payloadBlob});
    }
    return this.#request(new Blob(pieces), {operation: "capture", metadata: encoded});
  }
  async content(file, id) {
    if (!contentId(id)) throw new Error("Invalid content identity");
    return this.#request(file, {operation: "content", id});
  }
  async contentMany(file, ids) {
    if (!Array.isArray(ids) || ids.length < 1 || ids.length > 32 || !ids.every(contentId)) {
      throw new Error("Content identity count or value is invalid");
    }
    // Freeze caller input before Worker setup can yield.
    const idsJson = JSON.stringify(ids.slice());
    const snapshot = JSON.parse(idsJson);
    if (!Array.isArray(snapshot) || snapshot.length < 1 || snapshot.length > 32 ||
        !snapshot.every(contentId)) throw new Error("Content identity count or value is invalid");
    if (new TextEncoder().encode(idsJson).byteLength > 4096) throw new Error("Content identity list exceeds 4096 bytes");
    const packed = await this.#request(file, {operation: "content-many", idsJson});
    if (!(packed instanceof ArrayBuffer)) throw new Error("Invalid packed content response");
    if (packed.byteLength > MAX_BUNDLE_BYTES) throw new Error("Packed content response exceeds the 16 MiB limit");
    const view = new DataView(packed);
    if (view.byteLength < 4 || view.getUint32(0, true) !== snapshot.length) throw new Error("Invalid packed content count");
    const contents = [];
    let offset = 4;
    for (let index = 0; index < snapshot.length; index++) {
      if (offset + 4 > view.byteLength) throw new Error("Truncated packed content length");
      const length = view.getUint32(offset, true);offset += 4;
      if (length > view.byteLength - offset) throw new Error("Truncated packed content bytes");
      contents.push(new Uint8Array(packed, offset, length));offset += length;
    }
    if (offset !== view.byteLength) throw new Error("Trailing packed content bytes");
    return contents;
  }
  async inspect(file) {
    return this.#request(file, { operation: "inspect" });
  }
  async verify(file, record, evidence) {
    if (!contentId(record) || !contentId(evidence)) throw new Error("Invalid record/evidence identity");
    return this.#request(file, { operation: "verify", record, evidence });
  }
  async fork(file, parent, runId, spec, mode) {
    if (!contentId(parent) || !contentId(spec) || typeof runId !== "string" ||
        !/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(runId) ||
        !["ProofGenerating", "Heuristic"].includes(mode)) throw new Error("Invalid fork identity or mode");
    return this.#request(file, { operation: "fork", parent, runId, spec, mode });
  }
  async #request(file, action) {
    if (this.#busy) throw new Error("An inspection is already in progress");
    if (!(file instanceof Blob) || file.size > MAX_BUNDLE_BYTES) {
      throw new Error("Bundle exceeds the 16 MiB file limit");
    }
    if (action.operation === "capture-child" && (!(action.payloadBlob instanceof Blob) || action.payloadBlob.size > MAX_BUNDLE_BYTES || !contentId(action.parentRecord))) {
      throw new Error("Invalid child capture payload or boundary");
    }
    this.#busy = true;
    let worker;
    try {
      const { module, remainingMs } = await prepareOfflineModule();
      worker = new Worker(new URL("./bundle-worker.js", import.meta.url), { type: "module" });
      return await new Promise((resolve, reject) => {
        const finish = (error, value) => {
          clearTimeout(timer);
          if (error) reject(error); else resolve(value);
        };
        const timer = setTimeout(() => finish(new Error("Bundle inspection timed out")), remainingMs);
        worker.onerror = event => finish(new Error(`Bundle inspection worker failed${event.message ? ': ' + event.message : ''}`));
        worker.onmessageerror = () => finish(new Error("Unreadable inspection response"));
        worker.onmessage = ({ data }) => {
          if (data?.error) finish(new Error(data.error));
          else if (data?.view) finish(null, data.view);
          else finish(new Error("Invalid inspection response"));
        };
        // Blob cloning shares immutable backing bytes; only the Worker reads it.
        try { worker.postMessage({ file, ...action, module }); }
        catch (error) { finish(error); }
      });
    } finally {
      worker?.terminate();
      this.#busy = false;
    }
  }
}
