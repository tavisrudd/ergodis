import { readFile } from 'node:fs/promises';

export async function repositorySmoke(webSocketUrl, phase, origin) {
  const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/bundles.json', import.meta.url), 'utf8'));
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => { socket.addEventListener('open', resolve, { once: true }); socket.addEventListener('error', reject, { once: true }); });
  const expression = `(async () => {
    const fixture = ${JSON.stringify(fixture)};
    const { IndexedRepository } = await import(${JSON.stringify(origin + '/repository-client.js')});
    const { BundleClient } = await import(${JSON.stringify(origin + '/bundle-client.js')});
    const blob = new Blob([new Uint8Array(fixture.supported)]);
    const record = (await new BundleClient().inspect(blob)).records[0];
    const id = (n) => '01900000-0000-7000-8000-' + String(n).padStart(12, '0');
    const assert = (v, label) => { if (!v) throw new Error(label); };
    // Keep failures attributable when many disposable workers load the engine.
    const traceRepository = (Repository) => {
      for (const [owner, names] of [[Repository, ['open', 'create']], [Repository.prototype, ['snapshot', 'apply', 'publish', 'exportBundle']]]) {
        for (const name of names) {
          const original = owner[name];
          owner[name] = async function (...args) {
            try { return await original.apply(this, args); }
            catch (error) { throw new Error('repository ' + name + ': ' + error, { cause: error }); }
          };
        }
      }
    };
    traceRepository(IndexedRepository);
    const rejects = async (work, pattern) => {
      try { await work(); } catch (error) { assert(pattern.test(String(error)), 'wrong rejection: ' + error); return; }
      throw new Error('expected rejection ' + pattern);
    };
    const wait = async (predicate) => { const end = Date.now()+15000; while (!predicate()) { if (Date.now()>end) throw new Error('UI wait timed out: ' + ['status', 'action-status', 'library-status'].map(n => document.getElementById('bundle-' + n)?.textContent).join(' / ')); await new Promise(r => setTimeout(r, 20)); } };
    const create = { Create: { run: record.run_id, initial: record.record_id, limit: { logical: '20', physical: '30' } } };
    const name = 'ergodis-repository-contract';
    if (${JSON.stringify(phase)} === 'recover') {
      const repo = await IndexedRepository.open(name);
      const view = await repo.snapshot();
      assert(view.persistence === 'RestartPersistent' && view.runs.length === 1, 'restart recovered acknowledged head');
      assert(view.runs[0].charged.logical === '5' && view.runs[0].charged.physical === '8', 'restart retained reservations');
      assert(view.attempts.some(a => a.attempt.state === 'Interrupted'), 'restart retained interrupted owner');
      const retry = await repo.apply(id(1), create);
      assert(retry.receipt.replayed && retry.receipt.persistence === 'RestartPersistent', 'lost acknowledgement resolved by exact retry');
      await rejects(() => repo.apply(id(1), { Create: { ...create.Create, limit: { logical: '1', physical: '1' } } }), /reused/);
      assert((await repo.snapshot()).revision === view.revision, 'retry does not advance catalog');
      const library = await IndexedRepository.open();
      const saved = await library.snapshot();
      assert(saved.runs.length === 2, 'saved parent and fork survive process kill');
      const exported = await library.exportBundle();
      const inspected = await new BundleClient().inspect(exported);
      const child = inspected.records.find(r => r.kind === 'Fork');
      assert(child && child.fork_parent.record_id === record.record_id && child.evidence.length === 0, 'durable fork lineage/no inherited evidence');
      const checked = await new BundleClient().verify(exported, record.record_id, record.evidence[0].id);
      assert(checked.status === 'Verified', 'reopened run can be explicitly verified');
      assert(inspected.mathematics === 'Not checked', 'reopening did not verify');
      repo.close(); library.close();
      return { passed: true, phase: 'recover', saved: saved.runs.length };
    }
    await rejects(() => IndexedRepository.open(name), /missing|removed/);
    const repo = await IndexedRepository.create(name);
    await rejects(() => IndexedRepository.create(name), /already exists/);
    await rejects(() => repo.apply(id(1), create), /missing/);
    await repo.publish(blob);
    await repo.apply(id(1), create); // Deliberately discard receipt: no external success marker.
    const acquire = (n, revision, replace_owner = false) => ({ Acquire: {
      run: record.run_id, expected_revision: String(revision), spec: record.spec_id, attempt: id(n), replace_owner,
    } });
    // Another browsing context uses its own module, connection and Worker.
    const frame = document.createElement('iframe'); frame.src = 'bundle.html'; document.body.append(frame);
    await new Promise(resolve => frame.addEventListener('load', resolve, { once: true }));
    const otherModule = await frame.contentWindow.eval("import(new URL('repository-client.js', location.href).href)");
    traceRepository(otherModule.IndexedRepository);
    const other = await otherModule.IndexedRepository.open(name);
    const race = await Promise.allSettled([repo.apply(id(2), acquire(2, 0)), other.apply(id(3), acquire(3, 0))]);
    assert(race.filter(r => r.status === 'fulfilled').length === 1, 'two browsing contexts have one activation winner');
    const lease = race.find(r => r.status === 'fulfilled').value.receipt.reply.Acquired.lease;
    const reserve = { Reserve: { lease, expected_revision: '1', work: { logical: '5', physical: '8' } } };
    await repo.apply(id(4), reserve);
    await other.apply(id(5), acquire(5, 2, true));
    await rejects(() => repo.apply(id(6), { Reserve: { ...reserve.Reserve, expected_revision: '3' } }), /fence/);
    const before = await repo.snapshot();
    assert(before.runs[0].charged.logical === '5' && before.runs[0].charged.physical === '8', 'takeover does not refund');
    const annotate = { Annotate: { run: record.run_id, target: record.record_id, key: id(10), expected_version: null,
      value: { schema: 1, text: 'atomic note', author: 'test' } } };
    // Fault injection into real IDB transactions: abort after scheduling put;
    // separately inject quota failure. These are not a physical disk-full claim.
    const originalPut = IDBObjectStore.prototype.put;
    for (const fault of ['abort', 'quota']) {
      IDBObjectStore.prototype.put = function (...args) {
        if (fault === 'quota') throw new DOMException('injected storage quota failure', 'QuotaExceededError');
        const result = originalPut.apply(this, args); this.transaction.abort(); return result;
      };
      try { await rejects(() => repo.apply(id(10), annotate), /abort|quota/i); }
      finally { IDBObjectStore.prototype.put = originalPut; }
      assert((await repo.snapshot()).revision === before.revision, 'failed transaction did not publish receipt/effects');
    }
    const accepted = await repo.apply(id(10), annotate);
    assert(!accepted.receipt.replayed, 'aborted command left no success receipt');
    const descriptor = Object.getOwnPropertyDescriptor(window, 'indexedDB');
    Object.defineProperty(window, 'indexedDB', { configurable: true, get() { throw new DOMException('storage denied', 'SecurityError'); } });
    try { await rejects(() => IndexedRepository.open(name), /denied/); }
    finally { if (descriptor) Object.defineProperty(window, 'indexedDB', descriptor); else delete window.indexedDB; }
    const removed = await IndexedRepository.create('ergodis-eviction-test'); removed.close();
    await new Promise((resolve, reject) => { const r = indexedDB.deleteDatabase('ergodis-eviction-test'); r.onsuccess = resolve; r.onerror = () => reject(r.error); });
    await rejects(() => IndexedRepository.open('ergodis-eviction-test'), /missing|removed/);
    other.close(); frame.remove(); repo.close();
    // Actual demo controls: save, verify, save child, reload handled after kill.
    const g = n => document.getElementById('bundle-' + n);
    assert(g('library-create'), 'repository UI present');
    await wait(() => g('library-status').textContent.includes('No saved runs found'));
    assert(!g('example').disabled && g('library-picker').hidden, 'clear example-first empty state');
    g('example').click();
    await wait(() => !g('file').disabled && g('status').textContent.includes('Bundle opened'));
    assert(g('title').textContent === 'Example run', 'readable example name');
    assert(g('check-state').textContent === 'Not checked', 'example starts unchecked');
    assert(g('record-picker').hidden && !document.querySelector('.technical').open, 'technical choices stay out of the starting flow');
    const exampleBytes = new Uint8Array(await fetch('example.bundle').then(r => r.arrayBuffer()));
    assert(exampleBytes.length === fixture.supported.length && exampleBytes.every((b, i) => b === fixture.supported[i]), 'example reuses canonical synthetic fixture');
    g('save').click(); await wait(() => !g('file').disabled && g('action-status').textContent.includes('Run saved locally'));
    assert(!g('library-open').disabled, 'saved run can reopen');
    g('verify').click(); await wait(() => !g('file').disabled && g('action-status').textContent.startsWith('Verified'));
    assert(g('check-state').textContent === 'Snapshot checked', 'plain-language checked state');
    document.querySelector('.new-run').open = true;
    g('save-child').click(); await wait(() => !g('file').disabled && g('action-status').textContent.includes('Child saved locally'));
    assert(g('library-runs').options.length === 2, 'parent and child listed');
    g('library-open').click(); await wait(() => !g('library-open').disabled && g('status').textContent.includes('Bundle opened'));
    assert(g('action-status').textContent === '' && g('check-state').dataset.checked === 'false', 'reopen clears prior verification');
    return { passed: true, phase: 'prepare' };
  })()`;
  async function evaluate(expression, timeout = 60000) {
    return new Promise((resolve, reject) => {
      const listener = ({ data }) => {
        const m = JSON.parse(data);
        if (m.id === 101) { clearTimeout(timer); socket.removeEventListener('message', listener); resolve(m); }
      };
      const timer = setTimeout(() => { socket.removeEventListener('message', listener); reject(new Error(`repository ${phase} timed out`)); }, timeout);
      socket.addEventListener('message', listener);
      socket.send(JSON.stringify({ id: 101, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }));
    });
  }
  try {
    // A DevTools target URL may update before its document execution context.
    let ready = false;
    for (let i = 0; i < 100; i++) {
      const check = await evaluate('({ url: location.href, ready: document.readyState })', 5000);
      const state = check.result?.result?.value;
      if (state?.url === origin + '/bundle.html' && state.ready === 'complete') { ready = true; break; }
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    if (!ready) throw new Error('restarted bundle document did not become ready');
    const result = await evaluate(expression);
    if (!result.result?.result?.value?.passed) throw new Error(JSON.stringify(result.result?.exceptionDetails ?? result));
    console.log(`repository-smoke: ${phase} passed`);
  } finally { socket.close(); }
}
