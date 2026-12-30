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
  heading.className = 'subhead'; heading.textContent = 'The smallest fix of all';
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
  verdict.append(tag, `No fix deletes fewer than two of the company’s ${checked.fact_count.toLocaleString('en-US')} facts, if each deletion counts as one. This one keeps all ${checked.required_count.toLocaleString('en-US')} needed rights.`);
  element.replaceChildren(heading, edits, verdict);
  element.dataset.cost = String(checked.deletions.length);
}
