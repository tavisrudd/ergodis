// The access page's Worker for the browser package. It holds one checked
// recursive query (RecursiveSession), whose runtime checks every proposed
// update with the independent verifier before it commits, and it asks Evolve
// for candidate edit sets from scored observations (proposeEvolutionJson).
import init, { RecursiveSession, proposeEvolutionJson } from './pkg/ergodis_wasm.js';

const ready = init();
let session;

self.onmessage = async ({ data }) => {
  try {
    await ready;
    if (data.op.startsWith('hardening-')) {
      const hardening = await import('./hardening-worker.js');
      const progress = value => self.postMessage({ id: data.id, progress: value });
      const result = data.op === 'hardening-run' ? await hardening.run(progress)
        : data.op === 'hardening-check' ? await hardening.check()
        : data.op === 'hardening-tamper' ? await hardening.tamper()
        : (() => { throw Error('Unknown hardening operation'); })();
      self.postMessage({ id: data.id, result }); return;
    }
    const started = performance.now();
    if (data.op === 'propose') {
      const proposed = JSON.parse(proposeEvolutionJson(data.request));
      self.postMessage({ id: data.id, result: { ...proposed, ms: performance.now() - started } });
      return;
    }
    let snapshot;
    if (data.op === 'create') {
      session?.free();
      session = new RecursiveSession(data.source, data.maxUpdates);
      snapshot = session.snapshotJson();
    } else {
      if (!session) throw Error('No recursive query is held');
      snapshot = session.replaceJson(data.request);
    }
    self.postMessage({ id: data.id, result: { snapshot: JSON.parse(snapshot), ms: performance.now() - started } });
  } catch (error) { self.postMessage({ id: data.id, error: String(error.message ?? error) }); }
};
