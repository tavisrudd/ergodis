// Readable text for a failing condition's counterexample, shared by the page
// and the module check.
const list = xs => xs.length ? xs.join(', ') : 'none';

// An element a + bω + cω² + dω³ of Z[ω], ω = e^(iπ/4), from its four
// coefficients as decimal strings.
export function omega(z) {
  const c = z.map(BigInt), names = ['', 'ω', 'ω²', 'ω³'];
  const terms = c.flatMap((v, i) => v === 0n ? [] : [`${v === 1n && i ? '' : v === -1n && i ? '−' : v < 0n ? `−${-v}` : v}${names[i]}`]);
  return terms.length ? terms.join(' + ').replaceAll('+ −', '− ') : '0';
}

// The explanation and, for a state, its listing, for a counterexample the
// module returned for request (the build readout's input).
export function counterexampleText(request, cx) {
  if (!request.transversal) {
    const [property, v] = Object.entries(request)[0];
    return {
      text: property === 'detection'
        ? `${v.error} errors on qubits ${list(cx.errors)} trigger no check and change the encoded state.`
        : `${v.error} errors on qubits ${list(cx.errors)} and the correction on qubits ${list(cx.corrections)} have the same syndrome, and the correction is no heavier. Together they apply a logical operator, so a decoder may return this correction and leave a logical error.${cx.errors.some(q => cx.corrections.includes(q)) ? ' A qubit in both cancels.' : ''}`,
      state: null,
    };
  }
  const lines = [`Stabilizer generators (${cx.qubits} qubits${request.transversal.logical ? ', the last ones reference qubits' : ''}):`, ...cx.stabilizers.map(s => `  ${s}`)];
  if (cx.flips.length) lines.push('', `The state superposes the stabilizer state with its image under ${cx.flips.join(', ')}, with amplitudes ${cx.amplitudes.map(omega).join(' and ')}, where ω = e^(iπ/4).`);
  return {
    text: 'On this state the condition has a positive value, so the gate does not act on the code as stated. The state is given by its stabilizer generators, with signs.',
    state: lines.join('\n'),
  };
}
