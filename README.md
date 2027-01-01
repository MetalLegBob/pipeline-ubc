# Pipeline UBC: a universal bonding curve

A bonding curve for [Pipeline](https://github.com/MetalLegBob/pipeline), the permissionless router for experimental Solana markets. Launch any token on a curve, let people buy and sell it, and when the curve has raised its target, graduate it into **any AMM registered with Pipeline**. The new pool opens at exactly the curve's final price, and graduation checks that with the new pool's own quotes.

- **Any token.** A new Token-2022 token created at launch, or an existing SPL or Token-2022 token whose supply is fixed and that nobody can freeze or seize, including ones with a fixed transfer fee or a transfer hook.
- **Any quote token.** SOL by default, or any other mint.
- **Any graduation target.** Every registered Pipeline strategy that implements `pipeline_seed_liquidity` and `pipeline_check_seed` can receive a graduation. The launch asks the target whether it would accept the least seed graduation can offer, so a launch into a target that refuses it fails at once.
- **Refunds instead of stuck funds.** If a completed curve isn't graduated within 3 days, or a curve with a deadline hasn't completed by it, holders return their tokens and everyone who redeems gets the same rate, about the average price paid.
- **Anyone can run a keeper.** Every launch puts up 0.015 SOL for whoever graduates it and sets its new market up ([The bounty](#the-bounty)).
- **Your split.** Choose the share sold on the curve and the share seeded into the pool; the rest is the creator allocation, locked until graduation and vesting to a wallet you name. Launches whose numbers can't work are refused.
- **Every trade is a normal Pipeline swap**, so desks, charts, bots and the hosted Pipeline API see a launch from its first trade, with no curve-specific code. The API also shows each launch's target, progress and refunds ([`graduation`](https://github.com/MetalLegBob/pipeline/blob/main/docs/API.md#graduation)).

**Status: version 1.7, live on mainnet and devnet since 1 January 2027**, at the same address on both. The mainnet program is a [verified build](https://verify.osec.io/status/ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb) of this repository and is still upgradeable. Devnet curves launched before version 1.5 no longer load; pools they had already graduated into are not affected.

> **Version 1.7: launching costs 0.015 SOL more, and graduating pays it.** Nothing else about building either changes. If you cap what a launch may take (`create_market`'s `max_creator_lamports`), leave room for it. If you run a keeper, add `claim_bounty` after the work ([The bounty](#the-bounty)). Curves launched earlier carry on, without a bounty.
>
> **Coming from 1.5? Version 1.6 changed both.** A new token's launch is now signed by a *mint key* instead of the mint, and `graduate` takes two more accounts, so clients built for 1.5 can't launch new tokens or graduate. Launches of existing tokens, trades, claims and refunds are built as before, and curves launched on 1.5 carry on. The [client packages](#repository) build both from version 0.9.0, or see [Launching](#launching) and [Graduating](#graduating) for the accounts, and [What changed in 1.6](#what-changed-in-16).
>
> **Strategy developers: graduation targets must now implement `pipeline_check_seed`.** Since version 1.3, every launch calls its target's read-only `pipeline_check_seed`, and a launch into a target without it fails. See [Make your AMM a graduation target](#make-your-amm-a-graduation-target).
>
> **Accept any seed at least as large as the checked one.** The launch check offers the least seed graduation can offer. Graduation usually offers more, at a higher price when the launch has launch fees, so a target that accepts only a bounded range, a maximum or a price band can refuse at graduation, and the launch then refunds.

| | Mainnet | Devnet |
|---|---|---|
| Curve program | [`ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb`](https://orbmarkets.io/address/ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb/history) | [the same address](https://orbmarkets.io/address/ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb/history?cluster=devnet) |
| Pipeline router | [`PiPEf4fFBpYXCtgfiWgVWzZNXnq2wZ7bnXidJCTwf34`](https://orbmarkets.io/address/PiPEf4fFBpYXCtgfiWgVWzZNXnq2wZ7bnXidJCTwf34/history) | [the same address](https://orbmarkets.io/address/PiPEf4fFBpYXCtgfiWgVWzZNXnq2wZ7bnXidJCTwf34/history?cluster=devnet) |
| [Pipeline CPMM](https://github.com/MetalLegBob/pipeline-cpmm) (a graduation target) | [`PiPEXZ22yHJYUqXQWYdYcd8wZ3gAMEy5FC34eNkUa5X`](https://orbmarkets.io/address/PiPEXZ22yHJYUqXQWYdYcd8wZ3gAMEy5FC34eNkUa5X/history) | [the same address](https://orbmarkets.io/address/PiPEXZ22yHJYUqXQWYdYcd8wZ3gAMEy5FC34eNkUa5X/history?cluster=devnet) |
| Pipeline's example constant-product pool (a graduation target) | | [`yRptCdde1du1JYR2DcNFtLC1fkp5Asd6rE3XSvZoUFx`](https://orbmarkets.io/address/yRptCdde1du1JYR2DcNFtLC1fkp5Asd6rE3XSvZoUFx/history?cluster=devnet) |

## Repository

| Path | What |
|---|---|
| `programs/bonding-curve` | The curve program (Anchor 1.2.2, sBPF v3) |
| `crates/pipeline-curve-math` | Its pricing maths: the split solver, buys and sells, graduation amounts, the price check and refund payouts. Shared by the program and off-chain clients, with property tests and Lean proofs |
| `ERRORS.md` | Every error code the curve returns, with its cause and the instructions that raise it |

**Client packages.** From version 0.9.0, [`@pipeline-sol/sdk`](https://github.com/MetalLegBob/pipeline/blob/main/sdk/ts/README.md#launch-a-token-on-the-bonding-curve) (TypeScript) and [`pipeline-client`](https://github.com/MetalLegBob/pipeline/blob/main/crates/pipeline-client/README.md) (Rust, module `curve`) build every instruction below and decode the curve account; `claim_bounty` and `return_bounty` come with 0.10.0. The layouts below are for writing your own.

## Launching

A launch is one call to the router's `create_market` with the curve as the strategy and the curve's `InitParams` (Borsh) as setup data. Then call the router's `init_fee_account` for both mints, in a second transaction: a new-token launch nearly fills a transaction by itself (up to 1,211 of 1,232 bytes with the longest name, symbol and URI and a compute-limit instruction; a metadata authority adds 32). Each extra account for the target's check adds 33 bytes, and long target seed data adds its length, so some launches don't fit a legacy transaction. Send those as a v0 transaction through an address lookup table, such as the market's own table that the router records.

**The launch checks its target.** The curve refuses a target that isn't a deployed program registered with Pipeline (`WrongAccount` / `TargetNotRegistered`), and a target that is the token's or the quote's transfer-hook program (`TargetIsTransferHook`): seeding runs curve, target, token program, hook, and the runtime refuses the hook re-entering the target, so such a target could never take the seed. Then it calls the target's read-only `pipeline_check_seed` with the launch's `target_seed_data` and the least seed graduation can offer: the quote and tokens graduation would seed if the curve completed at exactly its threshold, each less its transfer fee on the way into the escrows, at the higher of the fee in force and any fee scheduled to take effect later (a fee that has already been replaced doesn't count). If the target refuses, or doesn't implement the instruction, the launch fails with the target's error. That shows the target accepts one seed; it doesn't promise that graduation will succeed (see [What the launch check shows](#what-the-launch-check-shows)).

**It takes 0.015 SOL for the bounty** from the creator's wallet, on top of rent and whatever the quote token is ([The bounty](#the-bounty)).

Two kinds of launch:

- **A new token** (`Launch::NewMint { decimals, name, symbol, uri, metadata_authority }`). A fresh keypair, the *mint key*, signs the transaction. The mint is at `["mint", mint key]` under the curve program, so only the key's holder can launch there. The key makes one mint and is never needed again. Setup creates a Token-2022 mint with its name (up to 32 bytes), symbol (10) and URI (128) stored in the mint itself, mints the whole supply into the curve and removes the mint authority. There is never a freeze authority. The metadata can be frozen (`metadata_authority: None`) or left updatable by a key you name. The curve lives at `["curve", mint]`.
- **An existing token** (`Launch::ExistingMint { leftover_recipient }`). An SPL or Token-2022 token that nobody can create, seize or freeze units of. The curve lives at `["curve", mint, quote_mint, sha256(init data)]`, so nobody can take over a launch's address with other parameters or another quote token. It stays closed until `fund_curve` has deposited the whole supply; it opens then, and its deadline counts from then. Until it opens, `leftover_recipient` can cancel it with `cancel_launch` (below). Tokens left over at graduation are owed to `leftover_recipient`, who claims them with `claim_leftover`.

**Which existing tokens can launch.** Checked at setup and again when the curve opens; otherwise the launch fails with `UnsafeExistingMint`:

- no mint authority and no freeze authority;
- Token-2022 extensions only from: metadata pointer and metadata, group and member pointers and records, interest-bearing and scaled-UI configuration (display only), mint close authority (it can close only a mint whose supply is 0, so it is harmless once the curve has opened holding the whole supply; before that, see below), a transfer hook (see below), and a transfer fee with no configuration or withdrawal authority and no change still to come (its newer fee already in force, or the same as the older one). Anything else is refused: permanent delegate, pausable, non-transferable, default account state, the confidential extensions and any unknown extension;
- the curve holds the whole supply: it opens only when its vault holds exactly `total_supply`, and that plus the transfer fees withheld in its vault or the mint (which nobody can withdraw) equals the mint's supply. A deposit that brings the vault to `total_supply` or past it fails unless both hold. For a transfer-fee token, set `total_supply` to exactly what lands in the vault after the fee, and fund it in one transfer: each transfer's fee is rounded up, so several deposits land less than one deposit of the same total, and the vault can end short of `total_supply` with the whole supply inside. Such a curve can then never open.

So units the curve never sold can't be sold back to it or redeemed against its buyers' quote.

**Token accounts that can't send are refused** (`AccountCannotSend`): one of the curve's own vaults at launch, a buyer's account on every buy, and the new market's token and quote vaults at graduation. Token-2022 marks an account made for a non-transferable mint, and the mark stays on the account even if the mint is closed and made again. The buyer can use another token account. The curve can't check wallets that get the token some other way.

**Cancelling a launch that hasn't opened, or that nobody bought.** `cancel_launch`, signed by `leftover_recipient`, moves everything in the token vault, whoever deposited it, to a token account of the mint the recipient names, and sets the curve to `Cancelled` for good: it can't be funded, traded, graduated or refunded, and tokens sent to it later stay there. The fee recipient can still claim curve fees already earned and any quote sent to the vault. Nobody can have bought from a curve that hasn't opened. Anyone can deposit, though, and the leftover recipient takes the whole vault, so fund only a launch whose leftover recipient you trust with your deposit until the curve opens (it is part of the init data the curve's address commits to, so check it before funding). This is the way out for a launch that can never open: a transfer-fee token funded in parts, a mint that can't pass the opening checks, or a mint launched with a supply of 0. Since version 1.5 the same action also takes the tokens back from a curve that opened but has nothing sold at its deadline. A single unit still held by a buyer stops that, because the curve then refunds instead.

**A mint close authority before opening.** A mint launched with a supply of 0, or burned to 0 before funding, can be closed and recreated at the same address with other decimals or a higher transfer fee. `fund_curve` checks the recreated mint again, so the curve opens only on a mint it accepts, but the launch check spoke for the old mint and can be stale. Only the mint's close authority can do this, and only before anyone trades.

**Transfer hooks are allowed, and flagged.** A hook program decides every transfer of the token, so it can refuse holders' transfers at any time, including after graduation, when refunds are closed. Such tokens may launch anyway, for developers' flexibility. Pipeline's hosted API and SDK flag every hooked mint: `transfer-hook` (every transfer calls a hook program, which can refuse it) and `transfer-hook-authority` (someone can change the hook program). A hooked token needs its hook's extra accounts on every transfer: swaps, `fund_curve`, `cancel_launch`, claims, `redeem` and graduation.

**`InitParams`**, in Borsh order:

| Field | Type | Default launch | Meaning |
|---|---|---|---|
| `launch` | `Launch` | new token, 6 decimals | See above |
| `total_supply` | u64 | 1,000,000,000 tokens | Tokens in the launch, including the creator allocation |
| `sold_bps` | u16 | 7,931 | Share of the supply sold on the curve |
| `pool_bps` | u16 | 2,069 | Share seeded into the graduated pool. Must be below `sold_bps` |
| `graduation_threshold` | u64 | 85 SOL | Quote to raise, after fees, before the curve completes. With the split, it sets the starting price and the steepness. 20 times it must fit in 64 bits (`BadInitData`): at the highest combined fee (95%) buyers pay 20 times the threshold, all held in one quote vault |
| `curve_fee_bps` | u16 | 50 | The creator's fee on every curve trade, in the quote token. At most 1,000 (10%) |
| `fee_recipient` | Pubkey | the creator | Receives the curve fee |
| `allocation_owner` | Pubkey | the creator | Owns the creator allocation: whatever the sold and pool shares don't take. Nothing is claimable before graduation, and the allocation is forfeited if the curve refunds |
| `vest_seconds` | i64 | 0 | 0 unlocks the whole allocation at graduation; otherwise it unlocks linearly over this long from graduation |
| `launch_fee_bps` | u16 | 0 | Optional anti-sniper fee, at most 9,000, and at most 9,500 together with `curve_fee_bps`, falling linearly to 0 from when trading opens. Proceeds go into the graduated pool (raising its opening price), not to the creator. If the curve misses its deadline, they stay in the curve for good and nobody gets them; if it refunds after the graduation window, they are part of the refund pool |
| `launch_fee_slots` | u64 | 0 | Slots the launch fee takes to reach 0 |
| `trading_delay_slots` | u64 | 0 | Delays the first trade |
| `deadline_seconds` | i64 | 0 (none) | If the curve hasn't completed this long after it opened, trading stops and it refunds |
| `target_program` | Pubkey | the example pool | Where it graduates: a registered Pipeline strategy that implements `pipeline_seed_liquidity` and `pipeline_check_seed`, isn't the token's or the quote's transfer-hook program, and whose check accepts the seed data, or the launch fails. If it hasn't graduated 3 days after completion, the curve refunds |
| `target_seed_data` | bytes | 2-byte fee | The target's `pipeline_seed_liquidity` data, at most 256 bytes. Checked at launch by the target's `pipeline_check_seed` |
| `lp_policy` | `LpPolicy` | `Locked` | What happens to LP the target issues: `Locked` (held by `["lp", curve]`, which nothing can move), `Burn`, or `Creator(wallet)` |
| `graduation_reward` | u64 | 0 | Paid in the quote token to whoever runs `graduate`. A keeper tip: at most 1% of the threshold. The pool tokens its quote would have been paired with stay unused (burned for a new token, kept in the curve for good for an existing one), so the reward is worth at most its quote |
| `price_tolerance_bps` | u16 | 100 | How far the graduated pool's mid price may be from the price the curve offered it: 1 to 10,000 (0 is refused). 10,000 turns the check off. Below 10,000, the least pool must be large enough for the check (`PoolTooSmallForPriceCheck`, below) |

**Setup accounts** (the strategy accounts of `create_market`, after the router's four fixed accounts): token mint, quote mint, the curve's token vault and quote vault (its associated token accounts), the token program, the quote token program, the associated token program, the target program, and the target's Pipeline registration (`["strategy", target]` under the router). For a new token, the mint key comes next, signing. After those, any extra accounts the target's `pipeline_check_seed` reads. Most targets need none. The curve passes them on read-only and not signing, whatever the transaction marks them.

### The split

The curve is constant product over virtual reserves. The program derives it from your split so that the pool opens at exactly the curve's final price. With `S` tokens sold, `P` seeded into the pool and `T` the threshold:

- the virtual quote is `V = P·T / (S − P)`, rounded up;
- the virtual token reserve is `S + P·(V + T) / T`, rounded down;
- the starting price is `V / virtual tokens`, and the final price `T / P`.

Both roundings favour the curve, so the final price is never below `T / P` and the pool never opens below it. With the defaults this gives pump.fun's familiar numbers: 793.1M tokens sold, 206.9M seeded, a starting market cap of about 28 SOL.

A launch is refused with `BadSplit` when the shares add up to more than 100%, when the pool would get as many tokens as are sold or more (a constant-product curve can't hand off continuously to such a pool), when the pool share or threshold rounds to nothing, when the virtual reserves don't fit in 64 bits, when the virtual quote would be below 1,000 units (such thin shapes hand the completing buyer an outsized share of the raise), or when a completed curve couldn't graduate. Example: selling 45%, seeding 30% and allocating 25% to the team works; selling 30% and seeding 40% doesn't.

With the price check on (`price_tolerance_bps` below 10,000), a launch is also refused with `PoolTooSmallForPriceCheck` when either side of the least pool (what graduation would seed if the curve completed at exactly its threshold, less the reward and two transfer fees) is below `20,000,000 / price_tolerance_bps` raw units, rounded up, and never below 20,000: 200,000 at the default 1%. The check probes the new pool with 0.1% of each side, and on a smaller pool the rounding of those probes alone can fail every graduation, so the launch could only refund. Widen the tolerance or turn the check off to launch a smaller pool.

### What the launch check shows

The launch check shows one thing: the target accepts the least seed graduation can offer, at exactly the threshold, at the curve's final price, after the higher of each mint's current and scheduled transfer fee. It is read-only, runs once at launch and only sees refusals. It doesn't promise that graduation will succeed:

- **Graduation's seed is usually larger, and its price can differ.** Graduation offers at least the checked amounts. Launch fees go into the pool, so a launch with launch fees opens above the checked price; an exact-out completion can leave a few tokens unsold, so the price is then very slightly lower. Gifts to the curve's vaults don't change the seed (since version 1.4). **Targets must accept any seed at least as large as the checked one, at the checked price or above.** A target that accepts only a bounded range, a maximum or a price band can be pushed out of it, and the launch then refunds.
- **A quote whose transfer fee rises later** delivers less than was checked. That is the quote issuer's power, which the creator accepted by choosing the quote.
- **A target whose check and seeding disagree**, including one upgraded after launch, can refuse at graduation.
- **A target whose check answers `Ok` without looking** passes, for example a native program that returns `Ok` for any instruction it doesn't know, and it can be immutable from the start. The curve can't tell. Choosing the target is the creator's decision, so this stays allowed; if graduation then fails, the curve refunds at one average rate, which favours whoever bought first.
- **A hook that refuses only the transfer into graduation's escrow** lets trading and `redeem` work while every graduation fails. That is the hook authority's choice and stays allowed; the `transfer-hook-authority` flag is the only sign of it.
- **Limits only seeding reaches.** The check makes no transfer and runs at a shallower call depth than seeding (curve, target, token program, hook). So it can't see a hook authority pointing the hook at the target after launch, a target whose seeding needs more call depth than is left, the compute the seeding needs, or the transaction's 64-entry instruction trace (see [Costs and limits](#costs-and-limits)). These follow from the creator's choices of target and mints.
- **What exists only at graduation** (the escrows, the new market's address, the caller's SOL) can't be checked at launch, nor can changes to an existing mint before its curve opens.

Each of these ends, at worst, in the curve refunding after its graduation window.

## Trading

The curve is an ordinary Pipeline market with two mints: the token (index 0) and the quote (index 1). Exact-in and exact-out, buys and sells, through the router only (the curve checks the router's market signer).

- **Price:** `(V + raised) × (virtual_tokens − sold)` stays constant. The curve fee comes on top: from the input on buys, from the output on sells. Pipeline's 0.25% applies as on every swap, always in the quote token: on top of what a buy pays, and out of what a sell pays out. (Curves created before version 1.6 with a quote other than wrapped SOL pay it in the launched token on sells.)
- **The last buy** is filled only up to the threshold, and the rest is refunded. The curve then completes, and trading stops until it graduates.
- **A deadline** closes trading at the deadline second if the curve hasn't completed; quotes and swaps then fail with `TradingClosed`.
- **Sells** are limited to what the curve has sold.
- **The trader's accounts can't be the curve's own vaults** (`WrongAccount`): a transfer from a vault to itself moves nothing, yet the curve would record the payment. The same holds for claim and redeem destinations, a redeem's source and the graduation reward account.

## Graduating

`graduate(max_rent_lamports, hook_accounts, buy_quote_accounts, sell_quote_accounts, market_info_accounts)` is permissionless once the curve is complete, for 3 days. From 3 days after completion it fails with `GraduationClosed`, and the curve refunds. The 3 days (like the deadline) are measured in the cluster's clock, not in slots, so a cluster outage during the window shortens it by the outage's length. It:

1. checks the target is a registered Pipeline strategy, and that Pipeline has no record yet for the new market (the `new_market_record` account, below; `MarketAlreadyRecorded`): records are permanent, so a market state address that was used and closed could only graduate into a market Pipeline can't record;
2. works out the pool's amounts from the curve's own records, not its vault balances, so gifts to the vaults don't change them: the quote is the amount raised plus any launch fees, less the reward (`min(raised + launch fees, quote vault − creator fees) − reward`), and the tokens are as many as that quote buys at the final price, out of the tokens the curve hasn't sold, less the unclaimed allocation (`min(token vault, total_supply − sold) − unclaimed allocation`);
3. moves those amounts into two escrows owned by `["seed", curve]`. For a wrapped-SOL quote it first makes up, from the caller's SOL, whatever a rent rise has left the quote vault short of what the curve owes, whoever synced it;
4. lends the target up to `max_rent_lamports` of the caller's SOL through `["rent", curve]`;
5. calls the target's `pipeline_seed_liquidity`, offering those amounts;
6. checks the target created the market state (which can't be one of the curve's own signing addresses), took the whole of what was seeded into each escrow (`TargetFailed`), and left the rent payer a plain system account;
7. **binds the new market to the target's own description of it:** it calls the target's `pipeline_market_info` on the new market, followed by any market-info accounts, decoded as the router does (a plain one or one that also declares a fee mint). It must pass the router's own checks: 2 to 4 distinct mints, a vault for each, and any declared fee mint among them (`BadMarketInfo`). No vault of a mint other than the token and the quote may be the new market's own Pipeline fee account for its mint, under either token program (`VaultIsFeeAccount`), as the router refuses that too. It finds the token and the quote among the mints, in any order and alongside any mints the target adds. Each vault the target declares for them must be one of the target's accounts, an initialised token account of that mint, and **held by the new market state**: its owner is the market state, with no delegate and no close authority (`VaultOwnedByWallet`). It must have received the seed (`SeedNotDelivered`); transfer fees withheld in the vault during seeding count towards it, up to the mint's uncapped rate. The price check must read those same vaults, and no other token account of the two mints may appear in its quote accounts (`WrongQuoteVault`). So the market passes the router's registration checks as the target answered them during `graduate`; a target that answers differently afterwards (after an upgrade, or by checking its call depth) can still leave it unregistrable, and that is a hostile target, which the creator chose; Each must also be able to send tokens on (`AccountCannotSend`), or the pool could never pay that side out. The market's Pipeline fee accounts that trades between the token and the quote would use must be payable (`FeeAccountCannotReceive`): one that already exists and is frozen, one that lacks the state its mint's transfer fee or hook writes to, or one that would be created frozen with nobody able to thaw it is refused, because every trade there would fail;
8. **checks the new pool's price** (below);
9. pays the reward, burns leftover tokens (new tokens) or records them as owed (existing tokens), and returns the unspent rent SOL. On an existing token, the pool tokens the reward's quote would have been paired with aren't owed: they stay in the curve for good, so the reward is worth at most its quote, as on a new token, where they are burned;
10. credits every quote unit left in the vault to the fee recipient: the creator's fees, quote the target left behind, and any gifts.

Then record the new market with the router's `register_existing_market` (with the same market-info accounts, if any), and `init_fee_account` for each of its mints. Anyone can do this later, but do it in the same transaction, so the market is complete and tradable from its first block. For the example pool all four instructions fit in one legacy transaction (about 1,198 of 1,232 bytes). `register_existing_market` creates the record that `graduate` requires to be empty, so it must come after `graduate`. Targets with more accounts, more mints or hooked tokens need a v0 transaction with an address lookup table.

**Accounts:** caller (signer), curve, token mint, quote mint, token vault, quote vault, token program, quote token program, seed authority `["seed", curve]`, token escrow and quote escrow (the seed authority's associated token accounts), rent payer `["rent", curve]`, LP recipient, reward account (the caller's quote token account, not the curve's vault), target program, the target's Pipeline registration (`["strategy", target]` under the router), the new market state, the associated token program, the system program, the new market's Pipeline record (`["market", target, new_market_state]` under the router, read-only, which must hold no data), and the new market's Pipeline fee accounts for the token and for the quote (read-only; they usually don't exist yet). A fee account is the associated token account of the router's `["fees", market]` address for that mint, where `market` is the new market's Pipeline record. After those:

1. the target's own seed accounts, which must include the new market's vaults, ending with `hook_accounts` transfer-hook accounts;
2. `buy_quote_accounts` and `sell_quote_accounts` accounts for the price check (none with a tolerance of 10,000);
3. `market_info_accounts` accounts, passed read-only to the target's `pipeline_market_info` after the new market state, for targets whose market info reads more than its state. Most targets need none.

### The bounty

Every launch since version 1.7 holds 0.015 SOL for whoever takes the curve to a working market. Before, graduating cost its caller rent and paid nothing unless the creator had set a `graduation_reward`. No launch can change the bounty or leave it out.

- **`claim_bounty` pays it to any address the caller names**, once the curve has graduated, its market is registered with Pipeline, and the market's fee accounts for the token and the quote exist. Until then it fails with `BountyNotDue`. Graduating alone isn't enough, because holders can't trade the new market through Pipeline until the rest is done.
- **Claim in the same transaction as the work,** last. Anyone can claim once the work is done.
- **`return_bounty` sends it to the fee recipient's wallet** once the curve can never graduate: refunds are open, or the launch was cancelled. Anyone can send it. A program's own address can't receive it.
- **A launch with no deadline that never fills keeps it for good,** because such a curve can always still graduate. No deadline is the default. Set one to get the bounty back from a launch that doesn't fill.
- **What graduating costs.** At mainnet's rent in January 2027, graduating into Pipeline CPMM and setting the market up costs about 0.0068 SOL, nearly all of it rent. A target with larger accounts may cost more than the bounty, and then needs a `graduation_reward` to attract keepers.
- **It is measured, not recorded:** what the curve's account holds above today's rent, up to 0.015 SOL a claim. If rent rises, the rise comes out of the bounty. If rent falls, or somebody sends the curve SOL, whoever asks next can have the difference.

**Running a keeper.** Two things can cost you the bounty or more:

- **A stranger can stop the whole job fitting in one transaction** by sending a little SOL to the addresses it creates, which uses up Solana's limit of 64 instructions. If you then send `graduate` alone, they can finish the job and take the bounty. Create token accounts beforehand instead (your reward account, then the escrows and the new market's fee accounts), and still graduate and claim together. The SDK's `planGraduation` returns everything but the reward account as `prepared`.
- **A hostile target can keep the rent you lend it.** Keep `max_rent_lamports` small: Pipeline CPMM and the example pool need about 0.0025 SOL, and Pipeline's own keeper lends 0.005 unless the launch has paid more than that in fees. Simulate first.

### The price check

After seeding, `graduate` asks the new pool for a small buy and a small sell through its own `pipeline_quote` (0.1% of what was seeded, at least one unit each). Their geometric mean is the pool's mid price, which cancels a symmetric pool fee. It must be within `price_tolerance_bps` of the price the curve offered: the quote ÷ the tokens that reached the new market's vaults (the seed less the transfer fees withheld on its way in), so unequal transfer fees on the two mints don't fail an honest pool. Otherwise the whole graduation reverts with `PoolOffPrice`. The comparison is exact integer maths.

It proves that the new market quotes the offered price, within the tolerance, for two small trades. It catches a target that opens off-price or prices buys and sells unevenly. That the market holds what it was offered comes from the earlier steps (the whole seed taken, and delivered to vaults the market state holds), not from the quotes. It doesn't prove the pool's depth, and it can't catch a target whose quotes misreport its pool. A tolerance of 10,000 skips it, so a target without a working quote can still be graduated into: the creator's choice.

**If graduation can't happen, the curve refunds.** A target that is broken or upgraded since launch, or one that refuses graduation's real seed (see [What the launch check shows](#what-the-launch-check-shows)), can make graduation fail. The raise is never locked: 3 days after completion, refunds open. Since version 1.4 a pool too small for the probes' rounding is refused at launch (`PoolTooSmallForPriceCheck`); before, only a donation could get such a curve through.

The quote accounts for each probe are the fixed trade accounts (the new market's router market signer, market state, mints and token programs; the trader accounts may be placeholders) followed by whatever the target's `pipeline_resolve_accounts` lists for that trade. For the example pool that is just the output vault. The probes use the mint indices the target's market info declares.

**What a target can and can't do:** it only ever receives the escrows and the bounded rent SOL. It must take the whole seed, and the seed must land in the vaults it declares for the new market, held by the new market state, so a caller's choice of accounts can't redirect the pool to a wallet or to a program address of its own. Gifts to the curve's vaults don't change what it is offered. It never touches the curve's own vaults, so creator fees and the unclaimed allocation are out of reach. Choosing the target is the creator's decision.

## Refunds

Refunds open when a complete curve hasn't graduated 3 days after completion, or when a curve with a deadline hasn't completed by it. Then any holder calls `redeem(amount)` directly on the curve program (no Pipeline fee; it isn't a trade).

- **The first `redeem` fixes the rate for good:** a refund pool shared between the tokens the curve sold. The curve's status becomes `Refunding`. What the pool is depends on how refunds opened:
  - **after a deadline** (the curve never completed): the quote raised only, so the rate is the average price paid and a buy just before the deadline can't redeem for more than it cost. Launch fees stay in the curve for good: if the creator got them, making a launch fail could pay more than graduating it, and if holders got them, a last-second buyer could profit from them. Donations made before the first `redeem` go to the fee recipient, who can claim them with `claim_creator_fees` once the deadline has passed; later ones stay in the curve;
  - **after the graduation window** (the curve completed but didn't graduate): the quote vault less the creator's unclaimed curve fees, so the raise, launch fees and anything donated.
- **Each `redeem`** moves `amount` tokens into the curve, measures what arrived (`r`, less for a token with a transfer fee) and pays `floor(r × pool ÷ sold)` of the quote token. Everyone who redeems gets the same rate, whenever they redeem, and redemptions in any order and size never pay out more than the pool. A redemption worth nothing fails (`NothingToRedeem`), and the tokens redeemed never exceed the tokens sold (`RedemptionsExceedSold`).
- **Selling back before the deadline can beat the refund.** Until the second before its deadline, a curve that hasn't completed still trades both ways, and its bid can be well above the refund rate. Holders who sell back first can do better than those who wait to redeem; the rate is equal only among those who redeem.
- **What stays behind:** redeemed tokens, unsold tokens, the pool's share and the forfeited creator allocation stay in the curve's vault for good; nothing can move them. No graduation reward is paid. The fee recipient can still claim the curve fees it earned (and, after a deadline, donations made before the first `redeem`).
- **Wrapped-SOL vaults and rent.** A wrapped-SOL account's rent reserve is fixed when it is created. If the cluster's rent rises, draining a curve's quote vault below the new minimum fails, and anyone can call `SyncNative` on the vault, which moves the difference out of its token balance and into its reserve. `graduate` puts that right itself. Before the first and the last `redeem`, and before a `claim_creator_fees` that empties the vault, make up what the vault is short of the curve's records with a system transfer and a `SyncNative`, each only if needed. Until the first `redeem` the curve owes `raised + launch_fees + creator_fees`. The first `redeem` matters because it fixes the refund rate from the vault's balance.

**Accounts:** holder (signer), curve, token mint, quote mint, token vault, quote vault, the holder's token account, the destination quote account (neither may be the curve's vaults), the token program and the quote token program, then any transfer-hook accounts (used for both transfers).

## Custom actions

Fee-free, called directly on the curve program.

| Action | Signer | Does |
|---|---|---|
| `fund_curve(amount)` | Anyone | Existing tokens: deposits tokens, and opens the curve once it holds the whole supply |
| `cancel_launch` | `leftover_recipient` | Existing tokens, before the curve opens or at a deadline with nothing sold: moves every deposit to a token account of the mint and sets the curve to `Cancelled` for good (see [Launching](#launching)) |
| `graduate(...)` | Anyone | See above |
| `claim_bounty` | Anyone | Pays the bounty to a wallet they name, once the new market is set up ([The bounty](#the-bounty)) |
| `return_bounty` | Anyone | Sends the bounty to the fee recipient's wallet, once the curve can never graduate |
| `redeem(amount)` | Any holder | See above |
| `claim_creator_fees` | `fee_recipient` | Withdraws the curve fees collected so far; after graduation, every other quote left in the vault too; after a missed deadline or a cancel, donations made before the first `redeem` too, but never launch fees |
| `set_fee_recipient(new)` | `fee_recipient` | Changes the recipient |
| `claim_allocation` | `allocation_owner` | Withdraws the unlocked part of the creator allocation (nothing before graduation) |
| `claim_leftover` | `leftover_recipient` | Existing tokens: withdraws the tokens left over at graduation |

A claim's destination can't be the curve's own vault (`WrongAccount`). For a hooked token or quote mint, the claims, `cancel_launch` and `redeem` take its hook accounts after their own.

**`claim_bounty` accounts:** curve (writable), recipient (writable), the new market's Pipeline record (`["market", graduated_program, graduated_market_state]` under the router), and that market's Pipeline fee accounts for the token and for the quote. **`return_bounty` accounts:** curve (writable), fee recipient (writable). Neither takes any arguments or needs a signature beyond the fee payer's.

**`cancel_launch` accounts:** leftover recipient (signer), curve, token mint, token vault, destination (a token account of the mint other than the vault), token program, then any transfer-hook accounts. It fails with `WrongStatus` unless the curve is still waiting for funds, or is past its deadline with nothing sold.

## Make your AMM a graduation target

Implement two of Pipeline's optional entry points (see the [strategy guide](https://github.com/MetalLegBob/pipeline/blob/main/docs/STRATEGY-GUIDE.md#9-optional-accepting-graduations)): `pipeline_seed_liquidity`, which creates and funds the new market at graduation, and its read-only companion `pipeline_check_seed`, which the curve calls at launch. Every launch can then graduate into your AMM. A launch into a target without `pipeline_check_seed` fails.

**`pipeline_seed_liquidity`.** Derive the new market's address from the seeder, and never reuse a market state address Pipeline has recorded before (graduation refuses one with `MarketAlreadyRecorded`). Take the whole of the offered amounts, open at the price they imply, and make sure your `pipeline_quote` and `pipeline_market_info` work on the new market so graduation's checks pass. **Validate every account you write to or price from** (vaults, LP accounts, resolved accounts) against your market state and mints: everything after the per-mint accounts is chosen by whoever calls `graduate`, not by the launch creator. Create the new market state with transfer + allocate + assign (as Anchor's `init` does) rather than a plain `CreateAccount`, so a rent-exempt pre-fund of its address can't block it. Hold the new market's vaults with the new market state itself: each vault's token-account owner must be the market state, with no delegate and no close authority. Never declare accounts the caller names. Your market info must pass the router's checks (2 to 4 distinct mints, a vault for each, any fee mint among them, and no vault that is the market's own Pipeline fee account for its mint). List the mints in any order, and add mints of your own if your design needs them: the curve finds the token and the quote by address. If your market info reads more than the market state, the caller passes those accounts as `market_info_accounts`. During graduation the curve calls your `pipeline_quote` with every account read-only, no trader, empty `extra`, exact-in, and the mint indices your market info declares.

**`pipeline_check_seed`** ([guide](https://github.com/MetalLegBob/pipeline/blob/main/docs/STRATEGY-GUIDE.md#pipeline_check_seed-required-of-graduation-targets)). Discriminator `sha256("global:pipeline_check_seed")[..8]` (`pipeline_strategy_interface::discriminator::CHECK_SEED`, from version 0.1.2 of the crate). Its argument is the same `SeedRequest { amounts, data }` that `pipeline_seed_liquidity` would get. It answers one question: would `pipeline_seed_liquidity` with this request and these mints be accepted? Return `Ok` for yes; any error is the refusal, and the launch fails with your error.

| Index | Account |
|---|---|
| 0 | Mint 0 (the token) |
| 1 | Mint 0's token program |
| 2 | Mint 1 (the quote) |
| 3 | Mint 1's token program |
| 4… | Any extra accounts the launcher passes, for a check that reads more |

Every account is read-only and nothing signs. The curve passes the launch's `target_seed_data` and the least it can offer at graduation: the seed at exactly the threshold, after the higher of each mint's current and scheduled transfer fee. Graduation offers at least these amounts, usually more. Launch fees add quote, so the opening price can be higher than the checked one, and after an exact-out completion very slightly lower; a quote whose transfer fee rises later can deliver less. **Accept any seed at least as large as the checked one, at the checked price or above.** Don't put a maximum, a range or a price band in your validation, or graduation can refuse and the launch refund. The check must agree with `pipeline_seed_liquidity`: refuse whatever it would refuse for this request, these mints and these token programs, and accept whatever it would accept. The simple way is one validation function called from both. It can only check what exists at launch, so it writes nothing and expects no signer. A check that accepts a seed its seeding then refuses leaves the launch to refund its buyers at one average price once the graduation window closes, so keep the two in step when you upgrade.

Your program can't be the transfer hook of either mint: seeding would have the hook re-enter it, which the runtime refuses, so the launch refuses that (`TargetIsTransferHook`).

Pipeline's example constant-product strategy is the reference implementation (about 80 lines for both entry points).

## Costs and limits

| Step | Compute units |
|---|---|
| Launch a new token, with fee accounts | about 181,000, plus the target's `pipeline_check_seed` (about 2,600 for the example pool) |
| Buy through the router, with SOL wrapping and account creation | about 86,000–90,000 |
| Graduate into the example pool, with the price check | about 190,000 (165,000 with the check off); up to about 240,000, depending on the addresses' PDA searches |
| Graduate, register and add both fee accounts in one transaction | about 265,000 |

Set the compute limit explicitly: graduation can exceed the default of 200,000 per instruction, and the target's own seeding comes on top (an outside three-mint target used about 215,000). 600,000 is a safe limit, with a transfer hook on both mints. During graduation the call depth is curve → target → token program → transfer hook, which fits but leaves no room if the target calls further programs with hooked tokens. A target can't be the hook program of either mint (the hook would re-enter the target), so the launch refuses that.

Transaction size: a new-token launch takes up to 1,211 of the 1,232 bytes of a legacy transaction, or 1,243 with the longest metadata and a metadata authority. Extra check accounts (33 bytes each), or large target seed data (around 100 bytes or more) with long token metadata, push it over; then use a v0 transaction with an address lookup table. A graduation with a legacy transaction stops fitting past about 5 transfer-hook extra accounts with one hooked mint, or 2 each with both hooked, when `graduate` is sent alone; with a lookup table it works up to 15 per hooked mint with Token-2022 11.0, and up to Solana's limit of 64 accounts with 11.1, which mainnet runs.

A transaction also records at most 64 instructions, calls included (its instruction trace). Graduating a hooked token against a hooked quote into the example pool, with the price check, uses 37 entries when the hooks make no calls of their own, and runs a hook 4 times; each run adds one entry per call the hook makes. So a hook that makes 7 or more calls per transfer can't graduate, and the curve refunds. The launch check can't see this. Keepers raise the ceiling to 11 calls per hook by creating the escrows and the target's vault accounts beforehand, and lower it by putting registration and fee accounts in the same transaction; split them when the hook is heavy. Creating an account takes three entries instead of one if somebody has already sent SOL to its address, so a stranger can push a combined transaction over the limit (`MaxInstructionTraceLengthExceeded`). `graduate` sent alone has room for that, but whoever finishes the job then gets the bounty, so create the token accounts beforehand first ([The bounty](#the-bounty)).

## Curve account

A curve account is 982 bytes. It starts with the 8-byte discriminator `sha256("account:CurveV1_5")[..8]`, then `version` (a `u8`, now 1) and `status` (offset 9). Every other field keeps version 1.4's order, one byte later. Refuse a version you don't know: later layouts raise it. The fields are in `Curve` in `programs/bonding-curve/src/lib.rs`.

## Known behaviour

- **The completing buy takes the rounding drift.** Rounding favours the curve on every trade, and the last buy lands exactly on the threshold, so it absorbs a few units per earlier trade.
- **Launch fees make the pool open a little above the final price**, because the pool gets more quote than the reserved tokens can match (for example, 5 SOL of launch fees with the defaults gives about 6%). Donations don't: since version 1.4 graduation seeds from the curve's records, and anything sent to the vaults goes to the fee recipient (quote) or joins the leftover tokens (burned for a new token, owed to the leftover recipient for an existing one).
- **A token with a transfer fee pays it twice on the way to the pool** (curve to escrow, escrow to pool), so the pool opens up to two fees away from the curve's final price. The price check measures what reached the pool, so this doesn't fail it.
- **One average refund rate, for those who redeem.** Every holder who redeems gets the same rate, about the average price paid across the curve, which favours early buyers, who paid less, over late ones. On a deadline curve, holders who sell back before the deadline can do better than those who wait to redeem.
- **A transfer-fee token leaves part of the refund pool unredeemable.** The tokens pay the fee when bought out of the curve and again when redeemed into it, so holders can return fewer tokens than the curve sold, and the quote for the difference is never paid out.
- **A transfer hook can trap holders.** An existing token's hook program can refuse any transfer, including every sale after graduation, when refunds are closed. Such tokens may launch; Pipeline's API and SDK flag them (`transfer-hook`, `transfer-hook-authority`).
- **The target is checked at launch for one seed, not bound.** The check shows that the target accepts the least seed graduation can offer, nothing more; an upgradeable target can change its mind after launch, and what only exists at graduation can't be checked earlier. Graduation's own checks and refunds cover those (see [What the launch check shows](#what-the-launch-check-shows)).
- **A published mint key can be blocked** by sending SOL to the *key* first. Publish the mint's address instead: SOL sent there doesn't matter. If it happens anyway, the key's holder can send that SOL on and launch in the same transaction, or use another key.
- **A quote whose new accounts start frozen can delay graduation.** Anyone can create the new market's fee account early, and graduation then waits until the quote's issuer thaws it. Trades on the new market would need that anyway.
- **An existing-token curve that is never fully funded never opens,** and neither does one funded past `total_supply` or missing part of the mint's supply. Since version 1.4 the leftover recipient can cancel it and take back every deposit (`cancel_launch`); otherwise tokens sent to it stay there.
- **Anyone who can make graduation fail for 3 days can force a refund**, for example by occupying the target's market for the pair at a bad price, on a target that reuses existing markets. Buyers get their money back, so this is griefing, not theft. Targets that create a fresh market for each curve avoid it.
- **A graduation target can keep the caller's rent SOL** (up to `max_rent_lamports`). Keepers should simulate first and keep it small ([The bounty](#the-bounty)).
- **A quote token's issuer powers reach every curve quoted in it.** A permanent delegate, freeze or pause authority on the quote token can drain or halt those curves. Choose quote tokens accordingly; Pipeline's SDK and API show these powers as flags.
- **Gifts to graduation's escrows stay there.** Nothing can move them.
- **A launch with no deadline that never fills keeps its bounty for good** ([The bounty](#the-bounty)).
- **Rounding dust** from the split is at most 2 units; it joins the pool's tokens.

## Reviews

Version 1 of the curve went through three internal review rounds and a Stronghold of Security audit. Every finding is fixed and covered by a regression test: transfer-fee tokens at graduation, launch-address takeover, fallback data, launch-fee timing, pre-funded pools, allocation timing, overflow edge cases, a leftover recipient blocking graduation, dust trades, launches that could complete but never graduate, and a 64-bit truncation in the graduation amounts. Randomised invariant runs check that the quote vault always reconciles, supply reconciles at graduation, no trader or group of traders gets back more than they paid, exact-out agrees with exact-in, and the graduated pool never opens below the curve's final price. These tests run against the real Pipeline router in Pipeline's own test suite; the pricing maths' property tests are in this repository.

Version 1.1 (the creator-chosen split, the price check and a reserve share since removed) then had its own curve-only Stronghold of Security audit: no critical or high findings, three medium and seven low. All are fixed or documented. Version 1.2 replaced the fallback target with refunds, added the optional deadline, locked the creator allocation until graduation, removed the reserve share and reduced graduation's heap use, with new regression, randomised and formal tests.

Version 1.3 takes the fixes from the HackHack audit of version 1.2 and from an independent review: a target must take the whole seed into vaults held by the new market state, with market info the router accepts; the price check allows for transfer fees; existing tokens must have a fixed, fully held supply that nobody can freeze or seize; the curve's own vaults can't be the other side of a transfer; and thresholds must leave room for the largest fees. It also checks the target at launch, after an outside target's developer reported that a launch into a target that would refuse its seed still raised money, only to refund it. One average refund rate and the quote a transfer-fee token leaves unredeemable are accepted. Each fix is reproduced against the fixed program through the real router in Pipeline's test suite.

Version 1.4 takes the fixes from a Stronghold of Security audit of curve 1.3 together with the router: graduation seeds from the curve's records, so a gift to its vaults can't push the seed off what the launch check checked, and leftover quote goes to the fee recipient; a deadline refund pays back the quote raised only, so a buy just before the deadline can't profit from launch fees; on an existing token the reward's token side stays in the curve, so the reward is worth at most its 1% cap; the leftover recipient can cancel an existing-token launch that hasn't opened (`cancel_launch`); `graduate` refuses a market Pipeline already has a record for, or whose extra vaults are its own fee accounts; the launch refuses a target that is a mint's transfer-hook program, checks the target at the higher of the current and scheduled transfer fee, and refuses a pool too small for the price check; `graduate` tops up a wrapped-SOL vault's rent; and metadata totalling 37 bytes can launch. The launch check's wording now says only what it shows, and targets are told to accept any seed at least as large as the checked one. The sell-back race before a deadline is documented. The curve account's layout is unchanged, `Cancelled` is a new last status and `graduate` gains one account, so version 1.3 curves keep working. Each fix is tested through the real router in Pipeline's test suite (the fee-account check on a third or fourth mint only by its parts, since no test target declares one at graduation). See [`AUDIT.md`](AUDIT.md) for the audits.

Version 1.5 takes the fixes from a fifth Stronghold of Security audit, of this exact code and the router. Launch fees at a missed deadline stay in the curve instead of going to the fee recipient, so a creator can't earn them by missing it. Gifts to graduation's escrows stay there, `graduate` restores a wrapped-SOL vault that a rent rise left short, the launch check ignores a transfer fee that has been replaced, the smallest pool the price check accepts counts transfer fees, and an existing token whose curve sold nothing can be taken back after the deadline. The curve account starts with a layout version, and the program carries a `security.txt`.

Version 1.6 was reviewed again before it went to mainnet, with no critical, high or medium findings left in it. See [`AUDIT.md`](AUDIT.md#version-16), which also says what the new mint addresses fix.

Version 1.7 was reviewed before it went to mainnet, with no findings in the program. See [`AUDIT.md`](AUDIT.md#version-17).

### What changed in 1.7

- **Every launch puts up a bounty of 0.015 SOL** for graduating it ([The bounty](#the-bounty)), with two new actions, `claim_bounty` and `return_bounty`, and one new error, `BountyNotDue`.
- **Launching takes that much more SOL.** Its accounts, setup data and size are the same.
- **`graduate` is unchanged**, so keepers built for 1.6 keep working. They don't collect the bounty until they add `claim_bounty`, and somebody else can claim it meanwhile.

The curve account's layout is unchanged. Curves launched earlier trade, graduate and refund as before, with no bounty.

### What changed in 1.6

- **Pipeline's fee is in the quote token, whatever the quote is.** The curve declares its quote as the market's fee mint. Curves quoted in wrapped SOL work exactly as before. On any other quote, sells used to pay Pipeline in the launched token. Curves created before the upgrade keep what they have, so read the fee side from the market's record.
- **A new token's mint is at an address derived from a mint key** that signs the launch. The curve is still at `["curve", mint]`.
- **Token accounts that can't send tokens on are refused**, and `graduate` refuses a new market whose Pipeline fee accounts can't be paid. The curve refunds after its graduation window instead.
- **The creator's fee can be up to 10%** instead of 5%. With the launch fee it is at most 95%, as before.

The curve account's layout and version, and the setup data, are unchanged.

## Build and test

You need Rust (the version in `rust-toolchain.toml` is selected automatically) and `cargo-build-sbf` 4.4 or later for sBPF v3.

```sh
cargo install cargo-build-sbf --version 4.6.0 --locked
cargo build-sbf --manifest-path programs/bonding-curve/Cargo.toml   # -> target/deploy/bonding_curve.so
cargo test -p pipeline-curve-math                                    # pricing maths and property tests
(cd crates/pipeline-curve-math/proofs && lean Curve.lean)            # Lean 4 proofs of the pricing maths
```

**Check the deployed program.** [`solana-verify`](https://github.com/Ellipsis-Labs/solana-verifiable-build) 0.5.2 or later rebuilds it in Docker, with the image and tools pinned in `Cargo.toml`:

```sh
solana-verify build "$PWD" --library-name bonding_curve --arch v3
solana-verify get-executable-hash target/deploy/bonding_curve.so
solana-verify get-program-hash -u mainnet ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb
```

The last two hashes match when the program was built from the commit you checked out. Mainnet and devnet both run `2f457eee386ca613a4feb0c15b1a4112be9dd0ed13f2c0839841cf2b59b3ad1b`.

Keypairs are never committed: `scripts/check-no-keypairs.sh` and the pre-commit hook (`git config core.hooksPath .githooks`) enforce it.

## Licence

Apache-2.0. See [`LICENSE`](LICENSE).
