import assert from 'node:assert/strict';
import test from 'node:test';

test('capture keeps the Start route and sends child capture with an explicit parent', async t => {
  const originalWorker = globalThis.Worker;
  const messages = [];
  globalThis.Worker = class {
    constructor() { this.terminated = false; }
    postMessage(message) {
      messages.push(message);
      queueMicrotask(() => this.onmessage({ data: { view: { ok: true } } }));
    }
    terminate() { this.terminated = true; }
  };
  t.after(() => {
    if (originalWorker === undefined) delete globalThis.Worker;
    else globalThis.Worker = originalWorker;
  });

  const wasm = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
  t.mock.method(globalThis, 'fetch', async () => new Response(wasm, {
    headers: { 'content-type': 'application/wasm' },
  }));
  const { BundleClient } = await import('../www/bundle-client.js');
  const segment = bytes => ({ format: 'test.segment', bytes: new TextEncoder().encode(bytes) });
  const modelBytes = new TextEncoder().encode('m');
  const capture = {
    runId: '019925d0-0000-7001-8000-000000000001', mode: 'Heuristic',
    model: { format: 'test.segment', bytes: modelBytes }, query: segment('q'), representation: segment('r'),
    semantics: segment('s'), sourceState: segment('x'),
  };
  const client = new BundleClient();

  const start = client.capture(capture);
  modelBytes[0] = 'z'.charCodeAt(0);
  assert.deepEqual(await start, { ok: true });
  assert.equal(messages[0].operation, 'capture');
  assert.equal(await messages[0].file.text(), 'mqrsx');
  assert.equal('parentRecord' in messages[0], false);

  const parentBundle = new Blob(['existing-bundle']);
  const parentRecord = 'a'.repeat(64);
  const childModelBytes = new TextEncoder().encode('n');
  const child = client.capture({ ...capture, model: { format: 'test.segment', bytes: childModelBytes }, parentBundle, parentRecord });
  childModelBytes[0] = 'z'.charCodeAt(0);
  assert.deepEqual(await child, { ok: true });
  assert.equal(messages[1].operation, 'capture-child');
  assert.equal(messages[1].file, parentBundle);
  assert.equal(messages[1].parentRecord, parentRecord);
  assert.equal(await messages[1].payloadBlob.text(), 'nqrsx');

  await assert.rejects(client.capture({ ...capture, parentBundle }), /both parent bundle and boundary/);
  await assert.rejects(client.capture({ ...capture, parentBundle, parentRecord: 'bad' }), /Invalid parent bundle or boundary/);
  assert.equal(messages.length, 2);
});

test('contentMany snapshots IDs and sends one ordered bounded request', async t => {
  const originalWorker = globalThis.Worker;
  const messages = [];
  globalThis.Worker = class {
    postMessage(message) {
      messages.push(message);
      const ids = JSON.parse(message.idsJson);
      const values = new Map([[`a`.repeat(64), new TextEncoder().encode('first')], [`b`.repeat(64), new TextEncoder().encode('second')]]);
      const length = 4 + ids.reduce((sum, id) => sum + 4 + values.get(id).length, 0);
      const packed = new ArrayBuffer(length), view = new DataView(packed);
      let offset = 0;
      view.setUint32(offset, ids.length, true);offset += 4;
      for (const id of ids) {
        const bytes = values.get(id);view.setUint32(offset, bytes.length, true);offset += 4;
        new Uint8Array(packed, offset, bytes.length).set(bytes);offset += bytes.length;
      }
      queueMicrotask(() => this.onmessage({ data: { view: packed } }));
    }
    terminate() {}
  };
  t.after(() => {
    if (originalWorker === undefined) delete globalThis.Worker;
    else globalThis.Worker = originalWorker;
  });
  const wasm = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
  t.mock.method(globalThis, 'fetch', async () => new Response(wasm, {headers:{'content-type':'application/wasm'}}));
  const { BundleClient } = await import('../www/bundle-client.js');
  const ids = [`b`.repeat(64), `a`.repeat(64)];
  const client = new BundleClient();
  const pending = client.contentMany(new Blob(['bundle']), ids);
  ids.reverse();
  const contents = await pending;
  assert.equal(messages.length, 1);
  assert.equal(messages[0].operation, 'content-many');
  assert.deepEqual(JSON.parse(messages[0].idsJson), [`b`.repeat(64), `a`.repeat(64)]);
  assert.deepEqual(contents.map(bytes => new TextDecoder().decode(bytes)), ['second', 'first']);
  assert.equal(contents[0].buffer, contents[1].buffer);
  await assert.rejects(client.contentMany(new Blob(['bundle']), []), /count or value/);
  await assert.rejects(client.contentMany(new Blob(['bundle']), Array(33).fill(`a`.repeat(64))), /count or value/);
  await assert.rejects(client.contentMany(new Blob(['bundle']), [`bad`]), /count or value/);
  assert.equal(messages.length, 1, 'invalid identity lists are rejected before Worker construction');
});

test('contentMany rejects malformed packed responses', async t => {
  const originalWorker = globalThis.Worker;
  let responseIndex = 0;
  globalThis.Worker = class {
    postMessage() {
      const packed = responseIndex++ === 0 ? new Uint8Array([1, 0, 0, 0, 0]).buffer : new ArrayBuffer((16 << 20) + 1);
      queueMicrotask(() => this.onmessage({ data: { view: packed } }));
    }
    terminate() {}
  };
  t.after(() => {
    if (originalWorker === undefined) delete globalThis.Worker;
    else globalThis.Worker = originalWorker;
  });
  const wasm = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
  t.mock.method(globalThis, 'fetch', async () => new Response(wasm, {headers:{'content-type':'application/wasm'}}));
  const { BundleClient } = await import('../www/bundle-client.js');
  await assert.rejects(new BundleClient().contentMany(new Blob(['bundle']), [`a`.repeat(64)]), /Truncated packed content length/);
  await assert.rejects(new BundleClient().contentMany(new Blob(['bundle']), [`a`.repeat(64)]), /exceeds the 16 MiB limit/);
});
