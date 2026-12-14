//! Property tests for `mid_price_within` and `probe_amount` at full width.
//!
//! The price check multiplies five factors in its own 320-bit `Wide` type. Here an
//! independent arbitrary-precision product (32-bit limbs, schoolbook) evaluates the same
//! squared comparison, on random full-width amounts and on amounts placed within a unit
//! or two of the tolerance boundary, where an error in the wide arithmetic would show.
//! A Z3 proof in Pipeline's own repository shows the comparison is the exact real-number
//! one.

use pipeline_curve_math::{mid_price_within, probe_amount, Probes, BPS};
use proptest::prelude::*;
use std::cmp::Ordering;

/// An arbitrary-precision natural number, as little-endian 32-bit limbs.
#[derive(Clone, Debug)]
struct Big(Vec<u32>);

impl Big {
    fn product(factors: &[u64]) -> Big {
        let mut limbs = vec![1u32];
        for &factor in factors {
            let parts = [factor as u32, (factor >> 32) as u32];
            let mut out = vec![0u32; limbs.len() + 2];
            for (i, &a) in limbs.iter().enumerate() {
                let mut carry = 0u64;
                for (j, &b) in parts.iter().enumerate() {
                    let cell = out[i + j] as u64 + a as u64 * b as u64 + carry;
                    out[i + j] = cell as u32;
                    carry = cell >> 32;
                }
                let mut k = i + 2;
                while carry > 0 {
                    let cell = out[k] as u64 + carry;
                    out[k] = cell as u32;
                    carry = cell >> 32;
                    k += 1;
                }
            }
            while out.len() > 1 && *out.last().unwrap() == 0 {
                out.pop();
            }
            limbs = out;
        }
        Big(limbs)
    }

    fn cmp(&self, other: &Big) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
    }
}

/// The squared test, evaluated independently.
fn expected(quote: u64, tokens: u64, p: &Probes, tolerance: u16) -> bool {
    let t = tolerance as u64;
    if t >= BPS {
        return true;
    }
    let amounts = [
        quote,
        tokens,
        p.buy_quote_in,
        p.buy_tokens_out,
        p.sell_tokens_in,
        p.sell_quote_out,
    ];
    if amounts.contains(&0) {
        return false;
    }
    let pool = Big::product(&[BPS, BPS, p.buy_quote_in, p.sell_quote_out, tokens, tokens]);
    let bound =
        |bps: u64| Big::product(&[bps, bps, quote, quote, p.buy_tokens_out, p.sell_tokens_in]);
    bound(BPS - t).cmp(&pool) != Ordering::Greater && pool.cmp(&bound(BPS + t)) != Ordering::Greater
}

fn wide() -> impl Strategy<Value = u64> {
    prop_oneof![
        any::<u64>(),
        (0u32..64, any::<u64>()).prop_map(|(bits, x)| x >> bits),
        Just(u64::MAX),
        Just(1u64),
    ]
}

#[test]
fn the_independent_product_is_right() {
    let max = u64::MAX as u128;
    assert_eq!(Big::product(&[u64::MAX, u64::MAX]).0, {
        let p = max * max;
        vec![
            p as u32,
            (p >> 32) as u32,
            (p >> 64) as u32,
            (p >> 96) as u32,
        ]
    });
    assert_eq!(Big::product(&[]).0, vec![1]);
    assert_eq!(Big::product(&[0, 5]).0, vec![0]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(50_000))]

    #[test]
    fn the_price_check_matches_an_independent_evaluation(
        amounts in proptest::array::uniform6(wide()),
        tolerance in prop_oneof![0u16..=10_000, any::<u16>()],
    ) {
        let [quote, tokens, buy_in, buy_out, sell_in, sell_out] = amounts;
        let probes = Probes {
            buy_quote_in: buy_in,
            buy_tokens_out: buy_out,
            sell_tokens_in: sell_in,
            sell_quote_out: sell_out,
        };
        prop_assert_eq!(
            mid_price_within(quote, tokens, &probes, tolerance),
            expected(quote, tokens, &probes, tolerance)
        );
    }

    /// Large amounts (up to 2^62) with the pool's sell output placed within a few units
    /// of where the mid price sits exactly on a tolerance boundary.
    #[test]
    fn the_price_check_is_exact_at_the_boundary(
        tokens in (1u64 << 40)..(1u64 << 58),
        buy_in in (1u64 << 40)..(1u64 << 58),
        sell_in in (1u64 << 40)..(1u64 << 58),
        price in 0.5f64..2.0,
        spread in 0.5f64..2.0,
        tolerance in 0u16..10_000,
        upper in any::<bool>(),
        nudge in -3i64..=3,
    ) {
        let quote = (tokens as f64 * price) as u64;
        let buy_out = (buy_in as f64 * spread) as u64;
        // On the boundary, B²·in_b·out_s·K² = (B ± t)²·Q²·out_b·in_s.
        let edge = if upper { BPS + tolerance as u64 } else { BPS - tolerance as u64 };
        let ratio = edge as f64 * quote as f64 / (BPS as f64 * tokens as f64);
        let sell_out = ratio * ratio * buy_out as f64 * sell_in as f64 / buy_in as f64;
        prop_assume!((4.0..1.8e19).contains(&sell_out));
        let probes = Probes {
            buy_quote_in: buy_in,
            buy_tokens_out: buy_out,
            sell_tokens_in: sell_in,
            sell_quote_out: (sell_out as u64).saturating_add_signed(nudge),
        };
        prop_assert_eq!(
            mid_price_within(quote, tokens, &probes, tolerance),
            expected(quote, tokens, &probes, tolerance)
        );
    }

    #[test]
    fn probe_amount_is_a_tenth_of_a_percent_and_at_least_one(seeded in wide()) {
        let probe = probe_amount(seeded);
        prop_assert_eq!(probe, (seeded / 1_000).max(1));
        prop_assert!(probe >= 1 && (seeded == 0 || probe <= seeded));
    }
}
