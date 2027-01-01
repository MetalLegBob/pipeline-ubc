# Audits: bonding curve

The review of version 1.7 comes first, then the reviews of version 1.6, including a high-severity bug it fixes ([further down](#version-16)). Then four audits are summarised: the Stronghold of Security audit of version 1.5 and the Pipeline router, before mainnet ([further down](#version-15-stronghold-of-security-audit-before-mainnet)); the one of version 1.3 and the router, whose fixes are version 1.4 ([further down](#version-14-stronghold-of-security-audit-of-version-13-and-the-router)); the HackHack audit of version 1.2, whose fixes are version 1.3 ([further down](#version-13-the-hackhack-audit-of-version-12)); and the curve-only Stronghold of Security audit of version 1.1 ([further down](#version-11-stronghold-of-security-audit)).

## Version 1.7

Version 1.7 went live on mainnet and devnet on 1 January 2027. It adds the graduation bounty: 0.015 SOL from every launch, held by the curve's account, and the two actions that pay it out.

**Result: no findings in the program.** The review was automated, like the earlier ones; no outside firm has reviewed this version by hand.

**Method.** Five independent reviewers each took a different side: who can take the bounty, whether it pays honest keepers, curves launched on earlier versions, random sequences of actions, and the client code and documentation. About 23,900 random sequences, 3 million steps in all, never took more from a curve than its bounty or left its account below rent. 18 deliberate bugs were planted in the program and the tests caught every one. Curves from version 1.6, in 14 different states, behaved the same after the upgrade. Pipeline's test suite passes on the release build.

What the reviewers did find was in the software around the program, and is fixed there:

| Finding | Status |
|---|---|
| A stranger could make a keeper split its work over several transactions, finish the job themselves and take the bounty. | **Fixed** in Pipeline's SDK and keeper: they prepare accounts first, and still graduate and claim together. |
| A hostile target could pretend to need the same split, and make a keeper that is short of funds work at a loss. | **Fixed** in the keeper: short of funds, it only sends a graduation that claims its bounty in the same transaction. |
| A hostile target could keep the rent a keeper lent it, for a profit of about 0.02 SOL a launch. Possible before this version too. | **Fixed** in the keeper: it lends less than such a launch costs, unless the launch has paid more in fees. A hostile target can still cost a keeper that much. |
| A launch with no deadline that never fills keeps its bounty for good. | **Accepted** and documented. |

The pricing maths didn't change, and its proofs still hold.

## Version 1.6

Version 1.6 went live on mainnet and devnet on 31 December 2026.

### Fixed: a launcher could trap buyers with a reused mint address (high)

**Affected:** versions up to 1.5, including the version on mainnet from 30 to 31 December 2026.

**What was possible.** A new token's mint used to be an ordinary keypair's address. Token-2022 lets a mint be closed and made again at the same address, but token accounts made for the earlier mint survive with their old restrictions. So a dishonest launcher could first make a non-transferable mint at the address, open token accounts for chosen wallets, close the mint, and then launch a normal-looking token there. Those wallets could buy it but never sell, send or redeem it. The same trick on the curve's or the graduated pool's own accounts could stop buys or graduation.

**Was it used?** No launch on mainnet used it. Every curve launched there on the affected version was checked: none of their mints had been closed and made again.

**The fix.** The curve now makes each new token's mint at an address of its own, derived from a one-time key, where no earlier mint can have existed. It also refuses vaults and buyers' accounts that can't send tokens on, which covers launches of existing tokens as far as the program can see: it can't check wallets that receive such a token some other way.

### Reviews

Automated, like the earlier audits; no outside firm has reviewed this version by hand. It covered the changes since 1.5 and then the whole program again.

**Result: no critical, high or medium findings left in the program.** What the reviews found on the way is fixed in the version that is live:

| Finding | Status |
|---|---|
| A graduated pool's own vault could be prepared the same way on an existing token, leaving a pool nobody can buy from. | **Fixed:** `graduate` refuses it, and the curve refunds. |
| A graduated market's Pipeline fee account could be prepared and frozen in advance, so trades there would fail with refunds already closed. | **Fixed:** `graduate` refuses a fee account that can't be paid. |
| A quote whose issuer thaws accounts one by one lets anyone delay graduation by creating the fee account early. | **Accepted.** Trades on the new market would need the same thaw. |
| SOL sent to a published mint *key* blocks that launch. | **Documented.** Publish the mint's address instead. |

**Method.** Pipeline's test suite passes on the exact release build, with the token programs mainnet runs. Beside the earlier fuzzers, new ones attack every step as an outsider and give mints and token accounts a history before the launch; the second finds the bug above by itself on version 1.5. About 80,000 random curve lives, including 10,000 upgraded from 1.5 part way through, turned up nothing on 1.6. The pricing maths didn't change, and its Kani, Z3 and Lean proofs still pass.

## Version 1.5: Stronghold of Security audit before mainnet

A [Stronghold of Security](https://github.com/MetalLegBob/solana-vibes-kit) audit (27 December 2026) of the mainnet candidate: the Pipeline router and this curve, with the strategy interface and `crates/pipeline-curve-math`. It was automated; no outside firm has reviewed this version by hand.

**Method.** Nine independent reviews, two rounds of hypotheses settled with LiteSVM tests through the real router, two independent reviews of the fixes, and a check of all 128 patterns in the audit's catalogue and every instruction. Pipeline's test suite passes against both the token programs its test tool bundles and the ones mainnet runs. The pricing maths is proven with Kani and Z3, and 15,000 random launches were fuzzed.

**Lean proofs (31 December 2026).** [`Curve.lean`](crates/pipeline-curve-math/proofs/Curve.lean) proves the pricing maths for every possible input and for any sequence of trades: the curve can always pay what it owes, nobody can trade quote or tokens out for free, the pool never opens below the curve's final price, and refunds never run out. The proofs are about a line-by-line model of the Rust, which gave the same answers as the compiled code on 386,261 random cases. They cover the maths, not the program's account handling.

**Result: no critical or high findings.** One medium, fixed. The rest are low or informational: fixed, or accepted and documented.

| Severity | Finding | Status |
|---|---|---|
| Medium | **A creator could earn more by missing their own deadline than by graduating.** Launch fees went to the fee recipient at a missed deadline. A launch fee that never decays, with a threshold nobody can reach, also got round the 5% cap on the curve fee. | **Fixed:** they stay in the curve for good. |
| Low | The launch check counted a transfer fee that had already been replaced, and could refuse an honest launch. | **Fixed.** |
| Low | A gift to graduation's escrows added token transfers, which made a keeper's prepared hook accounts stale and could fail after a rent rise. | **Fixed:** gifts stay in the escrows. |
| Low | After a rent rise anyone could sync a wrapped-SOL vault and leave it below the curve's records. | **Fixed** in `graduate`. Before a `redeem` or a claim, top the vault up (see the [README](README.md#refunds)). Until then, an exact completing buy can fall short by the difference, once per rent rise. |
| Low | A creator can still collect launch fees when a **complete** curve misses its 3-day graduation window, by holding their own tokens and redeeming. | **Accepted.** It needs a graduation target that refuses to seed, and the creator chooses the target; a hostile one can already take the whole seed. |
| Informational | The price check's smallest pool was too small at wide tolerances and ignored transfer fees. | **Fixed.** |
| Informational | Nothing on chain checked the account's layout version. | **Fixed:** it is part of what the program checks before it reads a curve. |
| Informational | An existing token whose curve sold nothing by its deadline was locked up for good. | **Fixed:** the leftover recipient can cancel it. One unit still held by a buyer blocks that (documented). |
| Informational | The completing buyer's rounding gain isn't tiny on tokens with very few raw units; gifts that arrive after the first `redeem` stay in the curve. | **Documented.** |

## Version 1.4: Stronghold of Security audit of version 1.3 and the router

A [Stronghold of Security](https://github.com/MetalLegBob/solana-vibes-kit) audit (December 2026) of the Pipeline router and curve version 1.3 together, with the strategy interface and `crates/pipeline-curve-math`. Version 1.4 takes the approved fixes for its curve findings. The curve account's layout and discriminator are unchanged, `Cancelled` is a new last status and `graduate` gains one account, so version 1.3 curves keep working.

**Method.** Eleven context reviewers, including economic-model and composition lenses, produced 90 hypotheses. A novelty check against the earlier audits kept 54, and each was settled with a LiteSVM test through the real Pipeline router where it could be tested. Graduation targets and transfer hooks were treated as arbitrary, possibly hostile code. What the creator chooses (the target, hooks, fees, deadline and quote token) was rated as the creator's choice: damage that flows only from it is low or informational. What a third party can do cheaply to an honest launch was rated highest.

**Result: no critical or high findings.** Across everything in scope, 3 medium, 12 low and 8 informational. The router came through cleanly: no finding lets anyone take a trader's funds, Pipeline's fees or another strategy's liquidity through it. The findings below are the curve's. Each code fix has a test in Pipeline's test suite, through the real router, beside the honest path. The one exception is the fee-account check on a third or fourth mint (H013), which no test target can reach at graduation; its token and quote halves are tested.

### Medium findings

| Id | Finding | Fix |
|---|---|---|
| H015 | **One lamport could force a refund.** Graduation seeded whatever the vaults held, so a gift to a completed curve's quote vault (one lamport of wrapped SOL, then a permissionless sync) raised the opening price above the price the launch check had offered. A target that accepts only a range then refused every graduation, and after 3 days the curve refunded. | **Fixed.** Graduation seeds from the curve's records: quote `min(raised + launch fees, quote vault − creator fees) − reward`, tokens `min(token vault, total_supply − sold) − unclaimed allocation`. Gifts can't change the seed. After graduation, every quote unit left in the vault, gifts included, goes to the fee recipient; token gifts join the leftover. |
| H016 | **The gift paid for itself.** At one average refund rate, a holder of 81% of the tokens sold who sent that lamport got back 23.7 SOL more than they paid, and a later buyer 24.4 SOL less. | **Fixed** by removing the trigger (H015). The average rate itself is accepted, as before. |
| H001 | **A buy just before a deadline could take earlier holders' refunds.** The first `redeem` after a deadline shared the whole vault, launch fees and gifts included, between the tokens sold, while trading stayed open until the second before. With launch fees in the vault the rate could be above the curve's ask: a buy one second before the deadline redeemed for 19.5% more than it cost, out of the earlier holders' refunds. | **Fixed.** A curve that reaches its deadline refunds the quote raised only, so the rate is the average price paid, never above a last-second buy's price. Launch fees and gifts go to the fee recipient, who can claim them once the deadline has passed, before or after anyone redeems (version 1.5 changed that: launch fees stay in the curve). A curve whose graduation window closes still refunds everything in the vault but the creator's fees. |

### Low findings

| Id | Finding | Status |
|---|---|---|
| H006 | A target that lets a market state address recur could graduate into an address Pipeline had already recorded. Router records are permanent, so the new market could never be registered, and refunds were closed. | **Fixed:** `graduate` takes the router's record address for the new market, `["market", target, new_market_state]`, and refuses unless it holds no data (`MarketAlreadyRecorded`). |
| H011 | An existing-token curve waiting for funds had no exit. Deposits were locked for good if the curve could never open: a version 1.2 curve whose mint has an extension 1.3 refuses, or a transfer-fee token funded in several parts (each part's fee rounds up, so the vault ends short of `total_supply` with the whole supply inside). | **Fixed:** `cancel_launch`, signed by the leftover recipient, moves every deposit to a token account of the mint and sets the curve to `Cancelled`. Nobody can have bought before opening; depositors trust the leftover recipient, which is documented. |
| H019 | The launch check used the quote's transfer fee at the launch epoch, so a higher fee already scheduled delivered 2% less at graduation than was checked. | **Fixed:** the check offers each side after the higher of the mint's current and scheduled fee. |
| H023 | A target that is also the token's or the quote's transfer-hook program passed the read-only check but could never take the seed: the runtime refuses the hook re-entering the target. | **Fixed:** refused at launch (`TargetIsTransferHook`). A hook authority can still point the hook at the target later, an accepted issuer power. |
| H040 | A hook whose extra accounts depend on the amount went stale after a one-unit gift, so graduation became a race against donors. | **Fixed** with H015: the amounts no longer depend on gifts. |
| H045 | On an existing token, the pool tokens the graduation reward's quote would have been paired with went to the leftover recipient, so a creator who was both took about twice the reward's 1% cap (1.98% of the threshold in the test). | **Fixed:** those tokens stay in the curve for good, as on a new token, where they are burned. |
| H076 | A wrapped-SOL account's rent reserve is fixed when it is created, so if rent rises (a pending runtime proposal), draining a curve's quote vault fails. That would block graduation of every fee-free SOL curve, the last `redeem` and `claim_creator_fees`. | **Fixed** for `graduate`, which tops the vault up from the caller. Documented for the last `redeem` and `claim_creator_fees`: send the vault the shortfall first. |
| H017 | Launch fees join the seed, so a launch with launch fees opens above the checked price, and a target with an upper bound can refuse. | **Accepted and documented.** Launch fees still go into the pool; targets must accept any seed at least as large as the checked one, at the checked price or above. |
| H084 | The strategy guide told target authors that graduation offers the checked seed's price, which led them toward bounded targets that any drift refuses. | **Documented:** Pipeline's strategy guide and this README now tell targets to accept any seed at least as large as the checked one, with no maximum, range or price band. |
| H021 | A target whose check answers `Ok` without looking (a native program that accepts any unknown instruction, possibly immutable) passes the launch check. In the test the launcher bought first and, after the refund, made 197.5%. | **Accepted and documented.** Only the creator chooses the target. A required positive acknowledgement was not adopted. |
| H046 | Until the second before a deadline a holder can sell back at the curve's bid, which can be well above the refund rate, so holders who sell first do better than those who wait for the refund. | **Accepted and documented.** No on-chain change removes this while the curve trades both ways. "The same rate" now means the same among those who redeem. |

### Informational

| Id | Finding | Status |
|---|---|---|
| H085 | The docs promised that a launch its target would refuse never raises money. The check only shows that the target accepts one seed. | **Documented:** the README's "What the launch check shows" lists what can still end in a refund. |
| H013 | The router refuses a market vault that is the market's own fee account, but graduation didn't check that for a third or fourth mint, so a hostile target could graduate into a market the router won't record. | **Fixed:** refused for every mint but the token and the quote (`VaultIsFeeAccount`); those two were already refused by the vault-holder check. |
| H018 | An exact-out completion leaves a few tokens unsold, so the seed's price is very slightly below the checked one. | **Documented** for target authors. |
| H028 | An existing token's launch check can be months old when its curve opens. | **Documented;** `cancel_launch` gives such a launch an exit. |
| H080 | A mint with a close authority and a supply of 0 (at launch, or burned to 0 before funding) can be closed and recreated with other decimals or a higher transfer fee before the curve opens, making the launch check stale. The README's "useless while the supply is nonzero" was too broad. | **Documented** and corrected. A mint launched with a supply of 0 can be cancelled. |

### Found along the way

- **Metadata totalling 37 bytes couldn't launch.** Token-2022 pads a mint whose length would equal a multisig's (355 bytes) by two bytes, and the curve didn't fund them. **Fixed.**
- **Pools too small for the price check.** With gifts out of the seed, nothing can rescue a pool so small that the price check's rounding alone fails it, so such a launch could only refund. **Fixed:** with the check on, a launch is refused unless each side of the least pool is at least `20,000,000 / price_tolerance_bps` raw units, rounded up: 200,000 at the default 1% (`PoolTooSmallForPriceCheck`).
- **A version 1.2 curve keeps version 1.2's issuer limit.** Version 1.3's existing-token checks run at setup and opening only, so a 1.2 curve that had already opened while its mint kept a mint authority still lets the issuer mint and redeem first, within the cap. **Documented.**
- **Limits the launch check can't see:** seeding's call depth, compute and the 64-entry instruction trace (a hook that makes 7 or more calls per transfer can't graduate into the example pool), and a hook that refuses only the transfer into graduation's escrow. **Accepted and documented**, as the creator's or the hook authority's choices.
- **The 3-day window and the deadline are cluster clock time,** so an outage shortens the window. **Documented.**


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

