//! Bounded vector emission with next-use registers and recycled spill slots.
use crate::{
    encode::{
        self, Bytes, Control as C, Scalar as S,
        Source::{Base, Reg, Rip, SplatRip},
        Vector as V, Vex,
    },
    Assertion, Op, Program, Step,
};
pub(crate) const STRIPS: usize = crate::Scan::BLOCKS;
pub(crate) const ENTRY: [u8; 4] = [0xf3, 0x0f, 0x1e, 0xfa];
const NONE: u32 = u32::MAX;
// Register groups of one ZMM per strip leave ZMM30 and ZMM31 for instruction temporaries.
const GROUPS: usize = 30 / STRIPS;
// Two or three strips: one strip measured slower, and k1..k3 hold the masks.
const _: () = assert!(GROUPS * STRIPS <= 30 && STRIPS >= 2 && STRIPS <= 3);
#[cfg(test)]
thread_local! {
    pub(crate) static EMBEDDED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    pub(crate) static TRIVIAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static SPILLS: std::cell::RefCell<Option<Vec<(u32, u32, u32)>>> = const { std::cell::RefCell::new(None) };
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Value {
    next: u32,
    register: u32,
    slot: u32,
}
const _: () = assert!(size_of::<Value>() == 12 && align_of::<Value>() == 4);
struct Allocation {
    values: Vec<Value>,
    // Flat [instruction position, next link] entries, linked per virtual value.
    uses: Vec<[u32; 2]>,
    owners: [u32; GROUPS],
    free: Vec<u32>,
    /// Assertion indices by value, each run right after the step producing its value.
    order: Vec<u32>,
    /// Assertions emitted so far, which offset each later step's position.
    checked: usize,
    slots: u32,
    #[cfg(test)]
    trivial: bool,
}
fn spill(slot: u32, strip: usize) -> crate::encode::Source {
    Base(7, ((slot as usize * STRIPS + strip) * 64) as i32)
}
impl Allocation {
    fn new<E>(
        program: &Program<'_>,
        debit: &mut impl FnMut(u64) -> Result<(), E>,
    ) -> Result<Option<Self>, E> {
        let mut values = Vec::new();
        let mut uses = Vec::new();
        let mut free = Vec::new();
        let mut order = Vec::new();
        if values.try_reserve_exact(program.steps.len()).is_err()
            || uses
                .try_reserve_exact(program.steps.len() * 3 + program.assertions.len())
                .is_err()
            || free.try_reserve_exact(program.steps.len()).is_err()
            || order.try_reserve_exact(program.assertions.len()).is_err()
        {
            return Ok(None);
        }
        order.extend(0..program.assertions.len() as u32);
        order.sort_unstable_by_key(|&j| (program.assertions[j as usize].value, j));
        let value = |j: usize| program.assertions[order[j] as usize].value;
        for _ in program.steps {
            debit(1)?;
            values.push(Value {
                next: NONE,
                register: NONE,
                slot: NONE,
            });
        }
        // Step s runs at position s plus the assertions before it, and the j-th
        // assertion by value at its value plus one plus j. Link uses from the
        // last position back.
        let mut link = |id: u32, position: usize| {
            let value = &mut values[id as usize];
            let index = uses.len() as u32;
            uses.push([position as u32, value.next]);
            value.next = index;
        };
        let mut j = program.assertions.len();
        for (s, step) in program.steps.iter().enumerate().rev() {
            while j > 0 && value(j - 1) as usize >= s {
                j -= 1;
                debit(1)?;
                link(value(j), s + 1 + j);
            }
            debit(1)?;
            for &id in step.inputs().iter().rev() {
                link(id, s + j);
            }
        }
        Ok(Some(Self {
            values,
            uses,
            free,
            order,
            checked: 0,
            owners: [NONE; GROUPS],
            slots: 0,
            #[cfg(test)]
            trivial: TRIVIAL.get(),
        }))
    }
    fn advance(&mut self, args: &[u32], position: usize) -> Option<()> {
        for &id in args {
            let value = self.values.get_mut(id as usize)?;
            while value.next != NONE {
                let &[at, next] = self.uses.get(value.next as usize)?;
                if at as usize > position {
                    break;
                }
                value.next = next;
            }
        }
        Some(())
    }
    fn source(&self, id: u32, strip: usize) -> Option<crate::encode::Source> {
        let value = self.values.get(id as usize)?;
        if value.register < GROUPS as u32 {
            Some(Reg((value.register as usize * STRIPS + strip) as u8))
        } else {
            #[cfg(test)]
            if self.trivial {
                return Some(spill(id, strip));
            }
            (value.slot < self.slots).then_some(spill(value.slot, strip))
        }
    }
    fn next_use(&self, id: u32) -> u32 {
        self.uses
            .get(self.values[id as usize].next as usize)
            .map_or(NONE, |u| u[0])
    }
    fn slot(&mut self) -> Option<u32> {
        let slot = self.free.pop().unwrap_or(self.slots);
        if slot as usize >= self.values.len() {
            return None;
        }
        self.slots = self.slots.max(slot + 1);
        Some(slot)
    }
    fn output<const EMBED: bool>(
        &mut self,
        id: usize,
        args: &[u32],
        code: &mut Code<'_, EMBED>,
    ) -> Option<u32> {
        #[cfg(test)]
        if self.trivial {
            return Some(0);
        }
        #[cfg(test)]
        let position = id as u32;
        if let Some(r) = args
            .iter()
            .map(|&id| self.values[id as usize])
            .find(|v| v.next == NONE && v.register != NONE)
            .map(|v| v.register)
        {
            return Some(r);
        }
        let register = if let Some(r) = self.owners.iter().position(|&v| v == NONE) {
            r
        } else {
            (0..GROUPS).max_by_key(|&r| self.next_use(self.owners[r]))?
        };
        let victim = self.owners[register];
        if victim != NONE && self.next_use(id as u32) > self.next_use(victim) {
            self.values[id].slot = self.slot()?;
            #[cfg(test)]
            tests::assignment(self.values[id].slot, id as u32, position);
            return Some(NONE);
        }
        let id = self.owners[register];
        if id != NONE {
            if self.values[id as usize].slot == NONE {
                let slot = self.slot()?;
                for strip in 0..STRIPS {
                    code.add(encode::vector(
                        V::Store,
                        (register * STRIPS + strip) as u8,
                        0,
                        spill(slot, strip),
                        None,
                        None,
                    ))?;
                }
                self.values[id as usize].slot = slot;
                #[cfg(test)]
                tests::assignment(slot, id, position);
            }
            self.values[id as usize].register = NONE;
        }
        self.owners[register] = NONE;
        Some(register as u32)
    }
    fn release(&mut self, args: &[u32]) {
        #[cfg(test)]
        if self.trivial {
            return;
        }
        for &id in args {
            let value = &mut self.values[id as usize];
            if value.next == NONE {
                if value.register != NONE {
                    self.owners[value.register as usize] = NONE;
                }
                if value.slot != NONE {
                    self.free.push(value.slot);
                }
                value.register = NONE;
                value.slot = NONE;
            }
        }
    }
    fn finish(&mut self, args: &[u32], id: usize, register: u32) {
        #[cfg(test)]
        if self.trivial {
            return;
        }
        self.release(args);
        if register != NONE {
            self.values[id].register = register;
            self.owners[register as usize] = id as u32;
        }
        self.release(&[id as u32]);
    }
}
#[derive(Clone, Copy)]
enum Operand {
    Source(crate::encode::Source),
    /// A broadcast image word.
    Literal(usize),
    /// A full-width image vector.
    Table(usize),
}
struct Code<'a, const EMBED: bool> {
    steps: &'a [Step],
    bytes: &'a mut [u8],
    at: usize,
    limit: usize,
    constants: usize,
    cohort: usize,
    phase: usize,
    high: usize,
    /// End of the latest early-exit branch; each rel32 holds the previous end until the tail.
    exits: usize,
}
impl<const EMBED: bool> Code<'_, EMBED> {
    const WORD_BYTES: usize = if EMBED { 4 } else { 64 };
    fn constant(&self, id: usize) -> usize {
        self.constants + 384 + Self::WORD_BYTES * id
    }
    fn add(&mut self, instruction: Option<Bytes>) -> Option<usize> {
        let bytes = instruction?;
        let end = self.at.checked_add(bytes.len)?;
        if end > self.limit {
            return None;
        }
        self.bytes
            .get_mut(self.at..end)?
            .copy_from_slice(&bytes.data[..bytes.len]);
        self.at = end;
        Some(end)
    }
    fn rip(&mut self, instruction: Option<Bytes>, target: usize) -> Option<()> {
        let instruction = instruction?;
        let at = self.at + instruction.displacement?;
        let end = self.add(Some(instruction))?;
        encode::relative(self.bytes, at, end, target)
    }
    fn branch(&mut self, cc: Option<u8>, target: Option<usize>) -> Option<usize> {
        let end = self.add(encode::control(C::Branch(cc)))?;
        if let Some(target) = target {
            encode::relative(self.bytes, end - 4, end, target)?;
        }
        Some(end)
    }
    fn literal(&mut self, target: usize, words: &[u32]) -> Option<()> {
        let end = target.checked_add(words.len().checked_mul(4)?)?;
        for (slot, word) in self
            .bytes
            .get_mut(target..end)?
            .chunks_exact_mut(4)
            .zip(words)
        {
            slot.copy_from_slice(&word.to_le_bytes());
        }
        self.high = self.high.max(end);
        Some(())
    }
    fn operand(&self, allocation: &Allocation, id: u32, strip: usize) -> Option<Operand> {
        if EMBED && self.steps.get(id as usize)?.op == Op::Constant {
            Some(Operand::Literal(self.constant(id as usize)))
        } else {
            Some(Operand::Source(allocation.source(id, strip)?))
        }
    }
    fn vector(
        &mut self,
        form: V,
        dst: u8,
        a: u8,
        source: Operand,
        mask: Option<u8>,
        imm: Option<u8>,
    ) -> Option<()> {
        match source {
            Operand::Source(source) => {
                self.add(encode::vector(form, dst, a, source, mask, imm))?;
                Some(())
            }
            Operand::Literal(target) => {
                self.rip(encode::vector(form, dst, a, SplatRip(0), mask, imm), target)
            }
            Operand::Table(target) => {
                self.rip(encode::vector(form, dst, a, Rip(0), mask, imm), target)
            }
        }
    }
    fn load(&mut self, dst: u8, source: Operand) -> Option<u8> {
        if !matches!(source, Operand::Source(Reg(r)) if r == dst) {
            self.vector(
                if matches!(source, Operand::Literal(_)) {
                    V::Splat
                } else {
                    V::Load
                },
                dst,
                0,
                source,
                None,
                None,
            )?;
        }
        Some(dst)
    }
    fn register(&mut self, source: Operand, temporary: u8) -> Option<u8> {
        if let Operand::Source(Reg(r)) = source {
            Some(r)
        } else {
            self.load(temporary, source)
        }
    }
    fn step(&mut self, id: usize, step: &Step, allocation: &mut Allocation) -> Option<()> {
        allocation.advance(step.inputs(), id + allocation.checked)?;
        let needed = allocation.values[id].next != NONE;
        #[cfg(test)]
        let needed = needed || allocation.trivial;
        if !needed {
            allocation.release(step.inputs());
            return Some(());
        }
        if EMBED && step.op == Op::Constant {
            self.literal(self.constant(id), &[step.args[0]])?;
            return Some(());
        }
        let group = allocation.output(id, step.inputs(), self)?;
        let store = (group == NONE).then_some(allocation.values[id].slot);
        #[cfg(test)]
        let store = if allocation.trivial {
            Some(id as u32)
        } else {
            store
        };
        let mut step = *step;
        if step.op == Op::Ternary && group != NONE {
            if let Some(i) = step
                .args
                .iter()
                .position(|&v| allocation.values[v as usize].register == group)
            {
                step.args.swap(0, i);
                let truth = step.immediate;
                step.immediate = (0..8).fold(0, |table, assignment| {
                    let mut bits = [assignment >> 2 & 1, assignment >> 1 & 1, assignment & 1];
                    bits.swap(0, i);
                    table | ((truth >> (bits[0] * 4 + bits[1] * 2 + bits[2]) & 1) << assignment)
                });
            }
        }
        let literal = self.constant(id);
        if step.op == Op::Constant {
            self.literal(literal, &[step.args[0]; 16])?;
        }
        for strip in 0..STRIPS {
            let dst = if group == NONE {
                30
            } else {
                (group as usize * STRIPS + strip) as u8
            };
            let temporary = if dst == 30 { 31 } else { 30 };
            let mut sources = [Operand::Source(Reg(0)); 3];
            for (slot, &id) in sources.iter_mut().zip(step.inputs()) {
                *slot = self.operand(allocation, id, strip)?;
            }
            let source = |i: usize| sources[i];
            match step.op {
                Op::Input => {
                    self.load(dst, Operand::Source(Base(0, 0)))?;
                    self.add(encode::vector(
                        V::Broadcast,
                        temporary,
                        0,
                        Reg([10, 11, 2][strip]),
                        None,
                        None,
                    ))?;
                    self.add(encode::vector(V::Xor, dst, dst, Reg(temporary), None, None))?;
                }
                Op::Constant => {
                    self.vector(V::Load, dst, 0, Operand::Table(literal), None, None)?
                }
                Op::RotateRight | Op::ShiftLeft | Op::ShiftRight => {
                    let op = match step.op {
                        Op::RotateRight => V::Ror,
                        Op::ShiftLeft => V::Shl,
                        _ => V::Shr,
                    };
                    let operand = match source(0) {
                        Operand::Literal(_) => {
                            Operand::Source(Reg(self.register(source(0), temporary)?))
                        }
                        other => other,
                    };
                    self.vector(op, dst, 0, operand, None, Some(step.immediate))?;
                }
                Op::Ternary => {
                    self.load(dst, source(0))?;
                    let a = self.register(source(1), temporary)?;
                    self.vector(V::Ternary, dst, a, source(2), None, Some(step.immediate))?;
                }
                _ => {
                    let a = self.register(source(0), 30)?;
                    let op = match step.op {
                        Op::Add => V::Add,
                        Op::Sub => V::Sub,
                        Op::Xor => V::Xor,
                        _ => V::And,
                    };
                    self.vector(op, dst, a, source(1), None, None)?;
                }
            }
            if let Some(slot) = store {
                self.add(encode::vector(
                    V::Store,
                    dst,
                    0,
                    spill(slot, strip),
                    None,
                    None,
                ))?;
            }
        }
        allocation.finish(step.inputs(), id, group);
        Some(())
    }
    fn assertion(
        &mut self,
        literal: usize,
        assertion: &Assertion,
        allocation: &Allocation,
    ) -> Option<()> {
        self.literal(literal, &[assertion.mask; 16][..if EMBED { 1 } else { 16 }])?;
        self.literal(
            literal + Self::WORD_BYTES,
            &[assertion.expected; 16][..if EMBED { 1 } else { 16 }],
        )?;
        let (mask, expected) = if EMBED {
            (
                Operand::Literal(literal),
                Operand::Literal(literal + Self::WORD_BYTES),
            )
        } else {
            (
                Operand::Table(literal),
                Operand::Table(literal + Self::WORD_BYTES),
            )
        };
        for strip in 0..STRIPS {
            let k = 1 + strip as u8;
            let mut value = self.register(self.operand(allocation, assertion.value, strip)?, 30)?;
            // A full mask is the identity, so the value is compared in place.
            if assertion.mask != u32::MAX {
                self.vector(V::And, 30, value, mask, None, None)?;
                value = 30;
            }
            self.vector(V::Compare, k, value, expected, Some(k), None)?;
        }
        Some(())
    }
    /// Run every assertion on step `id`'s value, each followed by an early exit
    /// while steps or assertions remain.
    fn checks<E>(
        &mut self,
        id: usize,
        program: &Program<'_>,
        allocation: &mut Allocation,
        debit: &mut impl FnMut(u64) -> Result<(), E>,
    ) -> Result<Option<()>, E> {
        while let Some(&j) = allocation.order.get(allocation.checked) {
            let assertion = &program.assertions[j as usize];
            if assertion.value as usize != id {
                break;
            }
            debit(1)?;
            let checked = (|| {
                allocation.advance(&[assertion.value], id + 1 + allocation.checked)?;
                let literal = self.constant(program.steps.len() + j as usize * 2);
                self.assertion(literal, assertion, allocation)?;
                allocation.release(&[assertion.value]);
                allocation.checked += 1;
                if id + 1 < program.steps.len() || allocation.checked < program.assertions.len() {
                    self.exit()?;
                }
                Some(())
            })();
            if checked.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }
    /// Leave the phase once every strip's mask is empty; the tail stores the zero masks.
    fn exit(&mut self) -> Option<()> {
        let (a, b) = match STRIPS {
            2 => (1, 2),
            _ => {
                self.add(encode::vex(Vex::MaskOr, 4, 1, Reg(2)))?;
                (4, 3)
            }
        };
        self.add(encode::vex(Vex::MaskTest, a, 0, Reg(b)))?;
        let end = self.branch(Some(4), None)?;
        let previous = u32::try_from(self.exits).ok()?;
        *self.bytes.get_mut(end - 4..end)?.first_chunk_mut::<4>()? = previous.to_le_bytes();
        self.exits = end;
        Some(())
    }
    fn head(&mut self, program: &Program<'_>) -> Option<()> {
        if self.limit < ENTRY.len() {
            return None;
        }
        for phase in 0..4 {
            self.literal(self.constants + phase * 64, &program.lanes[phase])?;
        }
        self.literal(self.constants + 256, program.deltas)?;
        self.bytes.get_mut(..4)?.copy_from_slice(&ENTRY);
        self.at = 4;
        for r in [12, 13] {
            self.add(encode::control(C::Push(r)))?;
        }
        self.add(encode::scalar(S::Load, true, 8, Base(6, 0)))?;
        self.add(encode::scalar(S::Load, true, 9, Base(6, 8)))?;
        self.add(encode::scalar(S::Load, false, 10, Reg(2)))?;
        self.add(encode::scalar(S::Xor, false, 0, Reg(0)))?;
        self.add(encode::scalar(S::Store, true, 0, Base(6, 8)))?;
        self.rip(
            encode::scalar(S::Lea, true, 12, Rip(0)),
            self.constants + 256,
        )?;
        self.cohort = self.at;
        for (offset, output, previous) in [(1, 11, 10), (2, 2, 11)].into_iter().take(STRIPS - 1) {
            self.add(encode::scalar(S::Lea, false, 1, Base(8, offset)))?;
            self.add(encode::scalar(S::Bsf, false, 1, Reg(1)))?;
            self.add(encode::table_load(0, 12, 1))?;
            self.add(encode::scalar(S::Load, false, output, Reg(previous)))?;
            self.add(encode::scalar(S::Xor, false, 0, Reg(output)))?;
        }
        self.rip(encode::scalar(S::Lea, true, 0, Rip(0)), self.constants)?;
        self.add(encode::scalar(S::Lea, true, 13, Base(6, 16)))?;
        self.phase = self.at;
        for mask in 1..=STRIPS as u8 {
            self.add(encode::vector(V::Compare, mask, 0, Reg(0), None, None))?;
        }
        Some(())
    }
    fn tail(&mut self) -> Option<usize> {
        while self.exits != 0 {
            let end = self.exits;
            let previous = self.bytes.get(end.checked_sub(4)?..end)?;
            self.exits = u32::from_le_bytes(previous.try_into().ok()?) as usize;
            encode::relative(self.bytes, end - 4, end, self.at)?;
        }
        for strip in 0..STRIPS {
            self.add(encode::vex(
                Vex::MaskStore,
                1 + strip as u8,
                0,
                Base(13, 8 * strip as i32),
            ))?;
        }
        self.add(encode::scalar(S::Lea, true, 0, Base(0, 64)))?;
        self.add(encode::scalar(S::Lea, true, 13, Base(13, 2)))?;
        self.add(encode::scalar(S::Compare, true, 12, Reg(0)))?;
        self.branch(Some(5), Some(self.phase))?;
        self.add(encode::scalar(S::Load, true, 0, Base(6, 16)))?;
        for strip in 1..STRIPS as i32 {
            self.add(encode::scalar(S::Load, true, 1, Base(6, 16 + 8 * strip)))?;
            self.add(encode::scalar(S::Or, true, 1, Reg(0)))?;
        }
        self.add(encode::scalar(S::Lea, true, 8, Base(8, STRIPS as i32)))?;
        self.add(encode::scalar(S::Store, true, 8, Base(6, 0)))?;
        self.add(encode::scalar(S::Load, true, 1, Base(6, 8)))?;
        self.add(encode::scalar(S::Lea, true, 1, Base(1, 1)))?;
        self.add(encode::scalar(S::Store, true, 1, Base(6, 8)))?;
        let hit = self.branch(Some(5), None)?;
        self.add(encode::scalar(S::Lea, true, 9, Base(9, -1)))?;
        self.add(encode::scalar(S::Xor, false, 0, Reg(0)))?;
        self.add(encode::scalar(S::Compare, true, 0, Reg(9)))?;
        let exhausted = self.branch(Some(4), None)?;
        self.add(encode::scalar(S::Bsf, false, 1, Reg(8)))?;
        self.add(encode::table_load(0, 12, 1))?;
        self.add(encode::scalar(
            S::Load,
            false,
            10,
            Reg([10, 11, 2][STRIPS - 1]),
        ))?;
        self.add(encode::scalar(S::Xor, false, 0, Reg(10)))?;
        self.branch(None, Some(self.cohort))?;
        for at in [hit, exhausted] {
            encode::relative(self.bytes, at - 4, at, self.at)?;
        }
        self.add(encode::control(C::ZeroUpper))?;
        for r in [13, 12] {
            self.add(encode::control(C::Pop(r)))?;
        }
        self.add(encode::control(C::Return))?;
        Some(self.at.max(self.high))
    }
}
pub(crate) fn emit<E>(
    program: &Program<'_>,
    bytes: &mut [u8],
    debit: &mut impl FnMut(u64) -> Result<(), E>,
) -> Result<Option<usize>, E> {
    #[cfg(test)]
    if !EMBEDDED.get() {
        return emit_with::<false, E>(program, bytes, debit);
    }
    emit_with::<true, E>(program, bytes, debit)
}
fn emit_with<const EMBED: bool, E>(
    program: &Program<'_>,
    bytes: &mut [u8],
    debit: &mut impl FnMut(u64) -> Result<(), E>,
) -> Result<Option<usize>, E> {
    let payload =
        384 + (program.steps.len() + program.assertions.len() * 2) * Code::<EMBED>::WORD_BYTES;
    let Some(constants) = bytes.len().checked_sub(payload).map(|n| n & !63) else {
        return Ok(None);
    };
    let Some(mut allocation) = Allocation::new(program, debit)? else {
        return Ok(None);
    };
    let mut code = Code::<EMBED> {
        steps: program.steps,
        bytes,
        at: 0,
        limit: constants,
        constants,
        cohort: 0,
        phase: 0,
        high: 0,
        exits: 0,
    };
    if code.head(program).is_none() {
        return Ok(None);
    }
    for (id, step) in program.steps.iter().enumerate() {
        debit(1)?;
        if code.step(id, step, &mut allocation).is_none()
            || code.checks(id, program, &mut allocation, debit)?.is_none()
        {
            return Ok(None);
        }
    }
    Ok(code.tail())
}
#[cfg(test)]
mod tests;
