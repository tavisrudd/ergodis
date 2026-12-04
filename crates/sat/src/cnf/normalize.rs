#[inline(always)]
fn clause_keys<const WIDTH: usize>(clause: &[i32; WIDTH]) -> [u64; WIDTH] {
    let key = |literal: i32| (u64::from(literal.unsigned_abs()) << 32) | u64::from(literal as u32);
    if WIDTH <= 4 {
        return clause.map(key);
    }
    let mut keys = [0; WIDTH];
    for i in 0..WIDTH {
        keys[i] = key(clause[i]);
    }
    keys
}

/// Clause normalization is the explicitly shared producer/checker trusted base.
#[inline(always)]
pub fn normalize_clause(literals: &mut [i32]) -> Option<&[i32]> {
    match literals.len() {
        0 | 1 => return Some(literals),
        2 => return normalize_short_clause(literals.first_chunk_mut::<2>().unwrap()),
        3 => return normalize_short_clause(literals.first_chunk_mut::<3>().unwrap()),
        4 => return normalize_short_clause(literals.first_chunk_mut::<4>().unwrap()),
        _ => (),
    }
    literals.sort_unstable_by_key(|literal| literal.unsigned_abs());
    let mut length = 0;
    for i in 0..literals.len() {
        let literal = literals[i];
        if length != 0 && literals[length - 1].unsigned_abs() == literal.unsigned_abs() {
            if literals[length - 1] != literal {
                return None;
            }
        } else {
            literals[length] = literal;
            length += 1;
        }
    }
    Some(&literals[..length])
}

#[inline(always)]
fn normalize_short_clause<const WIDTH: usize>(literals: &mut [i32; WIDTH]) -> Option<&[i32]> {
    let variables = literals.map(i32::unsigned_abs);
    if (WIDTH < 3 || variables[1] < variables[2]) && (WIDTH < 4 || variables[2] < variables[3]) {
        if variables[0] < variables[1] {
            return Some(literals);
        }
        if variables[WIDTH - 1] < variables[0] {
            let first = literals[0];
            for i in 0..WIDTH - 1 {
                literals[i] = literals[i + 1];
            }
            literals[WIDTH - 1] = first;
            return Some(literals);
        }
    }
    let mut keys = clause_keys(literals);
    let length = normalize_short_keys(&mut keys);
    for (literal, key) in literals.iter_mut().zip(keys) {
        *literal = key as u32 as i32;
    }
    length.map(|length| &literals[..length])
}

// Each ordered word keeps the variable above its original signed literal.
// Fixed selects compact the surviving words without indexed scratch stores.
#[inline(always)]
fn normalize_short_keys<const WIDTH: usize>(keys: &mut [u64; WIDTH]) -> Option<usize> {
    const { assert!(WIDTH <= 4) };
    if WIDTH <= 1 {
        return Some(WIDTH);
    }
    let network: &[(usize, usize)] = match WIDTH {
        2 => &[(0, 1)],
        3 => &[(0, 1), (1, 2), (0, 1)],
        _ => &[(0, 1), (2, 3), (0, 2), (1, 3), (1, 2)],
    };
    for &(left, right) in network {
        let a = keys[left];
        let b = keys[right];
        keys[left] = a.min(b);
        keys[right] = a.max(b);
    }
    let mut keep = [false; 3];
    let mut length = 1;
    let mut tautology = 0_u32;
    for i in 1..WIDTH {
        let different = keys[i] >> 32 != keys[i - 1] >> 32;
        keep[i - 1] = different;
        length += usize::from(different);
        tautology |= u32::from(!different) & ((keys[i] ^ keys[i - 1]) >> 31) as u32;
    }
    let b = keys[1];
    let c = if WIDTH >= 3 { keys[2] } else { b };
    let d = if WIDTH == 4 { keys[3] } else { c };
    keys[1] = if keep[0] {
        b
    } else if keep[1] {
        c
    } else {
        d
    };
    if WIDTH >= 3 {
        keys[2] = if keep[0] & keep[1] { c } else { d };
    }
    (tautology == 0).then_some(length)
}
