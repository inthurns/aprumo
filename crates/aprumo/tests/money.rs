//! Overflow of stored Money/Qty is unreachable with i64 deltas (design §3.1).

use aprumo::money::{Currency, MAX_DELTAS_PER_VALUE, Money, MoneyDelta, Qty, QtyDelta, REACHABLE};
use proptest::prelude::*;

/// Cases of the property.
const CASES: u32 = 10_000;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// From any value deltas can reach, any further run of deltas within the
    /// written ceiling never overflows.
    #[test]
    fn no_run_of_i64_deltas_reaches_overflow(
        start in -REACHABLE..=REACHABLE,
        deltas in prop::collection::vec((1..=i64::MAX, any::<bool>()), 0..64),
    ) {
        let brl = Currency::from_code("BRL").ok_or_else(|| TestCaseError::fail("BRL"))?;
        // The run stays within the ceiling: start is at most
        // MAX_DELTAS_PER_VALUE - 64 deltas away from zero.
        let budget = MAX_DELTAS_PER_VALUE - 64;
        let start = start.clamp(-budget * i64::MAX as i128, budget * i64::MAX as i128);
        let mut money = Money { minor: start, currency: brl };
        let mut qty = Qty(start);
        for (delta, up) in deltas {
            let m = MoneyDelta::new(delta, brl).map_err(|e| TestCaseError::fail(e.to_string()))?;
            let q = QtyDelta::new(delta).map_err(|e| TestCaseError::fail(e.to_string()))?;
            if up {
                money = money.checked_add(m).map_err(|e| TestCaseError::fail(e.to_string()))?;
                qty = qty.checked_add(q).map_err(|e| TestCaseError::fail(e.to_string()))?;
            } else {
                money = money.checked_sub(m).map_err(|e| TestCaseError::fail(e.to_string()))?;
                qty = qty.checked_sub(q).map_err(|e| TestCaseError::fail(e.to_string()))?;
            }
        }
        prop_assert!(money.minor.unsigned_abs() <= REACHABLE.unsigned_abs());
    }
}
