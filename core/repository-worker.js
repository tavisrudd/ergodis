import init, { RepositoryImage } from './pkg/ergodis_wasm.js';

const LIMIT = 16 * 1024 * 1024;
let started = false;
self.onmessage = async ({ data: request }) => {
  if (started) return;
  started = true;
  let image;
  try {
    if (request.operation !== 'create' && (!(request.image instanceof Blob) || request.image.size > LIMIT)) {
      throw new Error('Invalid repository image or 16 MiB limit exceeded');
    }
    if (request.operation === 'publish' && (!(request.bundle instanceof Blob) || request.bundle.size > LIMIT)) {
      throw new Error('Bundle exceeds the 16 MiB limit');
    }
    if (request.operation === 'apply' && (typeof request.request !== 'string' ||
        new TextEncoder().encode(request.request).length > 16384)) throw new Error('Command exceeds 16 KiB');
    await init({ module_or_path: request.module });
    image = request.operation === 'create' ? RepositoryImage.create(request.id)
      : new RepositoryImage(new Uint8Array(await request.image.arrayBuffer()));
    let receipt;
    switch (request.operation) {
      case 'create': break;
      case 'snapshot': self.postMessage({ value: JSON.parse(image.snapshot()) }); return;
      case 'export': {
        const bytes = image.exportBundle();
        self.postMessage({ value: bytes.buffer }, [bytes.buffer]); return;
      }
      case 'publish': image.publish(new Uint8Array(await request.bundle.arrayBuffer())); break;
      case 'apply': receipt = JSON.parse(image.apply(request.request)); break;
      default: throw new Error('Unknown repository operation');
    }
    const bytes = image.bytes();
    self.postMessage({ value: { bytes: bytes.buffer, snapshot: JSON.parse(image.snapshot()), receipt } }, [bytes.buffer]);
  } catch (error) { self.postMessage({ error: String(error) }); }
  finally { image?.free(); }
};
