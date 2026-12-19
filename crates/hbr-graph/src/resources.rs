//! The scheduler-wide resource budgets (HM-41 scope: "`ResourcePool` (cpu
//! slots, memory MB) with action weights"): the pool caps how much CPU and
//! memory the concurrently running actions may claim, on top of the
//! `--jobs` bound. An action starts only while its declared
//! [`ActionWeight`] fits the free resources; an action whose weight exceeds
//! the pool's *total* capacity could never start, so the run refuses
//! before anything executes (`HBR-0213`, fail closed).

use crate::action::ActionWeight;

/// The resource budgets the scheduler enforces across the whole run
/// (HM-41): `cpu_slots` bounds the sum of the running actions' `cpu`
/// weights, `memory_mb` bounds the sum of their `mem_mb` weights. Zero
/// budgets disable nothing — they mean "no capacity for anything that
/// claims it"; declare the real budgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourcePool {
    /// The CPU slots the running actions may claim in total.
    pub cpu_slots: u32,
    /// The memory budget the running actions may claim in total, MiB.
    pub memory_mb: u32,
}

impl ResourcePool {
    /// Declares a pool with the given CPU and memory budgets.
    #[must_use]
    pub const fn new(cpu_slots: u32, memory_mb: u32) -> Self {
        ResourcePool {
            cpu_slots,
            memory_mb,
        }
    }
}

/// The live accounting behind a [`ResourcePool`]: the budgets minus the
/// weights of the actions currently running. Internal scheduler state.
pub(crate) struct ResourceAccounting {
    pool: ResourcePool,
    cpu: u32,
    mem: u32,
}

impl ResourceAccounting {
    pub(crate) const fn new(pool: ResourcePool) -> Self {
        ResourceAccounting {
            pool,
            cpu: 0,
            mem: 0,
        }
    }

    /// `true` when `weight` fits the free resources right now.
    pub(crate) const fn fits(&self, weight: ActionWeight) -> bool {
        weight.cpu <= self.pool.cpu_slots.saturating_sub(self.cpu)
            && weight.mem_mb <= self.pool.memory_mb.saturating_sub(self.mem)
    }

    /// `true` when `weight` fits the pool's *total* capacity — the check
    /// that makes the accounting deadlock-free (an over-capacity action is
    /// a configuration error, never a wait).
    pub(crate) const fn over_capacity(&self, weight: ActionWeight) -> bool {
        weight.cpu > self.pool.cpu_slots || weight.mem_mb > self.pool.memory_mb
    }

    /// Reserves `weight`'s resources (call only after [`Self::fits`]).
    pub(crate) const fn acquire(&mut self, weight: ActionWeight) {
        self.cpu = self.cpu.saturating_add(weight.cpu);
        self.mem = self.mem.saturating_add(weight.mem_mb);
    }

    /// Returns `weight`'s resources to the pool.
    pub(crate) const fn release(&mut self, weight: ActionWeight) {
        self.cpu = self.cpu.saturating_sub(weight.cpu);
        self.mem = self.mem.saturating_sub(weight.mem_mb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounting_reserves_and_releases_weights() {
        let mut accounting = ResourceAccounting::new(ResourcePool::new(4, 1_000));
        let heavy = ActionWeight {
            cpu: 1,
            mem_mb: 800,
        };
        let light = ActionWeight {
            cpu: 1,
            mem_mb: 300,
        };
        assert!(
            accounting.fits(heavy),
            "an empty pool fits the heavy action"
        );
        accounting.acquire(heavy);
        assert!(
            !accounting.fits(light),
            "300 more MiB do not fit beside the 800 claimed (1100 > 1000)"
        );
        assert!(!accounting.over_capacity(heavy), "800 MiB fits a 1000 pool");
        accounting.release(heavy);
        assert!(accounting.fits(light), "the release returns the budget");
        let huge = ActionWeight {
            cpu: 1,
            mem_mb: 2_000,
        };
        assert!(
            accounting.over_capacity(huge),
            "2 GiB exceeds the pool's total capacity"
        );
        assert!(!accounting.fits(huge));
    }
}
