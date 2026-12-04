import { newRunId } from './run-id.js';
import { prepareOfflineModule } from './compiled-module.js';

const STORE = 'repository';
const LIMIT = 16 * 1024 * 1024;
const missing = () => new Error('Local repository is missing or was removed. Restore a downloaded bundle or explicitly create a new library.');

// Each bounded replay lives in a disposable Worker; no WASM/Blob await occurs
// inside an IndexedDB transaction. Prepared candidates are committed by CAS.
async function replay(request) {
  const { module, remainingMs } = await prepareOfflineModule();
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./repository-worker.js', import.meta.url), { type: 'module' });
    const finish = (error, value) => {
      clearTimeout(timer); worker.terminate();
      if (error) reject(error); else resolve(value);
    };
    const timer = setTimeout(() => finish(new Error('Repository preparation timed out; no write attempted')), remainingMs);
    worker.onerror = () => finish(new Error('Repository worker failed; no write attempted'));
    worker.onmessageerror = () => finish(new Error('Unreadable repository worker response'));
    worker.onmessage = ({ data }) => data?.error ? finish(new Error(data.error)) : finish(null, data.value);
    try { worker.postMessage({ ...request, module }); } catch (error) { finish(error); }
  });
}

function connect(name, create) {
  return new Promise((resolve, reject) => {
    let request;
    let reason;
    try { request = indexedDB.open(name, 1); }
    catch (error) { reject(error); return; }
    request.onupgradeneeded = () => {
      if (!create) { reason = missing(); request.transaction.abort(); }
      else request.result.createObjectStore(STORE);
    };
    request.onblocked = () => { reason = new Error('Repository upgrade is blocked; close other tabs and retry'); reject(reason); };
    request.onerror = () => reject(reason ?? request.error);
    request.onsuccess = () => {
      if (reason) { request.result.close(); return; }
      request.result.onversionchange = () => request.result.close();
      resolve(request.result);
    };
  });
}

// Resolve only on transaction completion, never on a successful put request.
// Exceptions and quota failures abort the entire transaction and have no receipt.
function transaction(db, mode, body) {
  return new Promise((resolve, reject) => {
    let tx;
    try { tx = db.transaction(STORE, mode, mode === 'readwrite' ? { durability: 'strict' } : {}); }
    catch (error) { reject(error); return; }
    let value;
    let reason;
    const fail = (error) => { reason = error; try { tx.abort(); } catch { /* already inactive */ } };
    tx.oncomplete = () => resolve(value);
    tx.onabort = () => reject(reason ?? tx.error ?? new Error('Repository transaction aborted; no acknowledgement'));
    tx.onerror = () => { /* request errors abort by default */ };
    const store = tx.objectStore(STORE);
    const request = store.get('state');
    request.onsuccess = () => {
      try { value = body(request.result, store); } catch (error) { fail(error); }
    };
  });
}
function validate(state) {
  if (!state) throw missing();
  if (state.schema !== 1 || typeof state.token !== 'string' || typeof state.id !== 'string' ||
      !(state.image instanceof Blob) || state.image.size > LIMIT) throw new Error('Invalid stored repository envelope');
  return state;
}

export class IndexedRepository {
  #db;
  #id;
  constructor(db, id) { this.#db = db; this.#id = id; }
  static async open(name = 'ergodis-runs-v1') {
    const db = await connect(name, false);
    try {
      const state = await transaction(db, 'readonly', validate);
      const view = await replay({ operation: 'snapshot', image: state.image });
      if (view.repository !== state.id) throw new Error('Repository identity mismatch');
      return new IndexedRepository(db, state.id);
    } catch (error) { db.close(); throw error; }
  }
  static async create(name = 'ergodis-runs-v1') {
    const id = newRunId();
    const prepared = await replay({ operation: 'create', id });
    const db = await connect(name, true);
    try {
      await transaction(db, 'readwrite', (state, store) => {
        if (state) throw new Error('A local repository already exists; open it instead');
        store.put({ schema: 1, id, token: newRunId(), image: new Blob([prepared.bytes]) }, 'state');
      });
      return new IndexedRepository(db, id);
    } catch (error) { db.close(); throw error; }
  }
  close() { this.#db.close(); }
  async #read() {
    return transaction(this.#db, 'readonly', (value) => {
      const state = validate(value);
      if (state.id !== this.#id) throw new Error('Repository was replaced; reopen it explicitly');
      return state;
    });
  }
  async snapshot() {
    const state = await this.#read();
    const view = await replay({ operation: 'snapshot', image: state.image });
    if (view.repository !== this.#id) throw new Error('Repository identity mismatch');
    return { ...view, persistence: 'RestartPersistent' };
  }
  async exportBundle() {
    const state = await this.#read();
    return new Blob([await replay({ operation: 'export', image: state.image })], { type: 'application/octet-stream' });
  }
  async publish(bundle) {
    if (!(bundle instanceof Blob) || bundle.size > LIMIT) throw new Error('Bundle exceeds the 16 MiB limit');
    return this.#mutate({ operation: 'publish', bundle });
  }
  async apply(request, command) {
    const json = JSON.stringify({ request, command });
    if (new TextEncoder().encode(json).length > 16384) throw new Error('Command exceeds 16 KiB');
    return this.#mutate({ operation: 'apply', request: json });
  }
  async #mutate(operation) {
    const before = await this.#read();
    const prepared = await replay({ ...operation, image: before.image });
    if (prepared.snapshot.repository !== this.#id || prepared.bytes.byteLength > LIMIT) throw new Error('Invalid prepared repository');
    // No silent retry: caller keeps the exact request ID to resolve an ambiguous
    // acknowledgement. A stale semantic revision/fence is never rebased here.
    await transaction(this.#db, 'readwrite', (value, store) => {
      const current = validate(value);
      if (current.id !== before.id || current.token !== before.token) throw new Error('Repository changed concurrently; reload and retry the same request ID');
      store.put({ schema: 1, id: current.id, token: newRunId(), image: new Blob([prepared.bytes]) }, 'state');
    });
    return {
      snapshot: { ...prepared.snapshot, persistence: 'RestartPersistent' },
      receipt: prepared.receipt ? { ...prepared.receipt, persistence: 'RestartPersistent' } : undefined,
      persistence: 'RestartPersistent',
    };
  }
}
