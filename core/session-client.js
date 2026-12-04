const DEFAULT_TIMEOUT_MS = 30_000;
const MAX_FRAME_BYTES = (8 << 20) + 4096;
const encoder = new TextEncoder();

export class SessionClientError extends Error {}

/** One tab-bound, single-flight client for a browser CampaignSession worker. */
export class CampaignSessionClient {
  #worker;
  #generation;
  #ready;
  #readyReject;
  #readyCleanup;
  #readySettled = false;
  #pending;
  #nextRequestId = 0;
  #revisions = new Map();
  #closed = false;
  #timeoutMs;
  #maxFrameBytes = MAX_FRAME_BYTES;

  constructor({ workerUrl = new URL("./session-worker.js", import.meta.url), timeoutMs = DEFAULT_TIMEOUT_MS } = {}) {
    if (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0) {
      throw new SessionClientError("timeout must be a positive safe integer");
    }
    this.#timeoutMs = timeoutMs;
    this.#worker = new Worker(workerUrl, { type: "module" });
    this.#ready = new Promise((resolve, reject) => {
      this.#readyReject = reject;
      const timeout = setTimeout(
        () => this.#terminate(new SessionClientError("session worker did not become ready")),
        timeoutMs,
      );
      const settle = (error) => {
        if (this.#readySettled) return;
        this.#readySettled = true;
        this.#readyCleanup?.();
        this.#readyCleanup = undefined;
        if (error) reject(error);
        else resolve();
      };
      const handshake = ({ data }) => {
        if (!data || typeof data !== "object") return;
        if (data.type === "fatal") {
          this.#terminate(new SessionClientError(`session worker failed: ${data.error}`));
          return;
        }
        if (data.type !== "ready") return;
        try {
          boundedBytes(data.generation, 128);
          if (!Number.isSafeInteger(data.maxFrameBytes) || data.maxFrameBytes <= 0 || data.maxFrameBytes > MAX_FRAME_BYTES) {
            throw new SessionClientError("session worker returned invalid frame limit");
          }
          this.#generation = data.generation;
          this.#maxFrameBytes = data.maxFrameBytes;
          settle();
        } catch (error) {
          this.#terminate(new SessionClientError(String(error)));
        }
      };
      this.#readyCleanup = () => {
        clearTimeout(timeout);
        this.#worker.removeEventListener("message", handshake);
      };
      this.#worker.addEventListener("message", handshake);
    });
    this.#worker.addEventListener("message", ({ data }) => this.#receive(data));
    this.#worker.addEventListener("error", ({ message }) => this.#terminate(new SessionClientError(`session worker failed: ${message}`)));
    this.#worker.addEventListener("messageerror", () => this.#terminate(new SessionClientError("session worker message could not be decoded")));
  }

  ready() { return this.#ready; }
  get closed() { return this.#closed; }

  async create(id, spec) {
    const response = await this.#request("Create", { campaign_id: id, spec });
    this.#recordCampaign(response, id);
    return response;
  }

  async apply(id, command) {
    const revision = this.#revisions.get(id);
    if (!Number.isInteger(revision)) {
      throw new SessionClientError("campaign must be created, restored, or refreshed before apply");
    }
    const response = await this.#request("Apply", { campaign_id: id, expected_revision: revision, command });
    this.#recordCampaign(response, id);
    return response;
  }

  async snapshot(id) {
    const response = await this.#request("Snapshot", { campaign_id: id });
    this.#recordCampaign(response, id);
    return response;
  }

  checkpoint(id) { return this.#request("Checkpoint", { campaign_id: id }); }

  async restore(id, text) {
    if (typeof text !== "string") throw new SessionClientError("checkpoint must be opaque text");
    const restored = await this.#request("Restore", { campaign_id: id, checkpoint: text });
    this.#recordCampaign(restored, id);
    return this.snapshot(id);
  }

  close() {
    this.#terminate(new SessionClientError("session client closed"));
  }

  async #request(operation, fields) {
    await this.ready();
    if (this.#closed) throw new SessionClientError("session client closed");
    if (this.#pending) throw new SessionClientError("session client is busy; no request queue is provided");
    if (this.#nextRequestId > 0xffff_ffff) {
      this.#terminate(new SessionClientError("request ID exhausted"));
      throw new SessionClientError("request ID exhausted; create a fresh session");
    }
    const id = this.#nextRequestId++;
    const frame = JSON.stringify({ operation, envelope: { schema: 1, session_id: this.#generation, request_id: id }, ...fields });
    boundedBytes(frame, this.#maxFrameBytes);
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => {
        if (this.#pending?.id === id) {
          this.#terminate(new SessionClientError("session request timed out; worker terminated to avoid ambiguous replay"));
        }
      }, this.#timeoutMs);
      this.#pending = { id, operation, resolve, reject, timeout };
      try {
        this.#worker.postMessage({ type: "request", generation: this.#generation, id, frame });
      } catch (error) {
        // Sending may fail synchronously (for example, a closed transport).
        // Discard the instance rather than retain a pending request until timeout.
        this.#terminate(new SessionClientError(`session request could not be sent: ${String(error)}`));
      }
    });
  }

  #receive(data) {
    if (!data || typeof data !== "object" || data.type === "ready" || data.type === "disposed") return;
    const pending = this.#pending;
    if (!pending || data.generation !== this.#generation || data.id !== pending.id) return;
    this.#pending = undefined;
    clearTimeout(pending.timeout);
    if (data.type === "error") {
      pending.reject(new SessionClientError(String(data.error)));
      return;
    }
    try {
      if (data.type !== "response" || typeof data.responseJson !== "string") throw new Error("invalid correlated session response");
      boundedBytes(data.responseJson, this.#maxFrameBytes);
      const response = JSON.parse(data.responseJson);
      if (!response || response.kind !== pendingExpectedKind(pending.operation) || !response.response) {
        throw new Error("unexpected session response kind");
      }
      pending.resolve(response);
    } catch (error) {
      const failure = new SessionClientError(`session client closed: invalid correlated response: ${String(error)}`);
      this.#terminate(failure);
      pending.reject(failure);
    }
  }

  #recordCampaign(response, requestedId) {
    if (response.kind !== "Campaign" && response.kind !== "Applied") {
      throw new SessionClientError(`unexpected response kind ${response.kind}`);
    }
    const value = response.response;
    if (value.campaign_id !== requestedId || !Number.isInteger(value.revision) || value.revision < 0 || value.revision > 0xffff_ffff) {
      const failure = new SessionClientError("session client closed: invalid campaign revision response");
      this.#terminate(failure);
      throw failure;
    }
    this.#revisions.set(requestedId, value.revision);
  }

  #terminate(error) {
    if (this.#closed) return;
    this.#closed = true;
    if (!this.#readySettled) {
      this.#readySettled = true;
      this.#readyCleanup?.();
      this.#readyCleanup = undefined;
      this.#readyReject?.(error);
    }
    const pending = this.#pending;
    if (pending) {
      this.#pending = undefined;
      clearTimeout(pending.timeout);
      pending.reject(error);
    }
    this.#revisions.clear();
    this.#worker.terminate();
  }
}

function boundedBytes(value, limit) {
  if (typeof value !== "string" || value.length > limit) throw new SessionClientError("session frame exceeds byte limit");
  const bytes = encoder.encode(value).byteLength;
  if (bytes > limit) throw new SessionClientError("session frame exceeds byte limit");
  return bytes;
}

function pendingExpectedKind(operation) {
  if (operation === "Checkpoint") return "Checkpoint";
  if (operation === "Capabilities") return "Capabilities";
  if (operation === "Apply") return "Applied";
  return "Campaign";
}
