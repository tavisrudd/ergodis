//! Bounded watching of a word that another thread will write.
//!
//! A pool thread that waits for a phase to open, or the calling thread waiting
//! for the workers of a phase to leave it, first watches the word for a bounded
//! time and blocks only after that. How it watches is chosen once, from what
//! the processor offers:
//!
//! - `MONITORX` and `MWAITX` (AMD): the thread rests in a shallow idle state
//!   until the watched cache line is written or a timer counted in
//!   time-stamp-counter ticks runs out;
//! - `UMONITOR` and `UMWAIT` (WAITPKG): the same, up to a time-stamp-counter
//!   deadline;
//! - otherwise a loop of the processor's spin hint (`PAUSE` on x86).
//!
//! Waking a thread blocked in the kernel can cost the exit of a deep idle
//! state, hundreds of microseconds on some cores, while a watch costs a
//! shallow one. The bound keeps an idle thread from holding a core: once it
//! passes, the caller blocks.
//!
//! A WebAssembly build with threads would use the spin hint for a bounded
//! time before `Atomics.wait`; the browser build has no threads, and this
//! module is compiled only with the `parallel` feature it never enables.

use std::sync::OnceLock;

/// How long a thread watches before it blocks. A worker that runs out of jobs
/// waits for the rest of its phase and the gap before the next; on a host
/// whose cores differ in speed that is often a millisecond or more, and a
/// shorter watch blocks the fast cores just before they are needed again.
const WATCH_MICROS: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Do not watch: block at once. Tests use it to reach the blocking path
    /// on every wait.
    #[cfg(test)]
    Block,
    /// Spin on the processor's spin hint.
    Spin,
    /// `MONITORX` and `MWAITX`.
    #[cfg(target_arch = "x86_64")]
    Mwaitx,
    /// `UMONITOR` and `UMWAIT`.
    #[cfg(target_arch = "x86_64")]
    Umwait,
}

/// A watch method and its bound in clock ticks, chosen once per pool.
#[derive(Clone, Copy, Debug)]
pub(super) struct Watch {
    kind: Kind,
    ticks: u64,
}

impl Watch {
    /// The best watch this processor offers, with the default bound. The
    /// processor is examined and the clock calibrated once per process.
    pub(super) fn detect() -> Self {
        static DETECTED: OnceLock<Watch> = OnceLock::new();
        *DETECTED.get_or_init(|| Watch {
            kind: best_kind(),
            ticks: WATCH_MICROS.saturating_mul(ticks_per_micro()),
        })
    }

    /// A watch of the given kind and bound, for tests.
    #[cfg(test)]
    pub(super) fn with(kind: Kind, micros: u64) -> Self {
        Watch {
            kind,
            ticks: micros.saturating_mul(ticks_per_micro()),
        }
    }

    #[cfg(test)]
    pub(super) fn kind(self) -> Kind {
        self.kind
    }

    /// Watch the cache line holding `line` until `ready` holds or the bound
    /// passes. Returns whether `ready` held; on `false` the caller blocks.
    #[inline]
    pub(super) fn wait<T>(self, line: &T, ready: impl FnMut() -> bool) -> bool {
        // Only the x86 monitors arm an address; the spin hint watches none.
        #[cfg(not(target_arch = "x86_64"))]
        let _ = line;
        match self.kind {
            #[cfg(test)]
            Kind::Block => false,
            Kind::Spin => spin(self.ticks, ready),
            // SAFETY: `best_kind` chose this kind only after CPUID reported
            // MONITORX, and `Watch` values are built from it alone (or by tests
            // that check the same report first).
            #[cfg(target_arch = "x86_64")]
            Kind::Mwaitx => unsafe { mwaitx(line, self.ticks, ready) },
            // SAFETY: as above, for WAITPKG.
            #[cfg(target_arch = "x86_64")]
            Kind::Umwait => unsafe { umwait(line, self.ticks, ready) },
        }
    }
}

/// The best watch on this processor.
#[cfg(target_arch = "x86_64")]
pub(super) fn best_kind() -> Kind {
    if has_monitorx() {
        Kind::Mwaitx
    } else if has_waitpkg() {
        Kind::Umwait
    } else {
        Kind::Spin
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub(super) fn best_kind() -> Kind {
    Kind::Spin
}

/// CPUID Fn8000_0001 ECX bit 29: `MONITORX` and `MWAITX`.
#[cfg(target_arch = "x86_64")]
pub(super) fn has_monitorx() -> bool {
    use std::arch::x86_64::__cpuid;
    __cpuid(0x8000_0000).eax >= 0x8000_0001 && __cpuid(0x8000_0001).ecx & (1 << 29) != 0
}

/// CPUID leaf 7 subleaf 0 ECX bit 5: `UMONITOR`, `UMWAIT` and `TPAUSE`.
#[cfg(target_arch = "x86_64")]
pub(super) fn has_waitpkg() -> bool {
    use std::arch::x86_64::{__cpuid, __cpuid_count};
    __cpuid(0).eax >= 7 && __cpuid_count(7, 0).ecx & (1 << 5) != 0
}

/// The clock the bound is counted in: the time-stamp counter on x86-64,
/// nanoseconds since the first reading elsewhere.
#[cfg(target_arch = "x86_64")]
#[inline]
fn now() -> u64 {
    // SAFETY: RDTSC exists on every x86-64 processor and only reads the
    // counter.
    unsafe { std::arch::x86_64::_rdtsc() }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
fn now() -> u64 {
    static ORIGIN: OnceLock<std::time::Instant> = OnceLock::new();
    ORIGIN
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos() as u64
}

/// Clock ticks per microsecond, taking the minimum of three ~20 us samples
/// against the monotonic clock so a preemption spike cannot inflate the spin
/// budget, and clamping to a 10 GHz ceiling.
#[cfg(target_arch = "x86_64")]
fn ticks_per_micro() -> u64 {
    let mut best = u64::MAX;
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let first = now();
        let (elapsed, last) = loop {
            let elapsed = start.elapsed();
            let last = now();
            if elapsed.as_nanos() >= 20_000 {
                break (elapsed.as_nanos() as u64, last);
            }
            std::hint::spin_loop();
        };
        let sample = last.wrapping_sub(first).saturating_mul(1_000) / elapsed;
        best = best.min(sample);
    }
    best.clamp(1, 10_000)
}

#[cfg(not(target_arch = "x86_64"))]
fn ticks_per_micro() -> u64 {
    1_000
}

/// Spin until `ready` holds or `ticks` pass.
#[inline]
fn spin(ticks: u64, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = now().saturating_add(ticks);
    loop {
        for _ in 0..32 {
            if ready() {
                return true;
            }
            std::hint::spin_loop();
        }
        if now() >= deadline {
            return ready();
        }
    }
}

/// Rest on `MWAITX` until the line holding `line` is written, `ready` holds,
/// or `ticks` pass.
///
/// # Safety
///
/// The processor must report `MONITORX` (CPUID Fn8000_0001 ECX bit 29).
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn mwaitx<T>(line: &T, ticks: u64, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = now().saturating_add(ticks);
    loop {
        // SAFETY: the caller guarantees MONITORX, which may run at any
        // privilege level. It arms the monitor on the line of `line`, a live
        // reference, and reads and writes no memory.
        unsafe {
            std::arch::asm!(
                "monitorx",
                in("rax") std::ptr::from_ref(line),
                in("ecx") 0u32,
                in("edx") 0u32,
                options(nostack, preserves_flags),
            );
        }
        // A write between the last check and arming the monitor is seen
        // here, so the wait below cannot miss it.
        if ready() {
            return true;
        }
        let left = deadline.saturating_sub(now());
        if left == 0 {
            return false;
        }
        // SAFETY: as above, for MWAITX. ECX bit 1 enables the timer, whose
        // count of time-stamp-counter ticks is in EBX; EAX zero asks for C1.
        // RBX is reserved by the compiler, so its value is swapped through a
        // scratch register and restored. The instruction returns on a write to
        // the monitored line, an interrupt, or the timer.
        unsafe {
            std::arch::asm!(
                "xchg {timer}, rbx",
                "mwaitx",
                "mov rbx, {timer}",
                timer = inout(reg) left.min(u64::from(u32::MAX)) => _,
                in("eax") 0u32,
                in("ecx") 2u32,
                options(nostack, preserves_flags),
            );
        }
        if ready() {
            return true;
        }
    }
}

/// Rest on `UMWAIT` until the line holding `line` is written, `ready` holds,
/// or `ticks` pass.
///
/// # Safety
///
/// The processor must report WAITPKG (CPUID leaf 7 subleaf 0 ECX bit 5).
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn umwait<T>(line: &T, ticks: u64, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = now().saturating_add(ticks);
    loop {
        // SAFETY: the caller guarantees WAITPKG, whose instructions run in
        // user mode. UMONITOR arms the monitor on the line of `line`, a live
        // reference, and reads and writes no memory.
        unsafe {
            std::arch::asm!(
                "umonitor {line}",
                line = in(reg) std::ptr::from_ref(line),
                options(nostack, preserves_flags),
            );
        }
        if ready() {
            return true;
        }
        if now() >= deadline {
            return false;
        }
        // SAFETY: as above, for UMWAIT. The control word's bit 0 asks for the
        // lighter C0.1 state; EDX:EAX is the deadline. The instruction returns
        // on a write to the monitored line, an interrupt, the deadline or the
        // operating system's limit, and writes only the carry flag.
        unsafe {
            std::arch::asm!(
                "umwait {control:e}",
                control = in(reg) 1u32,
                in("edx") (deadline >> 32) as u32,
                in("eax") deadline as u32,
                options(nostack),
            );
        }
        if ready() {
            return true;
        }
    }
}
