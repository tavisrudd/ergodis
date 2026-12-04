let started = false;
self.onmessage = async ({ data: request }) => {
  if (started) return;
  started = true;
  let stage = 'module loading';
  try {
    // Install the request handler before loading dependencies so module failures
    // use the same contextual error channel as validation and engine failures.
    const { MAX_BUNDLE_BYTES } = await import("./bundle-limits.js");
    stage = 'input validation';
    const { file } = request;
    if (!(file instanceof Blob) || file.size > MAX_BUNDLE_BYTES) throw new Error("Bundle exceeds the 16 MiB file limit");
    if (["capture", "capture-child"].includes(request.operation) && (typeof request.metadata !== "string" || new TextEncoder().encode(request.metadata).length > 65536)) throw new Error("Capture metadata capacity");
    if (request.operation === "capture-child" && (!(request.payloadBlob instanceof Blob) || request.payloadBlob.size > MAX_BUNDLE_BYTES)) throw new Error("Capture payload exceeds the 16 MiB file limit");
    if (request.operation === "capture-child" && (typeof request.parentRecord !== "string" || !/^[0-9a-f]{64}$/i.test(request.parentRecord))) throw new Error("Invalid parent boundary identity");
    if (request.operation === "content-many") {
      if (typeof request.idsJson !== "string" || new TextEncoder().encode(request.idsJson).byteLength > 4096) throw new Error("Content identity list exceeds 4096 bytes");
      const ids = JSON.parse(request.idsJson);
      if (!Array.isArray(ids) || ids.length < 1 || ids.length > 32 || ids.some(id => typeof id !== "string" || !/^[0-9a-f]{64}$/i.test(id))) throw new Error("Content identity count or value is invalid");
    }
    stage = 'engine module loading';
    const { default: init, inspectBundleJson, verifyBundleJson, forkBundle,
      captureRunBundle, captureChildRunBundle, readBundleContent,
      readBundleContents } = await import("./pkg/ergodis_wasm.js");
    stage = 'engine initialization';
    await init({ module_or_path: request.module });
    stage = 'bundle read';
    const bytes = new Uint8Array(await file.arrayBuffer());
    stage = request.operation;
    // wasm-bindgen copies this bounded slice once; Rust borrows blob payloads.
    switch (request.operation) {
      case "capture": {
        const bundle = captureRunBundle(request.metadata, bytes);
        self.postMessage({ view: bundle.buffer }, [bundle.buffer]);break;
      }
      case "capture-child": {
        stage = 'capture payload read';
        const payload = new Uint8Array(await request.payloadBlob.arrayBuffer());
        stage = 'child bundle construction';
        const bundle = captureChildRunBundle(bytes, request.parentRecord, request.metadata, payload);
        self.postMessage({ view: bundle.buffer }, [bundle.buffer]);break;
      }
      case "content": {
        const content = readBundleContent(bytes, request.id);
        self.postMessage({ view: content.buffer }, [content.buffer]);break;
      }
      case "content-many": {
        const content = readBundleContents(bytes, request.idsJson);
        self.postMessage({ view: content.buffer }, [content.buffer]);break;
      }
      case "inspect": self.postMessage({ view: JSON.parse(inspectBundleJson(bytes)) }); break;
      case "verify": self.postMessage({ view: JSON.parse(verifyBundleJson(bytes, request.record, request.evidence)) }); break;
      case "fork": {
        const child = forkBundle(bytes, request.parent, request.runId, request.spec, request.mode);
        self.postMessage({ view: child.buffer }, [child.buffer]);
        break;
      }
      default: throw new Error("Unknown offline action");
    }
  } catch (error) {
    self.postMessage({ error: `Bundle ${stage}: ${error}` });
  }
};
