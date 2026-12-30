// The packages of the generated registry that a page offers by name.

/** Packages by how many others depend on them: `ranked(layer, n)` gives the
 * first `n` of a layer, and `popular` the best known of every library layer. */
export function ranking(registry, reverse) {
  const fanIn = id => reverse.offset[id + 1] - reverse.offset[id];
  const byFanIn = (a, b) => fanIn(b) - fanIn(a);
  const ranked = (layer, n) => {
    const ids = [];
    for (let id = registry.starts[layer]; id < registry.starts[layer] + registry.counts[layer]; id++) ids.push(id);
    return ids.sort(byFanIn).slice(0, n);
  };
  return {ranked, popular: [60, 400, 600, 600].flatMap((n, layer) => ranked(layer, n)).sort(byFanIn)};
}

/** Fill the search suggestions and the chips. `suggested` holds [id, kind] pairs. */
export function offerPackages({names, chips, popular, suggested, nameOf}) {
  names.innerHTML = popular.map(id => `<option value="${nameOf(id)}"></option>`).join('');
  chips.innerHTML = suggested.map(([id, kind]) => `<button type="button" class="chip" data-id="${id}">${nameOf(id)}<small>${kind}</small></button>`).join('');
}
