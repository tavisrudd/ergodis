//! Bounded work with unchanged usage on refusal.
use crate::outcome::{Refusal, Resource};
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    used: u64,
    limit: u64,
}
const _: () = assert!(size_of::<Budget>() == 16 && align_of::<Budget>() == 8);
impl Budget {
    pub const fn new(limit: u64) -> Self {
        Self { used: 0, limit }
    }
    #[inline(always)]
    pub fn charge(&mut self, amount: u64) -> Result<(), Refusal> {
        if amount == 0 {
            return Ok(());
        }
        let (used, overflow) = self.used.overflowing_add(amount);
        if overflow || used > self.limit {
            return Err(Refusal::capacity(Resource::Work, self.limit));
        }
        self.used = used;
        Ok(())
    }
    pub fn used(&self) -> u64 {
        self.used
    }
    pub fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }
    pub fn limit(&self) -> u64 {
        self.limit
    }
    pub fn with_limit<T>(&mut self, limit: u64, operation: impl FnOnce(&mut Self) -> T) -> T {
        struct Scoped<'a> {
            budget: &'a mut Budget,
            previous: u64,
        }
        impl Drop for Scoped<'_> {
            fn drop(&mut self) {
                self.budget.limit = self.previous;
            }
        }
        let previous = self.limit;
        self.limit = self.limit.min(limit);
        let scope = Scoped {
            budget: self,
            previous,
        };
        operation(&mut *scope.budget)
    }
}

#[cfg(test)]
mod tests;
