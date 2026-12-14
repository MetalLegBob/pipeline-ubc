# Audits: bonding curve

Two audits of this curve have been summarised here: the HackHack audit of version 1.2, whose fixes are version 1.3 (below), and the curve-only Stronghold of Security audit of version 1.1 ([further down](#version-11-stronghold-of-security-audit)).

## Version 1.3: the HackHack audit of version 1.2

The HackHack audit (November 2026) covered Pipeline's code at curve version 1.2, the curve included. Version 1.3 takes the approved fixes for its curve findings, plus one from an independent review. Each fixed finding is reproduced against the fixed program through the real Pipeline router in Pipeline's test suite: every exploit is refused with the named error and leaves the curve and every balance as they were, and the honest path beside it still works. The curve account's layout is unchanged, so version 1.2 curves keep working.

### Fixed

| Id | Finding | Fix |
|---|---|---|
| F-01 | **A target could take a sliver of the seed.** The rest of the raise came back to the curve as creator fees while the target opened a market. | The target must take the whole of what was seeded into each escrow (`TargetFailed`). |
| F-02, lead 8 | **Any vault owned by a program address passed**, including one held by a PDA of the caller's own program, or bytes that merely looked like a token account. | Each declared vault is decoded in full as an initialised token account of its mint and must be held by the new market state, with no delegate and no close authority (`VaultOwnedByWallet`). |
| F-03, lead 16 | **An existing mint's issuer powers and outside holders reached the curve.** Units minted, seized or held outside the curve could be sold back to it or redeemed against its buyers' quote. | An existing mint launches only with no mint or freeze authority, Token-2022 extensions that can't create, seize or freeze units (no scheduled transfer-fee change), and the curve holding exactly its declared supply and every unit of the mint (`UnsafeExistingMint`), checked at setup and when the curve opens. |
| F-06 | A target whose market info reads more than its state couldn't be graduated into. | `graduate` takes `market_info_accounts`, passed read-only to the target's `pipeline_market_info`. |
| F-09, F-38 | **The curve's own vault could be the other side of a transfer.** A transfer from a vault to itself moves nothing, yet the curve recorded the payment. | A swap's trader accounts, claim and redeem destinations, a redeem's source and the graduation reward account can't be the curve's vault for that mint (`WrongAccount`). |
| F-15 | A graduated market's info could fail the router's own checks, so it couldn't be registered. | Market info must list distinct mints and any declared fee mint among them (`BadMarketInfo`). |
| F-18 | **Unequal transfer fees on the two mints made an honest pool fail the price check.** | The offered price is measured from what reached the new market's vaults, after transfer fees. |
| F-44 | A threshold near the 64-bit limit could make a curve impossible to complete at the highest fees. | `graduation_threshold × 20` must fit in 64 bits (`BadInitData`). |
| Review | The new market state could be one of the curve's signing addresses, so the target would see it signed for and assets it held could never move. | Refused (`WrongAccount`). |

Off-chain, Pipeline's claim builders take transfer-hook accounts (F-33).

### Accepted

- **F-36: one average refund rate.** Every holder who redeems gets the average price paid across the curve, which favours early buyers over late ones.
- **F-12: a transfer-fee token leaves part of the refund pool unredeemable.** Tokens pay the fee out of the curve and again back into it, so holders can return fewer tokens than the curve sold, and the quote for the difference is never paid out.
- F-16, F-17, F-19, F-24, F-34, F-39, F-41, F-47, F-48, F-49, F-53, F-55, F-56, F-60, F-71 and leads 15, 18, 19 and 21 are accepted as design and documented. F-37 doesn't apply: quotes take vault-level amounts, and Pipeline's quoter converts for transfer fees. Lead 9 can't happen: the runtime refuses to re-enter the curve from a transfer hook it called.

### After the audit

- **Transfer hooks are allowed, and flagged.** Version 1.3 first refused existing tokens with a transfer hook: an independent review showed a creator's hook letting one insider sell after graduation while trapping every other buyer. Developers' flexibility comes first, so hooked tokens may launch after all, and Pipeline's hosted API and SDK flag them (`transfer-hook`, `transfer-hook-authority`).
- **The target is checked at launch.** An outside target's developer reported that a launch accepted any target and seed data, so a launch whose target would refuse the seed still raised money, every graduation failed, and after 3 days the curve refunded at one average rate (early buyers gaining about 197% and late buyers losing about 23%; a launcher who knew the target would refuse could buy first and take about 20% of the raise). The launch now requires a registered target and calls its read-only `pipeline_check_seed`; a launch the target would refuse reverts.

## Version 1.1: Stronghold of Security audit

A curve-only [Stronghold of Security](https://github.com/MetalLegBob/solana-vibes-kit) audit of `programs/bonding-curve` and `crates/pipeline-curve-math`, run in November 2026 after version 1.1 added the creator-chosen split, the post-seed price check and the reserve share. Version 1 had already been through three internal review rounds and an earlier Stronghold of Security audit; this audit re-checked those fixes under 1.1.

**Method.** Nine specialist reviewers each read the whole program through one lens (access control, arithmetic, state, cross-program calls, token flows, external data, admin powers, timing, and the economic model). Their analyses produced 101 hypotheses, each written as a property that should hold. Every hypothesis was settled locally: with a passing LiteSVM test against the real Pipeline router, or with an exact calculation for pure maths. Nothing touched a live deployment. Graduation targets were treated as arbitrary, possibly hostile code.

**Result: no critical or high findings.** 3 medium, 7 low and 12 informational findings, after merging findings with a shared root cause. Every earlier fix still holds. Every finding below is fixed or documented, and every code fix has a regression test in Pipeline's test suite.

### What was verified sound

- Earlier fixes, including the graduation-amount truncation found by the previous audit, hold under version 1.1 on both the target and fallback paths, with a reserve share.
- The raise is accounted for exactly at graduation: every unit ends in the pool, the capped reward, a creator bucket, or is burned or owed.
- Nothing the caller of `graduate` passes lets them take the raise from a correctly written target.
- No third party can block graduation through the default fallback.
- Every accepted split hands off continuously; trading never returns more than was paid, alone or in any combination; exact-out agrees with exact-in.

### Medium findings

| Id | Finding | Status |
|---|---|---|
| C3-H022 | **Graduation passed caller-chosen accounts to the target unchecked.** A target that is honest when given the right accounts, but doesn't validate them itself, could have its seed delivered elsewhere, or have an off-price pool pass the price check. The repository's own targets weren't affected. | **Fixed.** After seeding, `graduate` calls the target's `pipeline_market_info` on the new market and requires the seed to have arrived in the vaults the target declares, and the price check to read those same vaults. Target authors are told to validate every account they write to or price from. |
| C3-H007 | **The price check could make a completed curve impossible to graduate.** A tolerance of 0, or pools so small that the check's 0.1% probe trades round to nothing, failed the check on both the target and the fallback, leaving the raise locked. | **Fixed.** A tolerance of 0 is refused at launch, and graduating into the default fallback skips the price check, so a launch with the default fallback can always graduate after 3 days. |
| C3-H009 | **A quote token's issuer could lock curves.** Raising the quote token's transfer fee above a curve's tolerance made every completed curve quoted in that token fail the check. | **Fixed** by the same change: the default fallback skips the check. Custom targets and custom fallbacks keep it. |

### Low findings

| Id | Finding | Status |
|---|---|---|
| C3-H034 | A custom fallback wasn't checked at launch, so an unusable one could strand a curve. | **Fixed:** it must be a deployed program registered with Pipeline. Its later behaviour remains the creator's risk (documented). |
| C3-H025 | Very thin launch shapes gave the completing buyer an outsized share of the raise. | **Fixed:** launches whose virtual quote would be below 1,000 units are refused. |
| C3-H014 | An account in the version-1 layout could be read by version 1.1. Real version-1 accounts were refused, not misread. | **Fixed:** the 1.1 curve account has its own discriminator. |
| C3-H036 | The documentation claimed more for the price check than it proves (depth, spread, a reserve share within the tolerance). | **Documented** precisely. |
| C3-H018 | The reserve share only reaches a reserve-aware target graduated within 3 days; otherwise it becomes leftovers. | **Documented.** |
| C3-H035 | The guide didn't tell target authors exactly how graduation calls them, or how to create a market state that a pre-fund can't block. | **Documented** in the strategy guide and this README. |
| C3-H040 | Very long transfer-hook account lists exceed transaction and heap limits during graduation. | **Documented**; address-lookup-table support in clients is planned. |

### Informational and accepted

Twelve informational findings cover rounding (dust is at most 3 units), documentation corrections, and launch-page warnings. Accepted as design, with the reasons recorded: the creator chooses the target, fallback, tolerance and quote token, and a target whose quotes misreport its pool can pass the check. A quote token's issuer powers (permanent delegate, freeze, pause) reach every curve quoted in it, exactly as they reach every holder of that token; Pipeline's SDK and API show those powers as flags.

### Known limits that remain

- An existing token with a transfer fee and a pool of only one or two raw units can't graduate. Only the creator's own sizing causes this.
- A target that records whatever vaults it's handed, and then declares those, can't be caught by the vault binding. The strategy guide's validation rule covers this.
- A custom fallback that rejects its seed data, or is replaced by its upgrade authority, can strand a curve whose target also fails. That is the creator's choice.

