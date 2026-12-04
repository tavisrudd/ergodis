//! Unique page ownership and a consuming write-to-execute transition.
const PAGE: usize = 4096;
pub struct Supported(());
impl Supported {
    pub fn detect() -> Option<Self> {
        // SAFETY: sysconf takes no pointers and reads the process page size.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        (page == PAGE as i64
            && std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512vl"))
        .then_some(Self(()))
    }
}
struct Mapping {
    base: *mut u8,
    bytes: usize,
}
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: this is the unique live reservation; all borrowing views have ended.
        let rc = unsafe { libc::munmap(self.base.cast(), self.bytes) };
        debug_assert_eq!(rc, 0);
    }
}
impl Mapping {
    fn new(_: &Supported, bytes: usize, guarded: bool) -> Option<Self> {
        let offset = if guarded { PAGE } else { 0 };
        let len = bytes.checked_sub(2 * offset)?;
        if len == 0 || bytes > isize::MAX as usize || !bytes.is_multiple_of(PAGE) {
            return None;
        }
        #[cfg(test)]
        tests::mapping_call();
        // SAFETY: positive page-sized anonymous reservation, without borrowed storage.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return None;
        }
        let mapping = Self {
            base: base.cast(),
            bytes,
        };
        if mapping.base.is_null() {
            return None;
        }
        let access = libc::PROT_READ | libc::PROT_WRITE;
        #[cfg(test)]
        let access = tests::protection(mapping.base, access);
        // SAFETY: this aligned interior belongs to mapping; guards remain inaccessible.
        if unsafe { libc::mprotect(mapping.base.wrapping_add(offset).cast(), len, access) } != 0 {
            return None;
        }
        Some(mapping)
    }
}
struct Writable {
    mapping: Mapping,
}
struct Scratch {
    mapping: Mapping,
}
struct Executable {
    mapping: Mapping,
}
impl Writable {
    fn new(supported: &Supported, bytes: usize) -> Option<Self> {
        Some(Self {
            mapping: Mapping::new(supported, bytes, false)?,
        })
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: the unique borrow covers this entire initialized RW reservation.
        unsafe { std::slice::from_raw_parts_mut(self.mapping.base, self.mapping.bytes) }
    }
    fn protect(self) -> Option<Executable> {
        let access = libc::PROT_READ | libc::PROT_EXEC;
        #[cfg(test)]
        let access = tests::protection(self.mapping.base, access);
        // SAFETY: consuming self ends writable views; the unique full mapping becomes RX.
        if unsafe { libc::mprotect(self.mapping.base.cast(), self.mapping.bytes, access) } != 0 {
            return None;
        }
        Some(Executable {
            mapping: self.mapping,
        })
    }
}
impl Scratch {
    fn new(supported: &Supported, bytes: usize) -> Option<Self> {
        Some(Self {
            mapping: Mapping::new(supported, bytes, true)?,
        })
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: construction protects only this initialized interior RW, and the
        // unique borrow excludes both inaccessible guards and any other mutable view.
        unsafe {
            std::slice::from_raw_parts_mut(
                self.mapping.base.wrapping_add(PAGE),
                self.mapping.bytes - 2 * PAGE,
            )
        }
    }
}
pub struct Kernel {
    image: Executable,
    scratch: Scratch,
    deltas: [u32; 32],
}
pub fn compile<E>(
    supported: Supported,
    program: &crate::Program<'_>,
    mut debit: impl FnMut(u64) -> Result<(), E>,
) -> Result<Option<Kernel>, E> {
    debit(1)?;
    let Some(footprint) = program.footprint() else {
        return Ok(None);
    };
    if footprint.code_bytes > i32::MAX as usize || footprint.scratch_bytes > i32::MAX as usize {
        return Ok(None);
    }
    let Some(mut code) = Writable::new(&supported, footprint.code_bytes) else {
        return Ok(None);
    };
    let Some(scratch) = Scratch::new(&supported, footprint.scratch_bytes) else {
        return Ok(None);
    };
    let Some(used) = crate::allocate::emit(program, code.bytes_mut(), &mut debit)? else {
        return Ok(None);
    };
    if used == 0 || used > footprint.code_bytes {
        return Ok(None);
    }
    let Some(image) = code.protect() else {
        return Ok(None);
    };
    Ok(Some(Kernel {
        image,
        scratch,
        deltas: *program.deltas,
    }))
}
impl Kernel {
    pub fn scan(&mut self, start_block: u32, cohorts: u64) -> Option<crate::Scan> {
        let end =
            u64::from(start_block).checked_add(cohorts.checked_mul(crate::Scan::BLOCKS as u64)?)?;
        if end > 1_u64 << 32 {
            return None;
        }
        let mut scan = crate::Scan {
            next_block: u64::from(start_block),
            cohorts,
            masks: [0; crate::Scan::BLOCKS],
            padding: [0; 6 - crate::Scan::BLOCKS],
        };
        if cohorts == 0 {
            return Some(scan);
        }
        let gray = start_block ^ (start_block >> 1);
        let mut word = 0;
        for bit in 0..32 {
            word ^= self.deltas[bit] & 0_u32.wrapping_sub((gray >> bit) & 1);
        }
        let scratch = self.scratch.bytes_mut().as_mut_ptr();
        // SAFETY: the validated emitter alone creates this immutable RX image.
        // Its SysV entry preserves callee saves and accesses only this uniquely
        // borrowed guarded Scratch and aligned Scan. The checked range bounds all
        // BSF/table indices, and Supported checked OS vector state before compile.
        unsafe {
            let entry: unsafe extern "C" fn(*mut u8, *mut crate::Scan, u32) =
                std::mem::transmute(self.image.mapping.base);
            entry(scratch, &mut scan, word);
        }
        Some(scan)
    }
}
#[cfg(test)]
fn abi_preserved(kernel: &mut Kernel) -> bool {
    let mut scan = crate::Scan {
        next_block: 0,
        cohorts: 1,
        masks: [0; crate::Scan::BLOCKS],
        padding: [0; 6 - crate::Scan::BLOCKS],
    };
    let scratch = kernel.scratch.bytes_mut().as_mut_ptr();
    let result: usize;
    // SAFETY: the checked image, unique scratch and Scan satisfy the normal entry
    // contract. This test shim saves/restores the stack and all callee saves while
    // recording whether the generated entry preserved their sentinel values.
    unsafe {
        std::arch::asm!(include_str!("memory/abi.s"),
            inlateout("rax") kernel.image.mapping.base as usize => result,
            in("rdi") scratch, in("rsi") &mut scan, in("edx") 0_u32,
            clobber_abi("C"));
    }
    result == 1
}
#[cfg(test)]
fn fault(address: *mut u8) -> ! {
    // SAFETY: an intentional protected-page probe in an isolated subprocess;
    // the owner remains live, and the parent requires a hardware fault signal.
    unsafe {
        address.write_volatile(1);
    }
    panic!("protected access returned");
}
#[cfg(test)]
mod tests;
