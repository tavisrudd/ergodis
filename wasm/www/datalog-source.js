// Canonical prepared-source transport shared by producers and evidence consumers.
const encoder = new TextEncoder();
export const PREPARED_REQUEST = 'datalog-prepared-request.v1';
const LITTLE_ENDIAN = new Uint8Array(Uint32Array.of(1).buffer)[0] === 1;

/**
 * A prepared request: the tag, a zero byte, `max_rows`, then the canonical
 * encoding of the source (docs/datalog-certificates.md). Every integer is
 * little-endian; a word is a u32 and a byte a u8:
 *
 *   encoding := word domain, word relation_count, relation * relation_count,
 *               word rule_count, rule * rule_count, facts * relation_count
 *   relation := word name_len, the name's bytes, byte arity, byte input
 *   rule     := byte variables, byte body_len, atom (the head), atom * body_len
 *   atom     := word relation, byte slot_count, slot * slot_count
 *   slot     := byte 0, word constant | byte 1, word variable
 *   facts    := word count, word * (count * arity)
 *
 * Variables are numbered by first occurrence in body order, then head order,
 * and each relation's tuples must be strictly ascending, which is the only
 * form the module's decoder accepts.
 */
export function preparedRequest({ max_rows, domain, relations, rules, facts }) {
  const tag = encoder.encode(PREPARED_REQUEST);
  const names = relations.map(relation => encoder.encode(relation.name));
  const index = new Map(relations.map((relation, i) => [relation.name, i]));
  const resolved = rules.map((rule, r) => {
    const variables = new Map();
    const atom = (term, bind) => term.terms.map(t => {
      if ('constant' in t) return [0, t.constant];
      if (!variables.has(t.variable)) {
        if (!bind) throw Error(`Rule ${r}: head variable ${t.variable} is not bound by the body`);
        variables.set(t.variable, variables.size);
      }
      return [1, variables.get(t.variable)];
    });
    const body = rule.body.map(a => [index.get(a.relation), atom(a, true)]);
    const head = [index.get(rule.head.relation), atom(rule.head, false)];
    for (const [relation] of [head, ...body]) if (relation === undefined) throw Error(`Rule ${r} names an undeclared relation`);
    if (variables.size > 255 || body.length > 255) throw Error(`Rule ${r} is too large to encode`);
    return { variables: variables.size, atoms: [head, ...body] };
  });
  let size = tag.length + 1 + 4 + 8 + 4;
  names.forEach(name => { size += 4 + name.length + 2; });
  for (const rule of resolved) { size += 2; for (const [, slots] of rule.atoms) size += 5 + 5 * slots.length; }
  for (const column of facts) size += 4 + 4 * column.length;
  const bytes = new Uint8Array(size), view = new DataView(bytes.buffer);
  let at = 0;
  const byte = value => { bytes[at++] = value; };
  const word = value => { view.setUint32(at, value, true); at += 4; };
  bytes.set(tag, at); at += tag.length;
  byte(0); word(max_rows); word(domain); word(relations.length);
  relations.forEach((relation, i) => { word(names[i].length); bytes.set(names[i], at); at += names[i].length; byte(relation.arity); byte(relation.input ? 1 : 0); });
  word(resolved.length);
  for (const rule of resolved) {
    byte(rule.variables); byte(rule.atoms.length - 1);
    for (const [relation, slots] of rule.atoms) { word(relation); byte(slots.length); for (const [kind, value] of slots) { byte(kind); word(value); } }
  }
  relations.forEach((relation, r) => {
    const column = facts[r], arity = relation.arity;
    word(column.length / arity);
    for (let row = arity; row < column.length; row += arity) {
      let order = 0;
      for (let c = 0; c < arity && !order; c++) order = column[row + c] - column[row - arity + c];
      if (order <= 0) throw Error(`The ${relation.name} facts are not strictly ascending`);
    }
    if (LITTLE_ENDIAN) { bytes.set(new Uint8Array(column.buffer, column.byteOffset, column.byteLength), at); at += column.byteLength; }
    else for (const value of column) word(value);
  });
  if (at !== size) throw Error('Prepared request size mismatch');
  return bytes;
}

export const SOURCE_OFFSET = encoder.encode(PREPARED_REQUEST).length + 5;
