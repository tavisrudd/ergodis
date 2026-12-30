// Discover optional educational pages through navigation. Standalone packages
// and sites without a walkthrough keep their existing comparison presentation.
let walkthrough;
async function walkthroughRoute() {
  if (!walkthrough) walkthrough = fetch('/ergodis/api/nav').then(response => response.ok ? response.json() : null).then(nav => {
    const page = nav?.sections?.flatMap(section => section.pages || []).find(page => page.route === '/ergodis/demos/how-it-works');
    return page && /^\/(?!\/)[^?#]*$/.test(page.route) ? page.route : null;
  }).catch(() => null);
  return walkthrough;
}
export async function mountWalkthroughLinks(root) {
  const route = await walkthroughRoute();
  if (!route) return;
  const link = (parent, family, label, note) => {
    if (!parent || parent.querySelector(`[data-walkthrough="${family}"]`)) return;
    const paragraph = document.createElement('p'), anchor = document.createElement('a');
    paragraph.className = 'status'; anchor.dataset.walkthrough = family;
    anchor.href = `${route}#${family}/4`; anchor.textContent = label;
    paragraph.append(anchor, document.createTextNode(` ${note}`)); parent.append(paragraph);
  };
  for (const section of root.querySelectorAll('[data-comparison]')) {
    if (section.dataset.comparison === 'application-operations') link(section, 'repair', 'See how repair counts are computed →', 'The walkthrough uses a small model; this comparison pays construction, solving and witness extraction.');
    if (section.dataset.comparison === 'datalog-z3') link(section, 'rules', 'Inspect the affected-package computation →', 'This explains the affected-DAG family. Closure, same-generation and triangle rows compute different relations.');
  }
  for (const row of root.querySelectorAll('#fit-table tr')) {
    const cell = row.cells[0];
    if (cell?.textContent.includes('Cloud repair batching')) link(cell, 'repair', 'Inspect the repair kernel →', 'Prepared count throughput is a separate comparison.');
  }
}
