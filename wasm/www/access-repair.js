import { INPUTS, repairObligations, source } from './access-model.js';
import { DatalogClient, hex } from './datalog-client.js';

const SOURCE = '98169354ec07463a2b582b113bdff4c9697ba22bba9afc8360fb00132b1f203f';
const OBLIGATIONS = 'ffdcfe89eb98d736d5688feef70068e9ede00609623feb2dd0fa1107faa142e5';

/** Show a live independent check for the frozen organisation and obligations. */
export async function showMinimalRepair(org, element) {
  element.textContent = 'Checking the minimum over every original fact…';
  const obligations = repairObligations(org, SOURCE);
  const { target, allowed_categories: allowed } = obligations;
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(JSON.stringify(obligations)));
  if (hex(new Uint8Array(digest)) !== OBLIGATIONS) throw Error('The minimum-repair obligations differ from the frozen organisation');
  const policy = { relation: 6, forbidden: [], required: [] };
  for (let u = 0; u < org.users; u++) if ((org.categories[u] & allowed) === 0) policy.forbidden.push([u, target]);
  for (let i = 0; i < org.required.length; i += 2) policy.required.push([org.required[i], org.required[i + 1]]);
  const client = new DatalogClient();
  let checked;
  try { checked = await client.checkedRepair(source(org), policy); }
  finally { client.close(); }
  if (checked.schema !== 'datalog-checked-repair.v1' || checked.accepted !== true || hex(checked.source_id) !== SOURCE || checked.fact_count !== 66094 || checked.unit_cost !== 1 || checked.required_count !== policy.required.length || checked.lower_budgets !== 2 || checked.deletions.join(',') !== '64336,66080') throw Error('The full-universe minimum was not checked');
  const heading = document.createElement('h3');
  heading.className = 'subhead'; heading.textContent = 'Proved minimum over all original facts';
  const edits = document.createElement('ol'); edits.className = 'fix-edits';
  for (const id of checked.deletions) {
    let first = 1;
    for (const relation of INPUTS) {
      const column = org.relations[relation], end = first + column.length / 2;
      if (id >= first && id < end) {
        const at = 2 * (id - first), item = document.createElement('li'), minus = document.createElement('span'), code = document.createElement('code');
        minus.className = 'minus'; minus.setAttribute('aria-hidden', 'true'); minus.textContent = '−';
        code.textContent = `Delete fact ${id.toLocaleString('en-US')}: ${relation}(${org.names[column[at]]}, ${org.names[column[at + 1]]})`;
        item.append(minus, code); edits.append(item); break;
      }
      first = end;
    }
  }
  const verdict = document.createElement('p'); verdict.className = 'verdict-line';
  const tag = document.createElement('b'); tag.className = 'tag admitted'; tag.textContent = 'Accepted';
  verdict.append(tag, 'The independent checker accepted the complete support families, the reduction, both lower-cost refutations and the repaired access certificate. Under the frozen policy allowing operations or on-call accounts, no policy violator reaches the production database, and all 13,808 required rights are kept.');
  const claim = document.createElement('p'); claim.className = 'status';
  claim.textContent = 'With each deletion costing one, the minimum cost is two over all 66,094 original in_group, subgroup, role_of, user_role and grants facts of this frozen organisation. Zero- and one-deletion repairs are ruled out. This proves cost-two optimality only; it does not prove the least collateral loss, unequal-cost optimality or a result for another organisation. The policy and required rights are fixed obligations.';
  element.replaceChildren(heading, edits, verdict, claim);
  element.dataset.cost = String(checked.deletions.length);
}
