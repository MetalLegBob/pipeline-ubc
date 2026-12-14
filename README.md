# Pipeline UBC: a universal bonding curve

A bonding curve for [Pipeline](https://github.com/MetalLegBob/pipeline), the permissionless router for experimental Solana markets. Launch any token on a curve, let people buy and sell it, and when the curve has raised its target, graduate it into **any AMM registered with Pipeline**. The new pool opens at exactly the curve's final price, and graduation checks that with the new pool's own quotes.

- **Any token.** A new Token-2022 token created at launch, or an existing SPL or Token-2022 token whose supply is fixed and that nobody can freeze or seize, including ones with a fixed transfer fee or a transfer hook.
- **Any quote token.** SOL by default, or any other mint.
- **Any graduation target.** Every registered Pipeline strategy that implements `pipeline_seed_liquidity` and `pipeline_check_seed` can receive a graduation. The launch asks the target whether it would accept the seed, so a launch that could never graduate fails at once.
- **Refunds instead of stuck funds.** If a completed curve isn't graduated within 3 days, or a curve with a deadline hasn't completed by it, holders return their tokens and everyone gets the same share of the quote raised: the average price paid.
- **Your split.** Choose the share sold on the curve and the share seeded into the pool; the rest is the creator allocation, locked until graduation and vesting to a wallet you name. Launches whose numbers can't work are refused.
- **Every trade is a normal Pipeline swap**, so desks, charts, bots and the hosted Pipeline API see a launch from its first trade, with no curve-specific code.

**Status: version 1.3, live on devnet.** Not on mainnet yet.

> **Strategy developers: graduation targets must now implement `pipeline_check_seed`.** Since version 1.3, every launch calls its target's read-only `pipeline_check_seed`, and a launch into a target without it fails. See [Make your AMM a graduation target](#make-your-amm-a-graduation-target).

| | Address |
|---|---|
| Curve program | [`ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb`](https://orbmarkets.io/address/ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb/history?cluster=devnet) |
| Pipeline router | [`PiPEf4fFBpYXCtgfiWgVWzZNXnq2wZ7bnXidJCTwf34`](https://orbmarkets.io/address/PiPEf4fFBpYXCtgfiWgVWzZNXnq2wZ7bnXidJCTwf34/history?cluster=devnet) |
| Pipeline's example constant-product pool (a graduation target) | [`yRptCdde1du1JYR2DcNFtLC1fkp5Asd6rE3XSvZoUFx`](https://orbmarkets.io/address/yRptCdde1du1JYR2DcNFtLC1fkp5Asd6rE3XSvZoUFx/history?cluster=devnet) |

## Repository

| Path | What |
|---|---|
| `programs/bonding-curve` | The curve program (Anchor 1.2.2, sBPF v3) |
| `crates/pipeline-curve-math` | Its pricing maths: the split solver, buys and sells, graduation amounts, the price check and refund payouts. Shared by the program and off-chain clients, with property tests |

Rust and TypeScript client helpers (launch and graduation builders, account decoders) will be published separately. Until then, the layouts below are everything a client needs, and Pipeline's SDK quotes and trades a curve like any other market.

## Launching

A launch is one call to the router's `create_market` with the curve as the strategy and the curve's `InitParams` (Borsh) as setup data. Then call the router's `init_fee_account` for both mints, in a second transaction: a new-token launch nearly fills a transaction by itself (about 1,160 to 1,210 of 1,232 bytes, depending on the metadata, with a compute-limit instruction). Each extra account for the target's check adds 33 bytes, and long target seed data adds its length, so some launches don't fit a legacy transaction. Send those as a v0 transaction through an address lookup table, such as the market's own table that the router records.

**The launch checks its target.** The curve refuses a target that isn't a deployed program registered with Pipeline (`WrongAccount` / `TargetNotRegistered`). Then it calls the target's read-only `pipeline_check_seed` with the launch's `target_seed_data` and the least seed graduation can offer: the quote and tokens graduation would seed if the curve completed at exactly its threshold, less any transfer fee on the way into the escrows. If the target refuses, or doesn't implement the instruction, the launch fails with the target's error. So a launch its target would refuse never raises money only to refund it. What exists only at graduation (the escrows, the new market's address, the payer's SOL) can't be checked at launch, and an upgradeable target can still change its mind later; graduation's own checks and refunds cover those.

Two kinds of launch:

- **A new token** (`Launch::NewMint { decimals, name, symbol, uri, metadata_authority }`). The mint is a fresh keypair that signs the transaction. Setup creates a Token-2022 mint with its name (up to 32 bytes), symbol (10) and URI (128) stored in the mint itself, mints the whole supply into the curve and removes the mint authority. There is never a freeze authority. The metadata can be frozen (`metadata_authority: None`) or left updatable by a key you name. The curve lives at `["curve", mint]`.
- **An existing token** (`Launch::ExistingMint { leftover_recipient }`). An SPL or Token-2022 token that nobody can create, seize or freeze units of. The curve lives at `["curve", mint, quote_mint, sha256(init data)]`, so nobody can take over a launch's address with other parameters or another quote token. It stays closed until `fund_curve` has deposited the whole supply; it opens then, and its deadline counts from then. Tokens left over at graduation are owed to `leftover_recipient`, who claims them with `claim_leftover`.

**Which existing tokens can launch.** Checked at setup and again when the curve opens; otherwise the launch fails with `UnsafeExistingMint`:

- no mint authority and no freeze authority;
- Token-2022 extensions only from: metadata pointer and metadata, group and member pointers and records, interest-bearing and scaled-UI configuration (display only), mint close authority (useless while the supply is nonzero), a transfer hook (see below), and a transfer fee with no configuration or withdrawal authority and no change still to come (its newer fee already in force, or the same as the older one). Anything else is refused: permanent delegate, pausable, non-transferable, default account state, the confidential extensions and any unknown extension;
- the curve holds the whole supply: it opens only when its vault holds exactly `total_supply`, and that plus the transfer fees withheld in its vault or the mint (which nobody can withdraw) equals the mint's supply. A deposit that brings the vault to `total_supply` or past it fails unless both hold. For a transfer-fee token, set `total_supply` to exactly what lands in the vault after the fee.

So units the curve never sold can't be sold back to it or redeemed against its buyers' quote.

**Transfer hooks are allowed, and flagged.** A hook program decides every transfer of the token, so it can refuse holders' transfers at any time, including after graduation, when refunds are closed. Such tokens may launch anyway, for developers' flexibility. Pipeline's hosted API and SDK flag every hooked mint: `transfer-hook` (every transfer calls a hook program, which can refuse it) and `transfer-hook-authority` (someone can change the hook program). A hooked token needs its hook's extra accounts on every transfer: swaps, `fund_curve`, claims, `redeem` and graduation.

**`InitParams`**, in Borsh order:

| Field | Type | Default launch | Meaning |
|---|---|---|---|
| `launch` | `Launch` | new token, 6 decimals | See above |
| `total_supply` | u64 | 1,000,000,000 tokens | Tokens in the launch, including the creator allocation |
| `sold_bps` | u16 | 7,931 | Share of the supply sold on the curve |
| `pool_bps` | u16 | 2,069 | Share seeded into the graduated pool. Must be below `sold_bps` |
| `graduation_threshold` | u64 | 85 SOL | Quote to raise, after fees, before the curve completes. With the split, it sets the starting price and the steepness. 20 times it must fit in 64 bits (`BadInitData`): at the highest combined fee (95%) buyers pay 20 times the threshold, all held in one quote vault |
| `curve_fee_bps` | u16 | 50 | The creator's fee on every curve trade, in the quote token. At most 500 (5%) |
| `fee_recipient` | Pubkey | the creator | Receives the curve fee |
| `allocation_owner` | Pubkey | the creator | Owns the creator allocation: whatever the sold and pool shares don't take. Nothing is claimable before graduation, and the allocation is forfeited if the curve refunds |
| `vest_seconds` | i64 | 0 | 0 unlocks the whole allocation at graduation; otherwise it unlocks linearly over this long from graduation |
| `launch_fee_bps` | u16 | 0 | Optional anti-sniper fee, at most 9,000, falling linearly to 0 from when trading opens. Proceeds go into the graduated pool, not to the creator |
| `launch_fee_slots` | u64 | 0 | Slots the launch fee takes to reach 0 |
| `trading_delay_slots` | u64 | 0 | Delays the first trade |
| `deadline_seconds` | i64 | 0 (none) | If the curve hasn't completed this long after it opened, trading stops and it refunds |
| `target_program` | Pubkey | the example pool | Where it graduates: a registered Pipeline strategy that implements `pipeline_seed_liquidity` and `pipeline_check_seed`, and whose check accepts the seed data, or the launch fails. If it hasn't graduated 3 days after completion, the curve refunds |
| `target_seed_data` | bytes | 2-byte fee | The target's `pipeline_seed_liquidity` data, at most 256 bytes. Checked at launch by the target's `pipeline_check_seed` |
| `lp_policy` | `LpPolicy` | `Locked` | What happens to LP the target issues: `Locked` (held by `["lp", curve]`, which nothing can move), `Burn`, or `Creator(wallet)` |
| `graduation_reward` | u64 | 0 | Paid in the quote token to whoever runs `graduate`. A keeper tip: at most 1% of the threshold |
| `price_tolerance_bps` | u16 | 100 | How far the graduated pool's mid price may be from the price the curve offered it: 1 to 10,000 (0 is refused). 10,000 turns the check off |

**Setup accounts** (the strategy accounts of `create_market`, after the router's four fixed accounts): token mint (a fresh keypair signing, for a new token), quote mint, the curve's token vault and quote vault (its associated token accounts), the token program, the quote token program, the associated token program, the target program, and the target's Pipeline registration (`["strategy", target]` under the router). After those, any extra accounts the target's `pipeline_check_seed` reads. Most targets need none. The curve passes them on read-only and not signing, whatever the transaction marks them.

### The split

The curve is constant product over virtual reserves. The program derives it from your split so that the pool opens at exactly the curve's final price. With `S` tokens sold, `P` seeded into the pool and `T` the threshold:

- the virtual quote is `V = P·T / (S − P)`, rounded up;
- the virtual token reserve is `S + P·(V + T) / T`, rounded down;
- the starting price is `V / virtual tokens`, and the final price `T / P`.

Both roundings favour the curve, so the final price is never below `T / P` and the pool never opens below it. With the defaults this gives pump.fun's familiar numbers: 793.1M tokens sold, 206.9M seeded, a starting market cap of about 28 SOL.

A launch is refused with `BadSplit` when the shares add up to more than 100%, when the pool would get as many tokens as are sold or more (a constant-product curve can't hand off continuously to such a pool), when the pool share or threshold rounds to nothing, when the virtual reserves don't fit in 64 bits, when the virtual quote would be below 1,000 units (such thin shapes hand the completing buyer an outsized share of the raise), or when a completed curve couldn't graduate. Example: selling 45%, seeding 30% and allocating 25% to the team works; selling 30% and seeding 40% doesn't.

## Trading

The curve is an ordinary Pipeline market with two mints: the token (index 0) and the quote (index 1). Exact-in and exact-out, buys and sells, through the router only (the curve checks the router's market signer).

- **Price:** `(V + raised) × (virtual_tokens − sold)` stays constant. The curve fee comes on top: from the input on buys, from the output on sells. Pipeline's 0.25% applies as on every swap.
- **The last buy** is filled only up to the threshold, and the rest is refunded. The curve then completes, and trading stops until it graduates.
- **A deadline** closes trading at the deadline second if the curve hasn't completed; quotes and swaps then fail with `TradingClosed`.
- **Sells** are limited to what the curve has sold.
- **The trader's accounts can't be the curve's own vaults** (`WrongAccount`): a transfer from a vault to itself moves nothing, yet the curve would record the payment. The same holds for claim and redeem destinations, a redeem's source and the graduation reward account.

## Graduating

`graduate(max_rent_lamports, hook_accounts, buy_quote_accounts, sell_quote_accounts, market_info_accounts)` is permissionless once the curve is complete, for 3 days. From 3 days after completion it fails with `GraduationClosed`, and the curve refunds. It:

1. checks the target is a registered Pipeline strategy;
2. works out the pool's amounts: all the quote except creator fees and the reward (the amount raised plus any launch fees), and as many tokens as that quote buys at the final price;
3. moves those amounts into two escrows owned by `["seed", curve]`;
4. lends the target up to `max_rent_lamports` of the caller's SOL through `["rent", curve]`;
5. calls the target's `pipeline_seed_liquidity`, offering those amounts;
6. checks the target created the market state (which can't be one of the curve's own signing addresses), took the whole of what was seeded into each escrow (`TargetFailed`), and left the rent payer a plain system account;
7. **binds the new market to the target's own description of it:** it calls the target's `pipeline_market_info` on the new market, followed by any market-info accounts, decoded as the router does (a plain one or one that also declares a fee mint). It must pass the router's own checks, so the market can always be registered: 2 to 4 distinct mints, a vault for each, and any declared fee mint among them (`BadMarketInfo`). It finds the token and the quote among the mints, in any order and alongside any mints the target adds. Each vault the target declares for them must be one of the target's accounts, an initialised token account of that mint, and **held by the new market state**: its owner is the market state, with no delegate and no close authority (`VaultOwnedByWallet`). It must have received the seed (`SeedNotDelivered`); transfer fees withheld in the vault during seeding count towards it, up to the mint's uncapped rate. The price check must read those same vaults, and no other token account of the two mints may appear in its quote accounts (`WrongQuoteVault`);
8. **checks the new pool's price** (below);
9. returns anything left in the escrows, pays the reward, burns leftover tokens (new tokens) or records them as owed (existing tokens), and returns the unspent rent SOL.

Then record the new market with the router's `register_existing_market` (with the same market-info accounts, if any), and `init_fee_account` for each of its mints. Anyone can do this later, but do it in the same transaction, so the market is complete and tradable from its first block. For the example pool all four instructions fit in one legacy transaction (about 1,195 of 1,232 bytes). Targets with more accounts, more mints or hooked tokens need a v0 transaction with an address lookup table.

**Accounts:** caller (signer), curve, token mint, quote mint, token vault, quote vault, token program, quote token program, seed authority `["seed", curve]`, token escrow and quote escrow (the seed authority's associated token accounts), rent payer `["rent", curve]`, LP recipient, reward account (the caller's quote token account, not the curve's vault), target program, the target's Pipeline registration (`["strategy", target]` under the router), the new market state, the associated token program and the system program. After those:

1. the target's own seed accounts, which must include the new market's vaults, ending with `hook_accounts` transfer-hook accounts;
2. `buy_quote_accounts` and `sell_quote_accounts` accounts for the price check (none with a tolerance of 10,000);
3. `market_info_accounts` accounts, passed read-only to the target's `pipeline_market_info` after the new market state, for targets whose market info reads more than its state. Most targets need none.

### The price check

After seeding, `graduate` asks the new pool for a small buy and a small sell through its own `pipeline_quote` (0.1% of what was seeded, at least one unit each). Their geometric mean is the pool's mid price, which cancels a symmetric pool fee. It must be within `price_tolerance_bps` of the price the curve offered: the quote ÷ the tokens that reached the new market's vaults (the seed less the transfer fees withheld on its way in), so unequal transfer fees on the two mints don't fail an honest pool. Otherwise the whole graduation reverts with `PoolOffPrice`. The comparison is exact integer maths.

It proves that the new market quotes the offered price, within the tolerance, for two small trades. It catches a target that opens off-price or prices buys and sells unevenly. That the market holds what it was offered comes from the earlier steps (the whole seed taken, and delivered to vaults the market state holds), not from the quotes. It doesn't prove the pool's depth, and it can't catch a target whose quotes misreport its pool. A tolerance of 10,000 skips it, so a target without a working quote can still be graduated into: the creator's choice.

**If graduation can't happen, the curve refunds.** A target that is broken or upgraded since launch, or a pool too small for the probes' rounding, can make graduation fail. The raise is never locked: 3 days after completion, refunds open.

The quote accounts for each probe are the fixed trade accounts (the new market's router market signer, market state, mints and token programs; the trader accounts may be placeholders) followed by whatever the target's `pipeline_resolve_accounts` lists for that trade. For the example pool that is just the output vault. The probes use the mint indices the target's market info declares.

**What a target can and can't do:** it only ever receives the escrows and the bounded rent SOL. It must take the whole seed, and the seed must land in the vaults it declares for the new market, held by the new market state, so a caller's choice of accounts can't redirect the pool to a wallet or to a program address of its own. It never touches the curve's own vaults, so creator fees and the unclaimed allocation are out of reach. Choosing the target is the creator's decision.

## Refunds

Refunds open when a complete curve hasn't graduated 3 days after completion, or when a curve with a deadline hasn't completed by it. Then any holder calls `redeem(amount)` directly on the curve program (no Pipeline fee; it isn't a trade).

- **The first `redeem` fixes the rate for good:** the refund pool is the quote vault less the creator's unclaimed curve fees (so the raise, launch fees and anything donated), shared between the tokens the curve sold. The curve's status becomes `Refunding`.
- **Each `redeem`** moves `amount` tokens into the curve, measures what arrived (`r`, less for a token with a transfer fee) and pays `floor(r × pool ÷ sold)` of the quote token. Everyone gets the same rate whenever they redeem, and redemptions in any order and size never pay out more than the pool. A redemption worth nothing fails (`NothingToRedeem`), and the tokens redeemed never exceed the tokens sold (`RedemptionsExceedSold`).
- **What stays behind:** redeemed tokens, unsold tokens, the pool's share and the forfeited creator allocation stay in the curve's vault for good; nothing can move them. No graduation reward is paid. The fee recipient can still claim the curve fees it earned.

**Accounts:** holder (signer), curve, token mint, quote mint, token vault, quote vault, the holder's token account, the destination quote account (neither may be the curve's vaults), the token program and the quote token program, then any transfer-hook accounts (used for both transfers).

## Custom actions

Fee-free, called directly on the curve program.

| Action | Signer | Does |
|---|---|---|
| `fund_curve(amount)` | Anyone | Existing tokens: deposits tokens, and opens the curve once it holds the whole supply |
| `graduate(...)` | Anyone | See above |
| `redeem(amount)` | Any holder | See above |
| `claim_creator_fees` | `fee_recipient` | Withdraws the curve fees collected so far |
| `set_fee_recipient(new)` | `fee_recipient` | Changes the recipient |
| `claim_allocation` | `allocation_owner` | Withdraws the unlocked part of the creator allocation (nothing before graduation) |
| `claim_leftover` | `leftover_recipient` | Existing tokens: withdraws the tokens left over at graduation |

A claim's destination can't be the curve's own vault (`WrongAccount`). For a hooked token or quote mint, the claims and `redeem` take its hook accounts after their own.

## Make your AMM a graduation target

Implement two of Pipeline's optional entry points (see the [strategy guide](https://github.com/MetalLegBob/pipeline/blob/main/docs/STRATEGY-GUIDE.md#9-optional-accepting-graduations)): `pipeline_seed_liquidity`, which creates and funds the new market at graduation, and its read-only companion `pipeline_check_seed`, which the curve calls at launch. Every launch can then graduate into your AMM. A launch into a target without `pipeline_check_seed` fails.

**`pipeline_seed_liquidity`.** Derive the new market's address from the seeder, take the whole of the offered amounts, open at the price they imply, and make sure your `pipeline_quote` and `pipeline_market_info` work on the new market so graduation's checks pass. **Validate every account you write to or price from** (vaults, LP accounts, resolved accounts) against your market state and mints: everything after the per-mint accounts is chosen by whoever calls `graduate`, not by the launch creator. Create the new market state with transfer + allocate + assign (as Anchor's `init` does) rather than a plain `CreateAccount`, so a rent-exempt pre-fund of its address can't block it. Hold the new market's vaults with the new market state itself: each vault's token-account owner must be the market state, with no delegate and no close authority. Never declare accounts the caller names. Your market info must pass the router's checks (2 to 4 distinct mints, a vault for each, any fee mint among them). List the mints in any order, and add mints of your own if your design needs them: the curve finds the token and the quote by address. If your market info reads more than the market state, the caller passes those accounts as `market_info_accounts`. During graduation the curve calls your `pipeline_quote` with every account read-only, no trader, empty `extra`, exact-in, and the mint indices your market info declares.

**`pipeline_check_seed`** ([guide](https://github.com/MetalLegBob/pipeline/blob/main/docs/STRATEGY-GUIDE.md#pipeline_check_seed-required-of-graduation-targets)). Discriminator `sha256("global:pipeline_check_seed")[..8]` (`pipeline_strategy_interface::discriminator::CHECK_SEED`, from version 0.1.2 of the crate). Its argument is the same `SeedRequest { amounts, data }` that `pipeline_seed_liquidity` would get. It answers one question: would `pipeline_seed_liquidity` with this request and these mints be accepted? Return `Ok` for yes; any error is the refusal, and the launch fails with your error.

| Index | Account |
|---|---|
| 0 | Mint 0 (the token) |
| 1 | Mint 0's token program |
| 2 | Mint 1 (the quote) |
| 3 | Mint 1's token program |
| 4… | Any extra accounts the launcher passes, for a check that reads more |

Every account is read-only and nothing signs. The curve passes the launch's `target_seed_data` and the least it can offer at graduation; graduation offers at least as much quote, with tokens at the same price. The check must agree with `pipeline_seed_liquidity`: refuse whatever it would refuse for this request, these mints and these token programs, and accept whatever it would accept. The simple way is one validation function called from both. It can only check what exists at launch, so it writes nothing and expects no signer. A check that accepts a seed its seeding then refuses leaves the launch to refund its buyers at one average price once the graduation window closes, so keep the two in step when you upgrade.

Pipeline's example constant-product strategy is the reference implementation (about 80 lines for both entry points).

## Costs and limits

| Step | Compute units |
|---|---|
| Launch a new token, with fee accounts | about 181,000, plus the target's `pipeline_check_seed` (about 2,600 for the example pool) |
| Buy through the router, with SOL wrapping and account creation | about 86,000–90,000 |
| Graduate into the example pool, with the price check | about 190,000 (165,000 with the check off); up to about 240,000, depending on the addresses' PDA searches |
| Graduate, register and add both fee accounts in one transaction | about 265,000 |

Set the compute limit explicitly: graduation can exceed the default of 200,000 per instruction, and the target's own seeding comes on top (an outside three-mint target used about 215,000). 400,000 is a safe limit. During graduation the call depth is curve → target → token program → transfer hook, which fits but leaves no room if the target calls further programs with hooked tokens.

Transaction size: a new-token launch takes about 1,160–1,210 of the 1,232 bytes of a legacy transaction. Extra check accounts (33 bytes each), or large target seed data (around 100 bytes or more) with long token metadata, push it over; then use a v0 transaction with an address lookup table. A graduation with a legacy transaction stops fitting past about 7 transfer-hook extra accounts with one hooked mint, or 3 each with both hooked; with a lookup table it works up to 15 per hooked mint.

## Known behaviour

- **The completing buy takes the rounding drift.** Rounding favours the curve on every trade, and the last buy lands exactly on the threshold, so it absorbs a few units per earlier trade.
- **Launch fees or donations make the pool open a little above the final price**, because the pool gets more quote than the reserved tokens can match (for example, 5 SOL of launch fees with the defaults gives about 6%).
- **A token with a transfer fee pays it twice on the way to the pool** (curve to escrow, escrow to pool), so the pool opens up to two fees away from the curve's final price. The price check measures what reached the pool, so this doesn't fail it.
- **One average refund rate.** Every holder who redeems gets the average price paid across the curve, which favours early buyers, who paid less, over late ones.
- **A transfer-fee token leaves part of the refund pool unredeemable.** The tokens pay the fee when bought out of the curve and again when redeemed into it, so holders can return fewer tokens than the curve sold, and the quote for the difference is never paid out.
- **A transfer hook can trap holders.** An existing token's hook program can refuse any transfer, including every sale after graduation, when refunds are closed. Such tokens may launch; Pipeline's API and SDK flag them (`transfer-hook`, `transfer-hook-authority`).
- **The target is checked at launch, not bound.** An upgradeable target can change its mind after launch, and what only exists at graduation (the escrows, the new market's address, the caller's SOL) can't be checked earlier. Graduation's own checks and refunds cover those.
- **A published vanity mint can be blocked** by sending SOL to its address first; the creator then uses another mint keypair.
- **An existing-token curve that is never fully funded never opens,** and neither does one funded past `total_supply` or missing part of the mint's supply. Tokens sent to it stay there.
- **Anyone who can make graduation fail for 3 days can force a refund**, for example by occupying the target's market for the pair at a bad price, on a target that reuses existing markets. Buyers get their money back, so this is griefing, not theft. Targets that create a fresh market for each curve avoid it.
- **A graduation target can keep the caller's rent SOL** (up to `max_rent_lamports`). Keepers should simulate first and keep it small.
- **A quote token's issuer powers reach every curve quoted in it.** A permanent delegate, freeze or pause authority on the quote token can drain or halt those curves. Choose quote tokens accordingly; Pipeline's SDK and API show these powers as flags.
- **Rounding dust** from the split is at most 2 units; it joins the pool's tokens.

## Reviews

Version 1 of the curve went through three internal review rounds and a Stronghold of Security audit. Every finding is fixed and covered by a regression test: transfer-fee tokens at graduation, launch-address takeover, fallback data, launch-fee timing, pre-funded pools, allocation timing, overflow edge cases, a leftover recipient blocking graduation, dust trades, launches that could complete but never graduate, and a 64-bit truncation in the graduation amounts. Randomised invariant runs check that the quote vault always reconciles, supply reconciles at graduation, no trader or group of traders gets back more than they paid, exact-out agrees with exact-in, and the graduated pool never opens below the curve's final price. These tests run against the real Pipeline router in Pipeline's own test suite; the pricing maths' property tests are in this repository.

Version 1.1 (the creator-chosen split, the price check and a reserve share since removed) then had its own curve-only Stronghold of Security audit: no critical or high findings, three medium and seven low. All are fixed or documented. Version 1.2 replaced the fallback target with refunds, added the optional deadline, locked the creator allocation until graduation, removed the reserve share and reduced graduation's heap use, with new regression, randomised and formal tests.

Version 1.3 takes the fixes from the HackHack audit of version 1.2 and from an independent review: a target must take the whole seed into vaults held by the new market state, with market info the router accepts; the price check allows for transfer fees; existing tokens must have a fixed, fully held supply that nobody can freeze or seize; the curve's own vaults can't be the other side of a transfer; and thresholds must leave room for the largest fees. It also checks the target at launch, after an outside target's developer reported that a launch into a target that would refuse its seed still raised money, only to refund it. One average refund rate and the quote a transfer-fee token leaves unredeemable are accepted. Each fix is reproduced against the fixed program through the real router in Pipeline's test suite. See [`AUDIT.md`](AUDIT.md) for both audits.

## Build and test

You need Rust (the version in `rust-toolchain.toml` is selected automatically) and `cargo-build-sbf` 4.4 or later for sBPF v3.

```sh
cargo install cargo-build-sbf --version 4.6.0 --locked
cargo build-sbf --manifest-path programs/bonding-curve/Cargo.toml   # -> target/deploy/bonding_curve.so
cargo test -p pipeline-curve-math                                    # pricing maths and property tests
```

Keypairs are never committed: `scripts/check-no-keypairs.sh` and the pre-commit hook (`git config core.hooksPath .githooks`) enforce it.

## Licence

Apache-2.0. See [`LICENSE`](LICENSE).
