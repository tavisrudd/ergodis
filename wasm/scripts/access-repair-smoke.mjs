/** Shared DOM contract for every presentation of the checked access repair. */
export function assertAccessRepair(document, refused = false) {
  const require = (condition, message) => { if (!condition) throw Error(message); };
  const panel = document.getElementById('minimal-repair');
  require(panel, 'Missing checked repair result');
  const limits = document.querySelector('.limit, .limits')?.textContent ?? '';
  require(limits.includes('before it can establish a minimum') && limits.includes('A refused check establishes no minimum'), 'Repair limits must depend on acceptance');
  if (refused) {
    require(panel.textContent.includes('Could not run: Access repair smoke refusal'), 'Repair refusal did not reach the page');
    require(!panel.querySelector('.admitted') && !panel.dataset.cost, 'Refused repair retained acceptance');
    // Scan the entire rendered page, including static limits and other panels.
    const page = document.body.innerText;
    require(!/the separate checked minimum covers all|(?:it|this) proves cost-two optimality|proved minimum over all original facts|the minimum cost is two|zero- and one-deletion repairs are ruled out/i.test(page), 'Refused page still claims a full-universe optimum');
    return;
  }
  require(panel.dataset.cost === '2', 'Repair cost must be two');
  const labels = [...panel.querySelectorAll('.fix-edits code')].map(node => node.textContent.trim());
  const expected = [
    'Delete fact 64,336: subgroup(contractors-acme, db-migration-2025)',
    'Delete fact 66,080: grants(platform-admin, Production database)',
  ];
  require(labels.length === expected.length && labels.every((label, i) => label === expected[i]), 'Repair fact IDs or named tuples differ');
  require(panel.querySelector('.verdict-line .tag.admitted')?.textContent === 'Accepted', 'Repair certificate acceptance missing');
  const verdict = panel.querySelector('.verdict-line')?.textContent ?? '';
  for (const statement of ['independent checker accepted the complete support families', 'the reduction, both lower-cost refutations and the repaired access certificate', 'no policy violator reaches the production database', 'all 13,808 required rights are kept']) require(verdict.includes(statement), `Repair check omitted: ${statement}`);
  const claim = panel.querySelector('.status')?.textContent ?? '';
  for (const statement of ['With each deletion costing one', 'the minimum cost is two over all 66,094 original in_group, subgroup, role_of, user_role and grants facts of this frozen organisation', 'Zero- and one-deletion repairs are ruled out', 'cost-two optimality only', 'does not prove the least collateral loss, unequal-cost optimality or a result for another organisation', 'policy and required rights are fixed obligations']) require(claim.includes(statement), `Repair claim omitted: ${statement}`);
}

/** Mutation controls run against the actual page DOM and restore it afterwards. */
export function accessRepairControls(document, refused = false) {
  const mustReject = (element, mutate, label) => {
    const saved = element.cloneNode(true), parent = element.parentNode, next = element.nextSibling;
    try {
      mutate(element);
      let rejected = false;
      try { assertAccessRepair(document, refused); } catch { rejected = true; }
      if (!rejected) throw Error(`Repair assertion accepted ${label}`);
    } finally { element.remove(); parent.insertBefore(saved, next); }
  };
  if (refused) {
    mustReject(document.querySelector('.limit, .limits'), limits => { limits.append(' It proves cost-two optimality only.'); }, 'an unconditional optimum in the refused page limit note');
  } else {
    mustReject(document.getElementById('minimal-repair'), panel => {
      for (const code of panel.querySelectorAll('.fix-edits code')) code.textContent = 'Delete fact 1: in_group(wrong, wrong)';
    }, 'wrong fact labels');
    mustReject(document.getElementById('minimal-repair'), panel => panel.remove(), 'a missing repair result');
  }
}

export const accessRepairChecks = (refused = false) => `(() => {
  ${assertAccessRepair.toString()}
  ${accessRepairControls.toString()}
  assertAccessRepair(document, ${refused});
  accessRepairControls(document, ${refused});
  return true;
})()`;

/** Refuse the repair operation on a fresh page, leaving audit and Evolve live. */
export async function refusedAccessRepair(send, url) {
  const injection = await send('Page.addScriptToEvaluateOnNewDocument', { source: `
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function(message, ...args) {
      if (message.op !== 'checked-repair') return post.call(this, message, ...args);
      queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', { data: { id: message.id, error: 'Access repair smoke refusal' } })));
    };
  ` });
  try {
    await send('Page.navigate', { url });
    let refused = false;
    for (let attempt = 0; attempt < 400 && !refused; attempt++) {
      const state = await send('Runtime.evaluate', { returnByValue: true, expression: `location.href === ${JSON.stringify(url)} && document.getElementById('minimal-repair')?.textContent.includes('Could not run: Access repair smoke refusal')` });
      refused = state.result?.value === true;
      if (!refused) await new Promise(resolve => setTimeout(resolve, 50));
    }
    if (!refused) throw Error(`${url}: forced repair refusal did not finish`);
    const result = await send('Runtime.evaluate', { returnByValue: true, expression: accessRepairChecks(true) });
    if (result.exceptionDetails) throw Error(`${url}: ${result.exceptionDetails.exception?.description ?? result.exceptionDetails.text}`);
    console.log(`access-repair-smoke: ${url} refusal withholds the optimum across the whole page; stale limit claim rejected`);
  } finally { await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: injection.identifier }); }
}
