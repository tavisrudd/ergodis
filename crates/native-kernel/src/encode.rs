//! Bounded x86-64 instruction bytes; no executable memory.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Source {
    Reg(u8),
    Base(u8, i32),
    Rip(i32),
    #[allow(
        dead_code,
        reason = "Embedded image constants use RIP-relative addressing."
    )]
    SplatBase(u8, i32),
    SplatRip(i32),
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Vector {
    Add,
    Sub,
    Xor,
    And,
    Ror,
    Shr,
    Shl,
    Ternary,
    Load,
    Store,
    Broadcast,
    Splat,
    Compare,
    #[allow(
        dead_code,
        reason = "Zero vectors use the same general constant operand path."
    )]
    Zero,
}
#[derive(Default)]
pub(crate) struct Bytes {
    pub data: [u8; 16],
    pub len: usize,
    pub displacement: Option<usize>,
}
impl Bytes {
    fn put<const N: usize>(&mut self, bytes: [u8; N]) -> Option<()> {
        *self.data.get_mut(self.len..)?.first_chunk_mut::<N>()? = bytes;
        self.len += N;
        Some(())
    }
    fn address(&mut self, reg: u8, source: Source, scale: i32) -> Option<()> {
        let (rm, mode, disp) = match source {
            Source::Reg(r) if r < 32 => (r, 3, None),
            Source::Base(r, d) | Source::SplatBase(r, d) if r < 16 => (
                r,
                if d == 0 && r & 7 != 5 {
                    0
                } else if d % scale == 0 && i8::try_from(d / scale).is_ok() {
                    1
                } else {
                    2
                },
                Some(d),
            ),
            Source::Rip(d) | Source::SplatRip(d) => (5, 0, Some(d)),
            _ => return None,
        };
        self.put([mode << 6 | (reg & 7) << 3 | (rm & 7)])?;
        if mode != 3 && rm & 7 == 4 {
            self.put([0x24])?;
        }
        match (mode, disp, source) {
            (1, Some(d), _) => self.put([(d / scale) as i8 as u8])?,
            (2, Some(d), _) | (_, Some(d), Source::Rip(_) | Source::SplatRip(_)) => {
                self.displacement = Some(self.len);
                self.put(d.to_le_bytes())?;
            }
            _ => {}
        }
        Some(())
    }
}
fn source_bits(source: Source) -> Option<(u8, u8)> {
    match source {
        Source::Reg(r) if r < 32 => Some((r >> 3 & 1, r >> 4)),
        Source::Base(r, _) | Source::SplatBase(r, _) if r < 16 => Some((r >> 3, 0)),
        Source::Rip(_) | Source::SplatRip(_) => Some((0, 0)),
        _ => None,
    }
}
pub(crate) fn vector(
    form: Vector,
    dst: u8,
    a: u8,
    source: Source,
    mask: Option<u8>,
    immediate: Option<u8>,
) -> Option<Bytes> {
    use Vector::*;
    let (opcode, map, mode, extension) = match form {
        Add => (0xfe, 1, 0, 0),
        Sub => (0xfa, 1, 0, 0),
        Xor | Zero => (0xef, 1, 0, 0),
        And => (0xdb, 1, 0, 0),
        Ror => (0x72, 1, 1, 0),
        Shr => (0x72, 1, 1, 2),
        Shl => (0x72, 1, 1, 6),
        Ternary => (0x25, 3, 0, 0),
        Load => (0x6f, 1, 2, 0),
        Store => (0x7f, 1, 2, 0),
        Broadcast => (0x7c, 2, 2, 0),
        Splat => (0x58, 2, 2, 0),
        Compare => (0x76, 1, 0, 0),
    };
    if dst >= 32
        || a >= 32
        || (matches!(form, Compare) && dst >= 8)
        || mask.is_some_and(|m| m == 0 || m > 7 || !matches!(form, Compare))
        || immediate.is_some() != matches!(form, Ror | Shr | Shl | Ternary)
        || (mode != 0 && a != 0)
    {
        return None;
    }
    let splat = matches!(source, Source::SplatBase(..) | Source::SplatRip(_));
    if (splat && !matches!(form, Add | Sub | Xor | And | Ternary | Compare | Splat))
        || (matches!(form, Splat) && !splat)
        || (matches!(form, Store) && matches!(source, Source::Reg(_)))
        || (matches!(form, Broadcast) && !matches!(source, Source::Reg(r) if r < 16))
        || (matches!(form, Zero) && !matches!(source, Source::Reg(r) if r == dst && a == dst))
    {
        return None;
    }
    let (b, x) = source_bits(source)?;
    let (reg, v) = if mode == 1 {
        (extension, dst)
    } else {
        (dst, if mode == 2 { 0 } else { a })
    };
    let mut out = Bytes::default();
    out.put([
        0x62,
        (!reg >> 3 & 1) << 7 | (!x & 1) << 6 | (!b & 1) << 5 | (!reg >> 4 & 1) << 4 | map,
        (!v & 15) << 3 | 5,
        if matches!(form, Zero) { 0 } else { 0x40 }
            | (!v >> 4 & 1) << 3
            | u8::from(splat && !matches!(form, Splat)) << 4
            | mask.unwrap_or(0),
        opcode,
    ])?;
    out.address(reg, source, if splat { 4 } else { 64 })?;
    if let Some(imm) = immediate {
        out.put([imm])?;
    }
    Some(out)
}
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(crate) enum Vex {
    #[allow(dead_code, reason = "Masks are stored directly in the result frame.")]
    MaskOr = 0x45,
    #[allow(dead_code, reason = "Masks are stored directly in the result frame.")]
    MaskToGpr = 0x93,
    #[allow(dead_code, reason = "Masks are stored directly in the result frame.")]
    MaskLoad = 0x90,
    MaskStore = 0x91,
    MaskTest = 0x98,
    #[allow(dead_code, reason = "Vectors use image or scratch loads.")]
    Zero = 0xef,
}
pub(crate) fn vex(form: Vex, reg: u8, a: u8, source: Source) -> Option<Bytes> {
    use Vex::*;
    if matches!(source, Source::SplatBase(..) | Source::SplatRip(_)) {
        return None;
    }
    let long = matches!(form, MaskOr);
    let pp = u8::from(matches!(form, Zero));
    if (matches!(form, MaskOr) && !(reg < 8 && a < 8 && matches!(source, Source::Reg(r) if r < 8)))
        || (matches!(form, MaskToGpr | MaskTest)
            && !(a == 0 && matches!(source, Source::Reg(r) if r < 8)))
        || (matches!(form, MaskTest) && reg >= 8)
        || (matches!(form, MaskLoad | MaskStore)
            && !(reg < 8 && a == 0 && !matches!(source, Source::Reg(_))))
        || (matches!(form, Zero) && !matches!(source, Source::Reg(r) if r == reg && a == reg))
    {
        return None;
    }
    let (b, x) = source_bits(source)?;
    if reg > 15 || a > 15 || x != 0 {
        return None;
    }
    let mut out = Bytes::default();
    let last = (!a & 15) << 3 | u8::from(long) << 2 | pp;
    if b == 0 {
        out.put([0xc5, (!reg >> 3 & 1) << 7 | last])?;
    } else {
        out.put([0xc4, (!reg >> 3 & 1) << 7 | 0x40 | (!b & 1) << 5 | 1, last])?;
    }
    out.put([form as u8])?;
    out.address(reg, source, 1)?;
    Some(out)
}
pub(crate) fn relative(bytes: &mut [u8], at: usize, end: usize, target: usize) -> Option<()> {
    if end < at.checked_add(4)? || end > bytes.len() {
        return None;
    }
    let value = i32::try_from(target as i128 - end as i128).ok()?;
    *bytes.get_mut(at..)?.first_chunk_mut::<4>()? = value.to_le_bytes();
    Some(())
}

/// ModRM.reg is the source for Store/Xor/Or/Compare, destination otherwise.
#[repr(u8)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scalar {
    Load = 0x8b,
    Store = 0x89,
    Lea = 0x8d,
    Xor = 0x31,
    Or = 0x09,
    Compare = 0x39,
    Bsf = 0xbc,
}
pub(crate) fn scalar(form: Scalar, wide: bool, reg: u8, source: Source) -> Option<Bytes> {
    if matches!(source, Source::SplatBase(..) | Source::SplatRip(_)) {
        return None;
    }
    let (b, x) = source_bits(source)?;
    if reg >= 16 || x != 0 || matches!(form, Scalar::Lea) && matches!(source, Source::Reg(_)) {
        return None;
    }
    let mut out = Bytes::default();
    let rex = 0x40 | u8::from(wide) << 3 | (reg >> 3) << 2 | b;
    if rex != 0x40 {
        out.put([rex])?;
    }
    if matches!(form, Scalar::Bsf) {
        out.put([0x0f])?;
    }
    out.put([form as u8])?;
    out.address(reg, source, 1)?;
    Some(out)
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Control {
    Push(u8),
    Pop(u8),
    #[allow(dead_code, reason = "Constants are read from the image.")]
    Immediate(u8, u32),
    Branch(Option<u8>),
    Return,
    ZeroUpper,
}
pub(crate) fn control(form: Control) -> Option<Bytes> {
    let mut out = Bytes::default();
    match form {
        Control::Push(r) | Control::Pop(r) | Control::Immediate(r, _) => {
            if r >= 16 {
                return None;
            }
            if r >= 8 {
                out.put([0x41])?;
            }
            let opcode = match form {
                Control::Push(_) => 0x50,
                Control::Pop(_) => 0x58,
                _ => 0xb8,
            };
            out.put([opcode | r & 7])?;
            if let Control::Immediate(_, value) = form {
                out.put(value.to_le_bytes())?;
            }
        }
        Control::Branch(condition) => {
            if let Some(cc) = condition {
                if cc >= 16 {
                    return None;
                }
                out.put([0x0f, 0x80 | cc])?;
            } else {
                out.put([0xe9])?;
            }
            out.put([0; 4])?;
        }
        Control::Return => out.put([0xc3])?,
        Control::ZeroUpper => out.put([0xc5, 0xf8, 0x77])?,
    }
    Some(out)
}
/// Read a 32-bit delta table indexed by a nonzero block's BSF result.
pub(crate) fn table_load(dst: u8, base: u8, index: u8) -> Option<Bytes> {
    if dst >= 16 || base >= 16 || index >= 16 || index == 4 {
        return None;
    }
    let mut out = Bytes::default();
    let rex = 0x40 | (dst >> 3) << 2 | (index >> 3) << 1 | base >> 3;
    if rex != 0x40 {
        out.put([rex])?;
    }
    out.put([
        0x8b,
        0x44 | (dst & 7) << 3,
        0x80 | (index & 7) << 3 | base & 7,
        0,
    ])?;
    Some(out)
}

#[cfg(test)]
mod tests;
