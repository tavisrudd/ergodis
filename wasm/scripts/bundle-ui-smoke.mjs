import { readFile } from "node:fs/promises";

export async function bundleUiScript() {
  const fixture = JSON.parse(await readFile(new URL("../tests/fixtures/bundles.json", import.meta.url), "utf8"));
  const stress = Number(process.env.ERGODIS_BROWSER_LOADING_STRESS ?? 0);
  if (!Number.isInteger(stress) || stress < 0 || stress > 1000) throw Error('Invalid loading stress count');
  if (stress) return `
    const { BundleClient } = await import('./bundle-client.js');
    const file = new Blob([new Uint8Array(${JSON.stringify(fixture.complete)})]);
    const client = new BundleClient(), failures = [];
    for (let index = 0; index < ${stress}; index++) {
      try { assert((await client.inspect(file)).manifest.records === 2, 'manifest'); }
      catch (error) { failures.push({ index, error: String(error) }); }
    }
    assert(!failures.length, 'worker loading stress: ' + JSON.stringify(failures));
    return true;
  `;
  return `
    const fixture = ${JSON.stringify(fixture)};
    const field = document.getElementById('bundle-file');
    const status = document.getElementById('bundle-status');
    const view = document.getElementById('bundle-view');
    const bundleOutput = () => JSON.parse(document.getElementById('bundle-output').textContent);
    assert(!document.querySelector('#campaign-create'), 'offline page has no campaign');
    const open = async (bytes, expected) => {
      const label = Object.entries(fixture).find(([, value]) => value === bytes)?.[0] ?? 'generated';
      const transfer = new DataTransfer();
      transfer.items.add(new File([new Uint8Array(bytes)], 'saved.bundle'));
      field.files = transfer.files;
      field.dispatchEvent(new Event('change', { bubbles: true }));
      await wait(() => !field.disabled && expected(status.textContent), 'bundle open ' + label);
    };
    await open(fixture.complete, (s) => s.includes('Bundle opened'));
    assert(bundleOutput().manifest.records === 2 && bundleOutput().manifest.blobs === 5, 'complete manifest');
    assert(Object.values(bundleOutput().missing).every((v) => v.length === 0), 'complete dependencies');
    const { BundleClient } = await import('./bundle-client.js');
    const bundleClient = new BundleClient(), completeFile = new Blob([new Uint8Array(fixture.complete)]);
    const specification = bundleOutput().specifications[0], requested = [specification.query.id, specification.model.id];
    const [queryBytes, modelBytes] = await bundleClient.contentMany(completeFile, requested);
    assert(new TextDecoder().decode(queryBytes) === new TextDecoder().decode(await bundleClient.content(completeFile, requested[0])) &&
      new TextDecoder().decode(modelBytes) === new TextDecoder().decode(await bundleClient.content(completeFile, requested[1])), 'multi-content Worker preserves requested order');
    await bundleClient.contentMany(completeFile, [requested[0], 'f'.repeat(64)]).then(() => { throw new Error('missing second content accepted'); },
      error => assert(error.message.includes('not included'), 'missing content failure is specific'));
    const workerPreflight = async idsJson => {
      const worker = new Worker(new URL('./bundle-worker.js', location.href), {type:'module'});
      try {
        return await new Promise((resolve, reject) => {
          const timer = setTimeout(() => reject(new Error('bundle Worker preflight timed out')), 5000);
          worker.onmessage = ({data}) => { clearTimeout(timer);resolve(data.error); };
          worker.onerror = event => { clearTimeout(timer);reject(new Error(event.message)); };
          worker.postMessage({file:new Blob(['unused']),operation:'content-many',idsJson,module:new ArrayBuffer(0)});
        });
      } finally { worker.terminate(); }
    };
    const invalidCount = await workerPreflight('[]');
    assert(invalidCount.includes('Bundle input validation:') && invalidCount.includes('Content identity count'), 'Worker rejects invalid count before engine initialization');
    const invalidId = await workerPreflight('["bad"]');
    assert(invalidId.includes('Bundle input validation:') && invalidId.includes('Content identity count'), 'Worker rejects malformed ID before engine initialization');
    const oversizedIds = await workerPreflight(' '.repeat(4097));
    assert(oversizedIds.includes('Bundle input validation:') && oversizedIds.includes('Content identity list'), 'Worker rejects oversized ID JSON before engine initialization');
    const child = bundleOutput().records.find((r) => r.kind === 'Fork');
    assert(child.fork_parent.run_id.endsWith('0001') && child.sequence === '0', 'exact lineage');
    assert(child.declared_mode === 'ProofGenerating', 'declared mode');
    assert(bundleOutput().mathematics === 'Not checked', 'no authority from inspection');
    await open(fixture.partial, (s) => s.includes('Bundle opened'));
    assert(bundleOutput().missing.parents.length === 1 && bundleOutput().missing.specs.length === 1, 'partial diagnostics');
    assert(bundleOutput().records[0].declared_mode === null, 'missing mode not invented');
    assert(document.getElementById('bundle-missing').textContent.includes('Absent parent'), 'absent parent visible');
    await open(fixture.corrupt, (s) => s.includes('rejected'));
    assert(view.hidden, 'corrupt bytes hide previous view');
    await open(fixture.corrupt_parent, (s) => s.includes('included parent record'));
    assert(view.hidden, 'corrupt included parent rejects');
    // Real File selection above covers the UI; this synthetic oversized Blob
    // also proves the client rejects before reading or constructing a Worker.
    const { MAX_BUNDLE_BYTES } = await import('./bundle-client.js');
    const client = new BundleClient();
    const active = client.inspect(new Blob([new Uint8Array(fixture.complete)]));
    await client.inspect(new Blob([])).then(() => { throw new Error('overlapping inspection accepted'); },
      (error) => assert(error.message.includes('already in progress'), 'single-flight bound'));
    assert((await active).manifest.records === 2, 'overlap rejection preserves first inspection');
    const file = new Blob(['small']);
    Object.defineProperty(file, 'size', { value: MAX_BUNDLE_BYTES + 1 });
    file.arrayBuffer = () => { throw new Error('must not read oversized file'); };
    const WorkerClass = window.Worker;
    window.Worker = class { constructor() { throw new Error('must not construct worker'); } };
    try {
      await new BundleClient().inspect(file).then(() => { throw new Error('oversize accepted'); },
        (error) => assert(error.message.includes('16 MiB'), 'pre-read file limit'));
    } finally { window.Worker = WorkerClass; }
    await open(new Uint8Array(MAX_BUNDLE_BYTES + 1), (s) => s.includes('16 MiB'));
    assert(view.hidden, 'oversize UI rejects');
    await open(fixture.complete, (s) => s.includes('Bundle opened'));
    assert(!view.hidden, 'recovery after rejection');
    field.focus();
    assert(document.activeElement === field, 'file input remains keyboard focusable');
    const actionStatus = document.getElementById('bundle-action-status');
    const actionOutput = () => JSON.parse(document.getElementById('bundle-action-output').textContent);
    const verifyButton = document.getElementById('bundle-verify');
    const forkButton = document.getElementById('bundle-fork');
    const clickAction = async (button, expected) => {
      assert(!button.disabled, 'action enabled');
      button.click();
      await wait(() => !field.disabled && expected(actionStatus.textContent), 'explicit offline action');
    };
    await open(fixture.supported, (s) => s.includes('Bundle opened'));
    assert(!verifyButton.disabled && !actionStatus.textContent, 'inspection grants no verification');
    await clickAction(verifyButton, (s) => s.startsWith('Verified selected snapshot'));
    assert(actionOutput().leaves === 1 && actionOutput().sequence === '7', 'supported checker result');
    assert(actionOutput().coverage.includes('No source interpretation'), 'precise coverage');
    const parentView = document.getElementById('bundle-output').textContent;
    const parentRecord = bundleOutput().records[0];
    document.getElementById('bundle-mode').value = 'Heuristic';
    document.getElementById('bundle-mode').dispatchEvent(new Event('change'));
    let downloaded;
    const makeUrl = URL.createObjectURL;
    const anchorClick = HTMLAnchorElement.prototype.click;
    URL.createObjectURL = (blob) => { downloaded = blob; return makeUrl(blob); };
    HTMLAnchorElement.prototype.click = function () { if (!this.download) return anchorClick.call(this); };
    let firstId;
    let secondId;
    try {
      await clickAction(forkButton, (s) => s.includes('Child bundle downloaded'));
      firstId = actionOutput().run_id;
      await clickAction(forkButton, (s) => s.includes('Child bundle downloaded'));
      secondId = actionOutput().run_id;
    } finally { URL.createObjectURL = makeUrl; HTMLAnchorElement.prototype.click = anchorClick; }
    assert(firstId !== secondId && /^.{14}7.{4}[89ab]/.test(secondId), 'fresh host UUIDv7 per fork');
    assert(document.getElementById('bundle-output').textContent === parentView, 'fork preserves viewed parent');
    assert(downloaded instanceof Blob, 'child bundle download');
    const childView = await new BundleClient().inspect(downloaded);
    const forked = childView.records.find((r) => r.run_id === secondId);
    assert(forked.fork_parent.record_id === parentRecord.record_id, 'exact parent boundary');
    assert(forked.declared_mode === 'Heuristic' && forked.spec_id !== parentRecord.spec_id, 'changed specification');
    assert(forked.evidence.length === 0 && childView.mathematics === 'Not checked', 'no inherited evidence authority');
    assert(childView.records.some((r) => r.record_id === parentRecord.record_id), 'parent retained in exported bundle');
    await open(fixture.unsupported, (s) => s.includes('Bundle opened'));
    assert(verifyButton.disabled && document.getElementById('bundle-support').textContent.includes('Unsupported'), 'unsupported control');
    const unknown = bundleOutput().records[0];
    assert((await new BundleClient().verify(new Blob([new Uint8Array(fixture.unsupported)]), unknown.record_id, unknown.evidence[0].id)).status === 'Unsupported', 'unsupported API gate');
    await open(fixture.missing_evidence, (s) => s.includes('Bundle opened'));
    assert(verifyButton.disabled && document.getElementById('bundle-support').textContent.includes('Missing'), 'missing evidence control');
    await open(fixture.invalid_evidence, (s) => s.includes('Bundle opened'));
    assert(!verifyButton.disabled, 'content-valid bad evidence remains inspectable');
    await clickAction(verifyButton, (s) => s.startsWith('Rejected:'));
    assert(actionOutput().status === 'Rejected', 'invalid mathematics rejected explicitly');
    await open(fixture.partial, (s) => s.includes('Bundle opened'));
    assert(forkButton.disabled, 'missing specification prevents fork');
    const exampleButton = document.getElementById('bundle-example');
    exampleButton.click();
    await wait(() => !exampleButton.disabled && !field.disabled && document.getElementById('bundle-title').textContent === 'Example run', 'one-click example');
    assert(document.getElementById('bundle-check-state').textContent === 'Not checked', 'example supplies no implicit authority');
    return true;
  `;
}
