//! Reserved, zero-filled, lazily committed storage for a worker workspace.
//!
//! A workspace structure is sized from a capacity and written only where its
//! rows land, so its cost should be the pages it touches and not the pages it
//! reserves. `vec![0u32; n]` does not have that property on this platform:
//! it lowers to `alloc_zeroed`, glibc's `calloc` serves a request from the
//! arena's top chunk once the arena has grown past it, and a chunk that
//! `calloc` did not map itself is zeroed with an explicit `memset`. Every page
//! is then resident before a single row exists, so a workspace sized for a row
//! bound of millions costs its whole reservation in page faults and resident
//! memory even for a program that derives a few thousand tuples.
//!
//! [`Pages`] replaces that with one anonymous `MAP_NORESERVE` mapping per
//! structure. Reservation is a `mmap` call whose cost does not depend on the
//! length; the kernel supplies a zero page on first write, so commit follows
//! touch and the workspace's resident set follows the rows. The mapping is
//! `unsafe` code: it is one owned type with a `Drop`, it hands out ordinary
//! slices, and it is never aliased.
//!
//! Where anonymous mappings are unavailable — WebAssembly, and any non-Unix
//! target — the same type is backed by `alloc_zeroed` instead. That build is
//! correct and simply does not have the lazy-commit property: it commits its
//! whole reservation up front, as `vec![0u32; n]` does.

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use ergodis_contract::rule_contract::Error;

/// Reservations made by this process, counted so that the allocation-free
/// regression can see them.
///
/// A mapping bypasses the global allocator, so a counting allocator alone is
/// not a complete gate on a loop whose storage is reserved rather than
/// allocated. This counter closes that hole: it is a single relaxed increment
/// on a path that runs once per structure at workspace construction, never
/// inside a loop.
static RESERVATIONS: AtomicU64 = AtomicU64::new(0);

/// How many reservations this process has made. The derivation loop must leave
/// it unchanged.
#[cfg(any(test, feature = "instrument"))]
pub fn reservations() -> u64 {
    RESERVATIONS.load(Ordering::Relaxed)
}

/// A type whose all-zero bit pattern is a valid value, so a fresh anonymous
/// mapping already reads as a valid slice of it.
///
/// # Safety
///
/// An implementor must be `Copy`, contain no padding and no niche, and accept
/// the all-zero bit pattern as a valid value of the type.
pub(crate) unsafe trait ZeroValid: Copy {}

// SAFETY: every bit pattern of an unsigned integer is a valid value of it, and
// neither type has padding or a niche.
unsafe impl ZeroValid for u32 {}
// SAFETY: as above.
unsafe impl ZeroValid for u64 {}

/// Reserved storage for `len` zero-initialized values of `T`.
///
/// Derefs to `[T]`, so a caller reads and writes it as an ordinary slice. It
/// never grows: the length is fixed when the reservation is made, which is what
/// the allocation-free rule for the derivation loop requires.
pub(crate) struct Pages<T: ZeroValid> {
    ptr: NonNull<T>,
    len: usize,
    /// The reservation's own base and length, which `ptr` sits inside at a
    /// cache-line offset. Zero and null when the reservation is empty and
    /// `ptr` is dangling.
    base: *mut u8,
    bytes: usize,
}

/// Distinct cache-line offsets a reservation's contents may start at, and the
/// offset step.
///
/// Unix mappings start on page boundaries. Rotating the contents by cache
/// lines varies their low address bits between reservations while preserving
/// element alignment. The extra reservation is at most one page per table.
/// The offsets do not change logical indexing or reservation ownership. A
/// reduction in false load-store dependencies is not an established property
/// of this layout.
const STAGGERS: u64 = 64;
const STAGGER_STEP: usize = 64;

// SAFETY: `Pages` owns its reservation exclusively and hands out no interior
// pointers, so it moves between threads exactly as a `Box<[T]>` does.
unsafe impl<T: ZeroValid + Send> Send for Pages<T> {}
// SAFETY: `&Pages<T>` grants only `&[T]`, which is `Sync` when `T` is.
unsafe impl<T: ZeroValid + Sync> Sync for Pages<T> {}

impl<T: ZeroValid> Pages<T> {
    /// An empty reservation, which maps nothing.
    pub(crate) const fn empty() -> Self {
        Self {
            ptr: NonNull::dangling(),
            len: 0,
            base: std::ptr::null_mut(),
            bytes: 0,
        }
    }

    /// Reserve `len` zero values, committed by the operating system as they are
    /// first written.
    ///
    /// `Error::Budget` when the reservation cannot be made; a reservation the
    /// machine will not accept is a refusal on the ordinary result path and
    /// never a fallback allocation.
    pub(crate) fn zeroed(len: usize) -> Result<Self, Error> {
        if len == 0 {
            return Ok(Self::empty());
        }
        let stagger =
            (RESERVATIONS.fetch_add(1, Ordering::Relaxed) % STAGGERS) as usize * STAGGER_STEP;
        let bytes = len
            .checked_mul(size_of::<T>())
            .and_then(|bytes| bytes.checked_add(stagger))
            .ok_or(Error::Budget)?;
        let base =
            backing::reserve(bytes, STAGGER_STEP.max(align_of::<T>())).ok_or(Error::Budget)?;
        // SAFETY: `reserve` returns a non-null reservation of `bytes` zero
        // bytes aligned to at least a cache line on every backing. That
        // alignment covers `T` and keeps worker partitions on whole lines.
        // `stagger` is below `bytes`, because `bytes` is `stagger`
        // plus a non-zero length, and it is a multiple of sixty-four, which is
        // a multiple of both element alignments this module admits. So the
        // offset pointer is inside the reservation, still aligned for `T`, and
        // addresses `len` values of it.
        let ptr = unsafe { NonNull::new_unchecked(base.add(stagger).cast::<T>()) };
        Ok(Self {
            ptr,
            len,
            base,
            bytes,
        })
    }

    /// Ask the kernel to back this reservation with huge pages where it can.
    ///
    /// Transparent huge pages are `madvise`-only on the development host, so a
    /// plain anonymous mapping never gets them. A huge page also commits its
    /// whole two megabytes on first touch, so this is the right hint for a
    /// densely filled column and the wrong one for a sparsely probed table, so
    /// the caller decides per structure.
    #[allow(dead_code)]
    pub(crate) fn advise_huge(&self) {
        if self.bytes != 0 {
            backing::advise_huge(self.base, self.bytes);
        }
    }
}

impl<T: ZeroValid> Default for Pages<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: ZeroValid> Deref for Pages<T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &[T] {
        // SAFETY: `ptr` addresses `len` initialized values of `T` for as long as
        // `self` lives — the reservation is zeroed and `T: ZeroValid` — and the
        // dangling pointer is only ever paired with `len == 0`.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl<T: ZeroValid> DerefMut for Pages<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as `deref`, and `&mut self` is the unique borrow of the
        // reservation, which `Pages` never shares.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl<T: ZeroValid> Drop for Pages<T> {
    fn drop(&mut self) {
        if self.bytes != 0 {
            // SAFETY: `base` and `bytes` are the reservation this value made
            // and has not released, and nothing else holds it.
            unsafe { backing::release(self.base, self.bytes, STAGGER_STEP.max(align_of::<T>())) }
        }
    }
}

impl<T: ZeroValid + fmt::Debug> fmt::Debug for Pages<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pages").field("len", &self.len).finish()
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
mod backing {
    /// One anonymous, private, zero-filled mapping. On Linux, `MAP_NORESERVE`
    /// keeps the reservation out of commit accounting, so a plan may reserve
    /// more address space than the machine could back and pay for what it
    /// touches.
    pub(super) fn reserve(bytes: usize, _align: usize) -> Option<*mut u8> {
        // SAFETY: a null hint with a non-zero length and no file descriptor is
        // the defined way to request a fresh anonymous mapping; the call either
        // returns a mapping of `bytes` bytes that this process owns, or
        // `MAP_FAILED`, which is checked. The result is page aligned, which
        // covers every alignment this module's element types need.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if std::ptr::eq(ptr, libc::MAP_FAILED) {
            return None;
        }
        Some(ptr.cast())
    }

    /// # Safety
    ///
    /// `ptr` and `bytes` must be a mapping this module made and has not yet
    /// released, with no live reference into it.
    pub(super) unsafe fn release(ptr: *mut u8, bytes: usize, _align: usize) {
        // SAFETY: the caller's contract is exactly `munmap`'s.
        unsafe { libc::munmap(ptr.cast(), bytes) };
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) fn advise_huge(ptr: *mut u8, bytes: usize) {
        // SAFETY: `madvise` with `MADV_HUGEPAGE` over a mapping this module
        // owns is advisory; it changes no address and its failure is ignored,
        // because a kernel without transparent huge pages is a supported host.
        unsafe { libc::madvise(ptr.cast(), bytes, libc::MADV_HUGEPAGE) };
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub(super) fn advise_huge(_ptr: *mut u8, _bytes: usize) {}
}

#[cfg(not(all(unix, not(target_family = "wasm"))))]
use portable as backing;

#[cfg(any(test, not(all(unix, not(target_family = "wasm")))))]
mod portable {
    use std::alloc::{alloc_zeroed, dealloc, Layout};

    /// The portable shape: a zeroed allocation. WebAssembly has no anonymous
    /// mapping to reserve, so this build commits what it reserves. It is the
    /// shape the workspace had before this module existed.
    pub(super) fn reserve(bytes: usize, align: usize) -> Option<*mut u8> {
        let layout = Layout::from_size_align(bytes, align).ok()?;
        // SAFETY: `layout` has a non-zero size, which is `alloc_zeroed`'s only
        // precondition; a null return is checked.
        let ptr = unsafe { alloc_zeroed(layout) };
        if ptr.is_null() {
            return None;
        }
        Some(ptr)
    }

    /// # Safety
    ///
    /// `ptr`, `bytes` and `align` must describe an allocation this module made
    /// and has not yet released, with no live reference into it.
    pub(super) unsafe fn release(ptr: *mut u8, bytes: usize, align: usize) {
        let Ok(layout) = Layout::from_size_align(bytes, align) else {
            return;
        };
        // SAFETY: the caller's contract is exactly `dealloc`'s, and the layout
        // is rebuilt from the same size and alignment the reservation used.
        unsafe { dealloc(ptr, layout) };
    }

    pub(super) fn advise_huge(_ptr: *mut u8, _bytes: usize) {}
}

#[cfg(test)]
mod tests;
