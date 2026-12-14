//! Property tests for the curve's trades at full width.
//!
//! The same properties that Kani checks exhaustively for small values in Pipeline's own
//! repository, here on random accepted launches and random states satisfying the trading
//! invariant. Each trade is also checked against its closed form, the one Pipeline's Z3
//! model of the maths uses.

use pipeline_curve_math::{fee, gross_for_net, solve_split, Curve, Fill, BPS};
use proptest::prelude::*;

const B: u128 = BPS as u128;

/// Roughly log-uniform in `[1, u64::MAX]`, so tiny and huge values both show up.
fn magnitude() -> impl Strategy<Value = u64> {
    (0u32..64, any::<u64>()).prop_map(|(bits, x)| (x >> bits).max(1))
}

/// Fee rates: anything below 100% (the program charges at most 9,500 bps), the edges, and
/// now and then a refused rate.
fn rate() -> impl Strategy<Value = u16> {
    prop_oneof![
        8 => 0u16..10_000,
        1 => prop_oneof![Just(0u16), Just(1), Just(100), Just(9_500), Just(9_999)],
        1 => 10_000u16..=u16::MAX,
    ]
}

/// An amount for a trade on `c`: mostly around the curve's own scale, sometimes huge.
fn amount() -> impl Strategy<Value = (u64, u8)> {
    (magnitude(), any::<u8>())
}

fn scaled(c: &Curve, (x, pick): (u64, u8)) -> u64 {
    let scale = match pick % 4 {
        0 => c.threshold,
        1 => c.curve_tokens,
        2 => c.sold.max(1),
        _ => return x,
    };
    (x as u128 % (2 * scale as u128 + 2)) as u64
}

/// The curve's product `(V + raised)·(V_T − sold)`, exactly, as (high, low) 128-bit
/// halves: in states the generator allows but trading can't reach it can exceed 2^128.
fn product(c: &Curve) -> (u128, u128) {
    let vq = c.virtual_quote as u128 + c.raised as u128;
    let vt = (c.virtual_tokens - c.sold) as u128;
    let (vq_hi, vq_lo) = (vq >> 64, vq & u64::MAX as u128);
    let upper = vq_hi * vt; // times 2^64; below 2^65
    let (low, carry) = (vq_lo * vt).overflowing_add(upper << 64);
    ((upper >> 64) + carry as u128, low)
}

fn trading(c: &Curve) -> bool {
    let start = (0, c.virtual_quote as u128 * c.virtual_tokens as u128);
    c.sold <= c.curve_tokens && c.raised <= c.threshold && (c.is_complete() || product(c) >= start)
}

/// A random accepted launch in a random trading state: `raised < T` and any `sold` up to
/// the most the invariant allows, often right at it (where real trading keeps it).
fn curve() -> impl Strategy<Value = Curve> {
    (
        magnitude(),
        2u16..=10_000,
        any::<u16>(),
        magnitude(),
        any::<u64>(),
        any::<u64>(),
        any::<bool>(),
    )
        .prop_filter_map(
            "split refused",
            |(supply, sold_bps, pool_pick, threshold, a, b, at_most)| {
                let pool_bps = 1 + (pool_pick as u32 * (sold_bps as u32 - 1) / 65_536) as u16;
                let shape = solve_split(supply, sold_bps, pool_bps, threshold).ok()?;
                let (v, vt) = (shape.virtual_quote as u128, shape.virtual_tokens as u128);
                let raised = match a % 3 {
                    0 => 0,
                    1 => threshold - 1 - (a >> 2) % threshold.min(4),
                    _ => (a >> 2) % threshold,
                };
                let max_sold = (vt - (v * vt).div_ceil(v + raised as u128))
                    .min(shape.curve_tokens as u128) as u64;
                let sold = if at_most {
                    max_sold - b % (max_sold + 1).min(4)
                } else {
                    b % (max_sold + 1)
                };
                let c = Curve {
                    virtual_quote: shape.virtual_quote,
                    virtual_tokens: shape.virtual_tokens,
                    curve_tokens: shape.curve_tokens,
                    threshold,
                    sold,
                    raised,
                };
                assert!(trading(&c));
                Some(c)
            },
        )
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 20_000,
        max_global_rejects: 1_000_000,
        max_local_rejects: 1_000_000,
        ..ProptestConfig::default()
    }
}

fn reserves(c: &Curve) -> (u128, u128) {
    (
        c.virtual_quote as u128 + c.raised as u128,
        c.virtual_tokens as u128 - c.sold as u128,
    )
}

fn ceil_gross(net: u64, bps: u16) -> u128 {
    (net as u128 * B).div_ceil(B - bps as u128)
}

fn check_common(c: &Curve, fill: &Fill, buying: bool, bps: u16) -> Result<(), TestCaseError> {
    let after = &fill.after;
    prop_assert_eq!(
        (
            after.virtual_quote,
            after.virtual_tokens,
            after.curve_tokens,
            after.threshold
        ),
        (
            c.virtual_quote,
            c.virtual_tokens,
            c.curve_tokens,
            c.threshold
        )
    );
    prop_assert!(trading(after), "{:?}", after);
    prop_assert!(fill.amount_in >= 1 && fill.amount_out >= 1);
    if !after.is_complete() {
        prop_assert!(product(after) >= product(c), "the product fell");
    }
    if buying {
        prop_assert_eq!(after.sold, c.sold + fill.amount_out);
        prop_assert_eq!(
            after.raised as u128 + fill.fee as u128,
            c.raised as u128 + fill.amount_in as u128
        );
        prop_assert!(fill.fee as u128 * B >= fill.amount_in as u128 * bps as u128);
    } else {
        prop_assert_eq!(after.sold + fill.amount_in, c.sold);
        prop_assert_eq!(
            after.raised as u128 + fill.amount_out as u128 + fill.fee as u128,
            c.raised as u128
        );
        let gross = fill.amount_out as u128 + fill.fee as u128;
        prop_assert!(fill.fee as u128 * B >= gross * bps as u128);
    }
    Ok(())
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn buy_exact_in_matches_the_model(c in curve(), pick in amount(), bps in rate()) {
        let gross = scaled(&c, pick);
        let result = c.buy_exact_in(gross, bps);
        if bps as u64 >= BPS || gross == 0 {
            prop_assert!(result.is_none());
            return Ok(());
        }
        let remaining = c.threshold - c.raised;
        let left = c.curve_tokens - c.sold;
        let net = gross - fee(gross, bps).unwrap();
        let (vq, vt) = reserves(&c);
        if net >= remaining {
            let fill = result.expect("a completing buy always fills");
            check_common(&c, &fill, true, bps)?;
            prop_assert_eq!(fill.amount_in as u128, ceil_gross(remaining, bps));
            prop_assert!(fill.amount_in <= gross);
            prop_assert_eq!((fill.after.raised, fill.after.sold), (c.threshold, c.curve_tokens));
            prop_assert_eq!(fill.amount_out, left);
        } else {
            let out = (vt * net as u128 / (vq + net as u128)).min(left as u128 - 1) as u64;
            match result {
                Some(fill) => {
                    check_common(&c, &fill, true, bps)?;
                    prop_assert_eq!(fill.amount_out, out);
                    prop_assert_eq!((fill.amount_in, Some(fill.fee)), (gross, fee(gross, bps)));
                    prop_assert!(fill.after.raised < c.threshold && fill.after.sold < c.curve_tokens);
                }
                None => prop_assert_eq!(out, 0),
            }
        }
    }

    #[test]
    fn buy_exact_out_matches_the_model(c in curve(), pick in amount(), bps in rate()) {
        let tokens = scaled(&c, pick);
        let result = c.buy_exact_out(tokens, bps);
        let left = c.curve_tokens - c.sold;
        if bps as u64 >= BPS || tokens == 0 || tokens > left {
            prop_assert!(result.is_none());
            return Ok(());
        }
        let remaining = c.threshold - c.raised;
        let (vq, vt) = reserves(&c);
        let needed = if tokens == left {
            0
        } else {
            (vq * tokens as u128).div_ceil(vt - tokens as u128)
        };
        let net = if tokens == left {
            remaining as u128
        } else {
            needed.min(remaining as u128)
        };
        let gross = ceil_gross(net as u64, bps);
        match result {
            Some(fill) => {
                check_common(&c, &fill, true, bps)?;
                prop_assert_eq!(fill.amount_out, tokens);
                prop_assert_eq!(fill.amount_in as u128, gross);
                prop_assert_eq!((fill.amount_in - fill.fee) as u128, net);
            }
            None => prop_assert!(gross > u64::MAX as u128, "refused with gross {}", gross),
        }
    }

    #[test]
    fn sell_exact_in_matches_the_model(c in curve(), pick in amount(), bps in rate()) {
        let tokens = scaled(&c, pick);
        let result = c.sell_exact_in(tokens, bps);
        if bps as u64 >= BPS || tokens == 0 || tokens > c.sold {
            prop_assert!(result.is_none());
            return Ok(());
        }
        let (vq, vt) = reserves(&c);
        let formula = vq * tokens as u128 / (vt + tokens as u128);
        // The `min(raised)` backstop never binds while the invariant holds.
        prop_assert!(formula <= c.raised as u128);
        let gross = formula as u64;
        let f = fee(gross, bps).unwrap();
        match result {
            Some(fill) => {
                check_common(&c, &fill, false, bps)?;
                prop_assert_eq!((fill.amount_out, fill.fee), (gross - f, f));
            }
            None => prop_assert!(gross <= f),
        }
    }

    #[test]
    fn sell_exact_out_matches_the_model(c in curve(), pick in amount(), bps in rate()) {
        let quote = scaled(&c, pick);
        let result = c.sell_exact_out(quote, bps);
        if bps as u64 >= BPS || quote == 0 {
            prop_assert!(result.is_none());
            return Ok(());
        }
        let gross = ceil_gross(quote, bps);
        let (vq, vt) = reserves(&c);
        let possible = gross <= c.raised as u128 && gross < vq;
        let tokens = if possible { (vt * gross).div_ceil(vq - gross) } else { u128::MAX };
        match result {
            Some(fill) => {
                check_common(&c, &fill, false, bps)?;
                prop_assert_eq!(fill.amount_out, quote);
                prop_assert_eq!(fill.amount_in as u128, tokens);
                prop_assert_eq!(fill.amount_out as u128 + fill.fee as u128, gross);
            }
            None => prop_assert!(!possible || tokens > c.sold as u128),
        }
    }

    #[test]
    fn a_completed_curve_trades_nothing(c in curve(), pick in amount(), bps in rate()) {
        let done = Curve { raised: c.threshold, ..c };
        let x = scaled(&c, pick);
        prop_assert!(done.buy_exact_in(x, bps).is_none());
        prop_assert!(done.buy_exact_out(x, bps).is_none());
        prop_assert!(done.sell_exact_in(x, bps).is_none());
        prop_assert!(done.sell_exact_out(x, bps).is_none());
    }

    #[test]
    fn exact_out_agrees_with_exact_in(c in curve(), pick in amount(), bps in 0u16..10_000) {
        let x = scaled(&c, pick);
        if let Some(out) = c.buy_exact_out(x, bps) {
            let back = c.buy_exact_in(out.amount_in, bps).unwrap();
            prop_assert!(back.amount_out >= x);
            if let Some(less) = c.buy_exact_in(out.amount_in - 1, bps) {
                prop_assert!(less.amount_out < x);
            }
        }
        if let Some(bought) = c.buy_exact_in(x, bps) {
            let cost = c.buy_exact_out(bought.amount_out, bps).unwrap();
            prop_assert!(cost.amount_in <= bought.amount_in);
        }
        if let Some(out) = c.sell_exact_out(x, bps) {
            let back = c.sell_exact_in(out.amount_in, bps).unwrap();
            prop_assert!(back.amount_out >= x);
            if let Some(fewer) = c.sell_exact_in(out.amount_in - 1, bps) {
                prop_assert!(fewer.amount_out < x);
            }
        }
        prop_assert_eq!(gross_for_net(x, bps).map(u128::from), {
            let g = ceil_gross(x, bps);
            (g <= u64::MAX as u128).then_some(g)
        });
    }

    #[test]
    fn trades_are_monotone(
        c in curve(),
        a in amount(),
        b in amount(),
        bps in 0u16..10_000,
    ) {
        let (x, y) = {
            let (a, b) = (scaled(&c, a), scaled(&c, b));
            (a.min(b), a.max(b))
        };
        if let Some(lo) = c.buy_exact_in(x, bps) {
            prop_assert!(c.buy_exact_in(y, bps).unwrap().amount_out >= lo.amount_out);
        }
        if let Some(lo) = c.sell_exact_in(x, bps) {
            if y <= c.sold {
                prop_assert!(c.sell_exact_in(y, bps).unwrap().amount_out >= lo.amount_out);
            }
        }
        if x >= 1 {
            if let Some(hi) = c.buy_exact_out(y, bps) {
                // Fewer tokens always fill where more do (finding 1, fixed).
                prop_assert!(c.buy_exact_out(x, bps).unwrap().amount_in <= hi.amount_in);
            }
            if let Some(hi) = c.sell_exact_out(y, bps) {
                prop_assert!(c.sell_exact_out(x, bps).unwrap().amount_in <= hi.amount_in);
            }
        }
    }
}

/// One trade of a random sequence.
#[derive(Clone, Copy, Debug)]
enum Trade {
    BuyIn(u64),
    BuyOut(u64),
    SellIn(u64),
    SellOut(u64),
}

fn trade() -> impl Strategy<Value = (u8, u64, u16)> {
    (0u8..4, magnitude(), rate())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, ..config() })]

    /// Any sequence of trades from launch: the traders' quote in is exactly what the
    /// curve raised plus the fees plus their quote out, so together they never get back
    /// more than they paid; and whenever the curve returns to an earlier `sold`, it has
    /// raised at least as much as then (round trips, in any order or split, never profit).
    #[test]
    fn no_sequence_of_trades_returns_more_quote_than_paid(
        c in curve(),
        trades in proptest::collection::vec(trade(), 1..40),
    ) {
        let mut curve = Curve { sold: 0, raised: 0, ..c };
        let (mut paid, mut received, mut fees) = (0u128, 0u128, 0u128);
        let mut history = vec![(curve.sold, curve.raised)];
        for (kind, x, bps) in trades {
            let scale = |s: u64| (x as u128 % (s as u128 / 4 + 2)) as u64;
            let trade = match kind {
                0 => Trade::BuyIn(scale(curve.threshold)),
                1 => Trade::BuyOut(scale(curve.curve_tokens)),
                2 => Trade::SellIn(scale(curve.sold.saturating_mul(2))),
                _ => Trade::SellOut(scale(curve.raised.saturating_mul(2))),
            };
            let fill = match trade {
                Trade::BuyIn(q) => curve.buy_exact_in(q, bps),
                Trade::BuyOut(t) => curve.buy_exact_out(t, bps),
                Trade::SellIn(t) => curve.sell_exact_in(t, bps),
                Trade::SellOut(q) => curve.sell_exact_out(q, bps),
            };
            let Some(fill) = fill else { continue };
            match trade {
                Trade::BuyIn(_) | Trade::BuyOut(_) => paid += fill.amount_in as u128,
                Trade::SellIn(_) | Trade::SellOut(_) => received += fill.amount_out as u128,
            }
            fees += fill.fee as u128;
            curve = fill.after;
            prop_assert!(trading(&curve));
            prop_assert_eq!(paid, curve.raised as u128 + fees + received);
            for &(sold, raised) in &history {
                if sold == curve.sold {
                    prop_assert!(curve.raised >= raised, "{:?} after {:?}", curve, (sold, raised));
                }
            }
            history.push((curve.sold, curve.raised));
        }
    }
}

/// Finding 1 (CURVE-VERIFICATION.md), fixed: `buy_exact_out` converted the formula's quote
/// to u64 before capping it at the remaining raise, so on an accepted launch whose
/// threshold is within rounding of u64::MAX, buying every token but one was refused while
/// buying all of them completed the curve. It now caps first.
#[test]
fn finding_1_exact_out_of_all_but_one_token_near_a_u64_max_threshold() {
    let threshold = u64::MAX - 3;
    let shape = solve_split(7_384_605_313_734_807_446, 9_996, 4, threshold).unwrap();
    assert!(shape.has_enough_virtual_quote(threshold));
    let c = Curve {
        virtual_quote: shape.virtual_quote,
        virtual_tokens: shape.virtual_tokens,
        curve_tokens: shape.curve_tokens,
        threshold,
        sold: 0,
        raised: 0,
    };
    assert!(c.buy_exact_out(c.curve_tokens, 0).is_some());
    let fill = c.buy_exact_out(c.curve_tokens - 1, 0).unwrap();
    // Capped at the remaining raise, it completes the curve with one token unsold.
    assert_eq!(fill.amount_in, threshold);
    assert_eq!(fill.after.raised, threshold);
    assert_eq!(fill.after.sold, c.curve_tokens - 1);
}
