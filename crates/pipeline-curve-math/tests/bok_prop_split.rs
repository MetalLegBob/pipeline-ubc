//! Property tests for `solve_split`, `has_enough_virtual_quote` and `graduation_amounts`
//! at full width, against their closed forms. (The same closed forms are modelled in Z3,
//! and checked exhaustively for small values with Kani, in Pipeline's own repository.)

use pipeline_curve_math::{solve_split, Curve, SplitError, BPS};
use proptest::prelude::*;

const M: u128 = u64::MAX as u128;

fn magnitude() -> impl Strategy<Value = u64> {
    (0u32..64, any::<u64>()).prop_map(|(bits, x)| (x >> bits).max(1))
}

fn bps() -> impl Strategy<Value = u16> {
    prop_oneof![
        6 => 0u16..=10_000,
        1 => prop_oneof![Just(0u16), Just(1), Just(5_000), Just(9_999), Just(10_000)],
        1 => any::<u16>(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(50_000))]

    #[test]
    fn solve_split_matches_the_model(
        supply in prop_oneof![magnitude(), Just(u64::MAX), Just(0u64)],
        sold_bps in bps(),
        pool_bps in bps(),
        threshold in prop_oneof![magnitude(), Just(u64::MAX), Just(0u64)],
    ) {
        let result = solve_split(supply, sold_bps, pool_bps, threshold);
        let shares = sold_bps as u64 + pool_bps as u64;
        if shares > BPS {
            prop_assert_eq!(result, Err(SplitError::SharesAbove100Percent));
            return Ok(());
        }
        let share = |bps: u64| supply as u128 * bps as u128 / BPS as u128;
        let (s, p, t) = (share(sold_bps as u64), share(pool_bps as u64), threshold as u128);
        let allocation = share(BPS - shares);
        let leftover = supply as u128 - s - p - allocation;
        prop_assert!(leftover <= 2);
        if s <= p {
            prop_assert_eq!(result, Err(SplitError::PoolNotBelowSold));
            return Ok(());
        }
        if p == 0 || t == 0 {
            prop_assert_eq!(result, Err(SplitError::Zero));
            return Ok(());
        }
        // The least V with V·(S − P) ≥ P·T, and V_T = S + floor(P·(V + T)/T), computed
        // exactly: floor(P·(V + T)/T) = P + floor(P·V/T), and P·V < 2^128.
        let v = (p * t).div_ceil(s - p);
        let vt = (v <= M).then(|| (s + p).checked_add(p * v / t)).flatten();
        match (result, vt) {
            (Ok(shape), Some(vt)) if vt <= M => {
                prop_assert_eq!(shape.virtual_quote as u128, v);
                prop_assert_eq!(shape.virtual_tokens as u128, vt);
                prop_assert_eq!(
                    (shape.curve_tokens as u128, shape.graduation_tokens as u128),
                    (s, p)
                );
                prop_assert_eq!(shape.allocation as u128, allocation);
                prop_assert_eq!(shape.leftover as u128, leftover);
                // The final price is never below T/P, and at completion the pool needs
                // P − 1 to P tokens.
                prop_assert!((v + t) * p >= t * (vt - s));
                let done = Curve {
                    virtual_quote: shape.virtual_quote,
                    virtual_tokens: shape.virtual_tokens,
                    curve_tokens: shape.curve_tokens,
                    threshold,
                    sold: shape.curve_tokens,
                    raised: threshold,
                };
                let needed = t * (vt - s) / (v + t);
                prop_assert!(needed <= p && needed + 1 >= p);
                let pool = done.graduation_amounts(threshold, shape.graduation_tokens + shape.leftover);
                prop_assert_eq!(pool.map(|(_, tokens)| tokens as u128), (needed > 0).then_some(needed));
                // has_enough_virtual_quote is exactly P·T/(S − P) ≥ 1,000.
                prop_assert_eq!(
                    shape.has_enough_virtual_quote(threshold),
                    p * t >= 1_000 * (s - p)
                );
                // (V + T)·S < 2^128, so no trade's 128-bit product can overflow.
                prop_assert!((v + t).checked_mul(s).is_some());
            }
            (Err(SplitError::Overflow), _) => {
                prop_assert!(v > M || vt.is_none_or(|vt| vt > M));
            }
            (result, vt) => prop_assert!(false, "{:?} with v {} vt {:?}", result, v, vt),
        }
    }

    /// Full width: the pool gets `min(floor(quote·vt/vq), tokens)`, exactly, so it never
    /// gets more than is available, never opens below the curve's final price, and a large
    /// quote can't wrap the amount to dust.
    #[test]
    fn graduation_amounts_match_the_model(
        vq in 1u64..=u64::MAX,
        raised in any::<u64>(),
        virtual_tokens in any::<u64>(),
        sold in any::<u64>(),
        quote in prop_oneof![magnitude(), Just(u64::MAX)],
        tokens in prop_oneof![magnitude(), Just(u64::MAX)],
    ) {
        let raised = raised.min(u64::MAX - vq);
        let sold = sold % virtual_tokens.saturating_add(1).max(1);
        let c = Curve {
            virtual_quote: vq,
            virtual_tokens,
            curve_tokens: 0,
            threshold: 0,
            sold,
            raised,
        };
        let (q, vq, vt) = (quote as u128, vq as u128 + raised as u128, (virtual_tokens - sold) as u128);
        let exact = (q * vt / vq).min(tokens as u128);
        match c.graduation_amounts(quote, tokens) {
            Some((pool_quote, pool_tokens)) => {
                prop_assert_eq!(pool_quote, quote);
                prop_assert_eq!(pool_tokens as u128, exact);
                prop_assert!(q * vt >= pool_tokens as u128 * vq);
            }
            None => prop_assert_eq!(exact, 0),
        }
    }
}
