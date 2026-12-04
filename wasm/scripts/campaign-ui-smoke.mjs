import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import { bundleUiScript } from "./bundle-ui-smoke.mjs";

export async function campaignUiSmoke(webSocketUrl, origin) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  let sequence = 100;
  const pending = new Map();
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    const entry = pending.get(message.id);
    if (!entry) return;
    pending.delete(message.id);
    clearTimeout(entry.timer);
    if (message.error) entry.reject(new Error(JSON.stringify(message.error)));
    else entry.resolve(message.result);
  });
  function send(method, params = {}) {
    const id = sequence++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { pending.delete(id); reject(new Error(`UI smoke timed out: ${method}`)); }, 30_000);
      pending.set(id, { resolve, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  }
  async function evaluate(body, campaignReady = true) {
    const result = await send("Runtime.evaluate", { awaitPromise: true, returnByValue: true, expression: `(async () => {
      const get = (id) => document.getElementById('campaign-' + id);
      const wait = async (predicate, label) => {
        const deadline = performance.now() + 15000;
        while (!predicate()) {
          if (performance.now() > deadline) throw new Error(label + ': ' + [get('status')?.textContent, document.getElementById('bundle-status')?.textContent, document.getElementById('bundle-action-status')?.textContent].filter(Boolean).join(' / '));
          await new Promise((resolve) => setTimeout(resolve, 20));
        }
      };
      const assert = (value, message) => { if (!value) throw new Error(message); };
      const output = () => { try { return JSON.parse(get('output').textContent); } catch { return null; } };
      const click = async (id, expected) => {
        await wait(() => get(id) && !get(id).disabled, 'enabled ' + id);
        const before = get('output').textContent;
        get(id).click();
        await wait(() => get('output').textContent !== before && expected(output()), 'completed ' + id);
        return output();
      };
      ${campaignReady ? "await wait(() => get('create') && !get('create').disabled && /Ready/.test(get('status').textContent), 'worker ready');" : ""}
      ${body}
    })()` });
    if (result.exceptionDetails) throw new Error(`campaign UI: ${result.exceptionDetails.exception?.description ?? result.exceptionDetails.text}`);
    return result.result.value;
  }
  async function navigate(url) {
    await send("Page.enable");
    const navigation = await send("Page.navigate", { url });
    if (navigation.errorText) throw new Error(`campaign navigation failed: ${navigation.errorText}`);
    // A queued load event can belong to the previous document. Correlate the
    // committed main-frame loader before touching the new document's controls.
    const deadline = Date.now() + 15000;
    while (Date.now() < deadline) {
      const tree = await send('Page.getFrameTree');
      if (tree.frameTree.frame.id === navigation.frameId && tree.frameTree.frame.loaderId === navigation.loaderId) {
        const state = await send('Runtime.evaluate', { expression: '({url:location.href,ready:document.readyState})', returnByValue: true });
        if (state.result?.value?.url === url && state.result.value.ready === 'complete') return;
      }
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw new Error('campaign page load timed out');
  }
  const directory = path.join(os.homedir(), ".cache/ergodis/browser-control-review");
  await mkdir(directory, { recursive: true });
  async function capturePage(name) {
    const result = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true });
    await writeFile(path.join(directory, name), Buffer.from(result.data, "base64"));
  }
  try {
    if (process.env.ERGODIS_BROWSER_LOADING_ONLY === '1') {
      await navigate(`${origin}/bundle.html`);
      await evaluate(await bundleUiScript(), false);
      return;
    }
    await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    await navigate(`${origin}/campaign.html`);
    await evaluate(`
      const model = await import(new URL('shortcut-model.js', location.href).href);
      assert(get('create').getClientRects().length > 0 && !get('create').closest('details'), 'campaign controls are visible by default');
      const spec = JSON.parse(get('spec').value);
      assert(spec.problem.blocks.length === model.RACKS && spec.initial_candidate.parameters.coordinate === 3, 'default specification is the stripe');
      assert(get('coordinate').value === '3' && get('value').value === '0', 'form defaults match the specification');

      let response = await click('create', (r) => r?.kind === 'Campaign');
      assert(get('mode').disabled, 'mode must lock after creation');
      response = await click('check', (r) => r?.response?.transition?.outcome === 'Admitted');
      assert(response.response.transition.snapshot.spent_assignments <= model.PLANS, 'check stays within the stripe plans');
      response = await click('execute', (r) => r?.response?.transition?.outcome === 'Executed');
      const result = response.response.transition.snapshot.result;
      let optimum = Infinity;
      for (let plan = 0; plan < model.PLANS; plan += 1) {
        const choices = Array.from({ length: model.RACKS }, (_, rack) => model.LABELS[(plan >> (4 * rack)) & 15].values);
        if (model.replay(choices).repairs) optimum = Math.min(optimum, choices.flat().reduce((a, b) => a + b, 0));
      }
      assert(result.cost === 2 && result.cost === optimum, 'WASM agrees with independent enumeration of every read plan');
      assert(model.replay(result.local_labels).repairs, 'returned choices rebuild the lost block');
      assert(result.local_labels.every((values) => values[3] === 0), 'returned choices obey the admitted restriction');
      assert(get('prior-coverage').textContent === 'CompleteFiniteProblem', 'complete coverage shown');
      assert(get('cost').textContent === '2' && /block 0: /.test(get('choices').textContent), 'result rendered');
      const provenance = get('provenance').textContent;
      const generator = get('theorem-generator').value;
      get('theorem-generator').value = '<img src=x onerror=alert(1)>';
      await click('cancel', (r) => r?.response?.transition?.outcome === 'Cancelled');
      assert(get('provenance').textContent === provenance, 'draft provenance must not replace accepted origin');
      assert(get('provenance').querySelector('img') === null, 'provenance rendered as text');
      await click('execute', (r) => r?.response?.transition?.outcome === 'Paused');
      assert(get('prior-coverage').textContent === 'CompleteFiniteProblem', 'cancel preserves prior coverage');
      await click('resume', (r) => r?.response?.transition?.outcome === 'Resumed');
      let downloaded;
      const makeUrl = URL.createObjectURL;
      const anchorClick = HTMLAnchorElement.prototype.click;
      URL.createObjectURL = (blob) => { downloaded = blob; return makeUrl(blob); };
      HTMLAnchorElement.prototype.click = function () { if (!this.download) return anchorClick.call(this); };
      await click('checkpoint-export', (r) => r?.kind === 'Checkpoint');
      URL.createObjectURL = makeUrl;
      HTMLAnchorElement.prototype.click = anchorClick;
      assert(downloaded instanceof Blob, 'checkpoint export produces file bytes');
      const checkpoint = await downloaded.text();
      const exported = output().response.checkpoint;
      assert(checkpoint === exported, 'checkpoint bytes are opaque and unchanged');
      get('checkpoint-file').focus();
      assert(document.activeElement === get('checkpoint-file'), 'checkpoint import remains keyboard focusable');
      const importText = (text) => {
        const transfer = new DataTransfer();
        transfer.items.add(new File([text], 'campaign.checkpoint.json', { type: 'application/json' }));
        get('checkpoint-file').files = transfer.files;
        get('checkpoint-file').dispatchEvent(new Event('change', { bubbles: true }));
      };
      importText('{}');
      await wait(() => /failed|rejected|invalid/i.test(get('status').textContent), 'invalid import rejected');
      await click('execute', (r) => r?.response?.transition?.outcome === 'Executed');
      importText(checkpoint);
      await wait(() => output()?.kind === 'Campaign' && output()?.response?.revision === 0, 'checkpoint replay restored');
      assert(get('current-evidence').textContent === 'Admitted', 'restored evidence shown');
      assert(get('provenance').textContent === provenance, 'restored provenance comes from accepted checkpoint');
      get('theorem-generator').value = generator;
      get('coordinate').value = '2';
      await click('propose', (r) => r?.response?.transition?.outcome === 'Proposed');
      response = await click('check', (r) => r?.response?.transition?.outcome === 'Refuted');
      const refutation = response.response.transition.snapshot.refutation;
      const lost = refutation.choices.map((index) => model.LABELS[index].values);
      assert(model.replay(lost).repairs, 'counterexample is a valid repair');
      assert(lost[refutation.rejected_block][2] === 1, 'counterexample reads a global parity the restriction forbids');
      assert(/would lose/.test(get('choices').textContent), 'counterexample rendered');
      await click('execute', (r) => r?.response?.transition?.outcome === 'MissingAdmission');

      const playground = document.querySelector('.playground');
      playground.open = true;
      await wait(() => document.documentElement.dataset.worker === 'ready' && !document.getElementById('solve').disabled, 'composition playground ready');
      document.getElementById('solve').click();
      await wait(() => document.documentElement.dataset.smoke, 'composition playground result');
      assert(document.documentElement.dataset.smoke === 'passed', 'composition playground solves its example');
      return true;
    `);
    await capturePage("campaign-controls.png");
    await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    await evaluate(`assert(document.documentElement.scrollWidth <= window.innerWidth, 'campaign controls fit mobile'); return true;`, false);
    await capturePage("campaign-controls-mobile.png");
    await send("Emulation.clearDeviceMetricsOverride");
    await navigate(`${origin}/campaign.html?heuristic`);
    await evaluate(`
      get('mode').value = 'Heuristic';
      get('value').value = '1';
      await click('create', (r) => r?.kind === 'Campaign');
      const result = await click('execute', (r) => r?.response?.transition?.outcome === 'Executed');
      assert(get('current-evidence').textContent === 'Unchecked', 'heuristic evidence stays unchecked');
      assert(get('prior-coverage').textContent === 'RestrictedOnly', 'heuristic coverage stays restricted');
      assert(result.response.transition.snapshot.result.cost === null, 'restricted empty result');
      return true;
    `);
    const capture = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true });
    await writeFile(path.join(directory, "campaign-demo.png"), Buffer.from(capture.data, "base64"));
    await navigate(`${origin}/bundle.html`);
    await evaluate(await bundleUiScript(), false);
    if (Number(process.env.ERGODIS_BROWSER_LOADING_STRESS)) return;
    const bundleCapture = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true });
    await writeFile(path.join(directory, "saved-run-demo.png"), Buffer.from(bundleCapture.data, "base64"));
    await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    await evaluate(`
      assert(document.documentElement.scrollWidth <= window.innerWidth, 'saved-run page fits mobile width');
      assert(!document.getElementById('bundle-example').disabled && !document.getElementById('bundle-verify').disabled, 'mobile actions remain available');
      return true;
    `, false);
    const mobileCapture = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true });
    await writeFile(path.join(directory, "saved-run-mobile.png"), Buffer.from(mobileCapture.data, "base64"));
    await send("Emulation.clearDeviceMetricsOverride");
    // Start repository integration in a fresh document after UI fault injection
    // and mobile emulation, retaining the same origin and actual stored data.
    await navigate(`${origin}/bundle.html`);
  } finally {
    for (const entry of pending.values()) clearTimeout(entry.timer);
    socket.close();
  }
}
