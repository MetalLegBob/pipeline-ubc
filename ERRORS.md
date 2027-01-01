# Curve error codes

Every error the curve program (`ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb`) can
return, what causes it and which instructions raise it. The
[README](https://github.com/MetalLegBob/pipeline-ubc/blob/main/README.md) explains the
instructions.

## Reading an error

A failed transaction reports a custom error as a number, such as
`custom program error: 0x1784`. Anchor numbers a program's own errors from 6000 (`0x1770`) in
the order they are declared, and logs the name and message too:

```
Program log: AnchorError ... Error Code: TradingClosed. Error Number: 6020. Error Message: The curve's deadline has passed: trading is closed and it refunds instead.
Program ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb failed: custom program error: 0x1784
```

**Check which program failed.** Launches and swaps go through the Pipeline router, and
graduation calls the target AMM. Each of them numbers its own errors from 6000 too, so the
same number means different things from different programs: `0x1784` from the curve is
`TradingClosed`, from the router it is `InsufficientOutput`
([router errors](https://github.com/MetalLegBob/pipeline/blob/main/docs/ERRORS.md)). The last
`Program <id> failed` line names the program the number belongs to. When the launch check or
graduation fails inside the target, the error is the target's.

The numbers are stable: new errors are only ever added at the end.

## Curve errors

"Launch" is the router's `create_market` with the curve as the strategy, which runs the
curve's `pipeline_init_market`. "Trades" are the router's `swap` and `route` (the curve's
`pipeline_swap`) and quotes (the curve's `pipeline_quote`).

| Code | Hex | Name | Message | When |
|---|---|---|---|---|
| 6000 | 0x1770 | `BadInitData` | Init data is not valid InitParams | Launch: the setup data doesn't decode as `InitParams`, or a field is out of range: curve fee above 1,000 bps, launch fee above 9,000 bps, the two above 9,500 bps together, a negative `vest_seconds` or `deadline_seconds`, `price_tolerance_bps` 0 or above 10,000, `target_seed_data` over 256 bytes, a graduation reward above 1% of the threshold, a threshold whose 20-fold doesn't fit in 64 bits, a name, symbol or URI too long, a metadata authority of all zeros, the token mint equal to the quote mint, or a transfer fee that can't be computed. |
| 6001 | 0x1771 | `NotPipeline` | Caller is not this curve's Pipeline market | Launch, trades: the caller isn't the router's market signer for this curve. Curves trade only through Pipeline. |
| 6002 | 0x1772 | `WrongAccount` | Unexpected account | Launch: a new token's mint isn't at its mint key's address, the curve isn't at the address its mint (and, for an existing token, quote mint and init data) derive, a new token's program isn't Token-2022, a mint isn't owned by the token program passed for it, or the target isn't the deployed program named in `target_program`. Trades: a vault isn't the curve's, or the trader's account is one of the curve's vaults. `graduate`: wrong LP recipient, a reward account that is the curve's quote vault, too few remaining accounts for the counts given, more hook accounts than seed accounts, a new market state that is already in use or is one of the curve's signing addresses, the wrong Pipeline record address, or a malformed price-check account list. Claims and `redeem`: a destination or source is the curve's own vault, or the quote token program isn't the curve's. |
| 6003 | 0x1773 | `MintNotFresh` | A new mint needs a mint key: a fresh keypair that signs, passed first after the launch's own accounts | Launch of a new token: no mint key was passed, it didn't sign, or it isn't fresh (it already holds SOL, so the router drops its signature). A client built for a version before 1.6 gets this too. |
| 6004 | 0x1774 | `WrongStatus` | Not allowed in the curve's current status | Trades: the curve isn't trading (still waiting for funds, complete, graduated, refunding or cancelled). `fund_curve`: the curve isn't waiting for funds. `cancel_launch`: it isn't waiting for funds, nor past its deadline with nothing sold. `graduate`: the curve hasn't completed, or has already graduated. |
| 6005 | 0x1775 | `NotOpenYet` | Trading has not opened yet | Trades: the slot is before `trading_delay_slots` have passed. |
| 6006 | 0x1776 | `CannotFill` | The curve cannot fill that trade | Trades: the amount is 0 or would buy or pay out nothing after fees, a buy asks for more tokens than are left, a sell is larger than what the curve has sold or would pay out more quote than it raised, or the maths overflows. |
| 6007 | 0x1777 | `InsufficientInput` | Not enough input for the requested output | Trades: the input that reached the curve's vault (after any transfer fee) is less than the trade needs. |
| 6008 | 0x1778 | `GraduationClosed` | Graduation closed 3 days after completion; the curve refunds instead | `graduate`: 3 days have passed since the curve completed. Holders `redeem` instead. |
| 6009 | 0x1779 | `TargetNotRegistered` | The target strategy is not registered with Pipeline | Launch, `graduate`: the registration account isn't the target's `["strategy", target]` account under the router, or the router doesn't own it. |
| 6010 | 0x177a | `NothingToGraduate` | Nothing to graduate | `graduate`: after creator fees, the unclaimed allocation and the reward, there is no quote or no token left for the pool, or one side of the seed works out to 0. |
| 6011 | 0x177b | `TargetFailed` | The target did not create and fund the new market | `graduate`: after `pipeline_seed_liquidity`, the new market state isn't owned by the target, the rent payer isn't left a plain system account, or the target took less than the whole seed from either escrow. |
| 6012 | 0x177c | `BadSplit` | The split can't open the graduated pool at the curve's final price | Launch: `sold_bps` and `pool_bps` can't give a curve whose final price matches the pool's opening price at this threshold, or the curve would start with too little virtual quote. |
| 6013 | 0x177d | `BadQuote` | The target's quote of the new pool could not be read | `graduate`: a price-check `pipeline_quote` set no return data, another program set it, or it doesn't decode. |
| 6014 | 0x177e | `PoolOffPrice` | The new pool's price is outside the curve's price tolerance | `graduate`: the new pool's mid price, from its own buy and sell quotes, is further than `price_tolerance_bps` from the price the curve offered. |
| 6015 | 0x177f | `BadMarketInfo` | The target's market info for the new market is unreadable or doesn't list the token and quote mints | `graduate`: the target's `pipeline_market_info` for the new market set no return data, another program set it, it doesn't decode, it doesn't list 2 to 4 distinct mints with one vault each, its fee mint isn't one of them, or it doesn't list the token or the quote mint. |
| 6016 | 0x1780 | `SeedNotDelivered` | The vaults the new market declares did not receive what the target took from the escrows | `graduate`: a vault the new market declares for the token or the quote isn't among the target's seed accounts, isn't a token account of that mint, is one of the curve's vaults or escrows, or received less than the seed (allowing for transfer fees withheld in it). |
| 6017 | 0x1781 | `WrongQuoteVault` | A price-check quote names a token account of the token or quote mint other than the new market's declared vault for it | `graduate`: a price-check quote's input vault, or any token account of the two mints in its accounts, isn't the vault the new market declares for that mint. |
| 6018 | 0x1782 | `RefundsNotOpen` | Refunds are not open: the curve is still trading without a passed deadline, within its graduation window, or graduated | `redeem`: the curve is still trading before its deadline (or has none), complete but within its 3-day graduation window, waiting for funds, graduated or cancelled. |
| 6019 | 0x1783 | `VaultOwnedByWallet` | A vault the new market declares isn't held by the new market state alone (it has another owner, a delegate or a close authority) | `graduate`: a vault the new market declares for the token or the quote isn't owned by the new market state, or has a delegate or a close authority. |
| 6020 | 0x1784 | `TradingClosed` | The curve's deadline has passed: trading is closed and it refunds instead | Trades: the curve's deadline has passed without completing. Holders `redeem` instead. |
| 6021 | 0x1785 | `NothingToRedeem` | These tokens redeem for nothing | `redeem`: the tokens that arrived are worth 0 of the quote at the refund rate. |
| 6022 | 0x1786 | `RedemptionsExceedSold` | More tokens would be redeemed than the curve sold | `redeem`: with this redemption, more tokens would have been redeemed than the curve sold. |
| 6023 | 0x1787 | `UnsafeExistingMint` | An existing mint must have no mint or freeze authority, no extension that can create, seize or freeze units or change its transfer fee, and exactly its declared supply in the curve | Launch of an existing token, and `fund_curve`: the mint has a mint or freeze authority or an extension the curve doesn't accept, or the deposit would leave the vault at or past `total_supply` without it holding exactly `total_supply` and the whole of the mint's supply. |
| 6024 | 0x1788 | `MarketAlreadyRecorded` | Pipeline already has a record for the new market's address, so it couldn't register the new market | `graduate`: the router already has a record for the new market state's address. Use a new market state. |
| 6025 | 0x1789 | `TargetIsTransferHook` | The target program is the transfer hook of the token or the quote mint, so it could never receive the seed | Launch: the target is the token's or the quote's transfer-hook program. |
| 6026 | 0x178a | `VaultIsFeeAccount` | A vault the new market declares is one of the market's Pipeline fee accounts | `graduate`: a vault the new market declares for a mint other than the token and the quote is the new market's own Pipeline fee account for that mint. |
| 6027 | 0x178b | `PoolTooSmallForPriceCheck` | The graduated pool would be too small for the price check to pass on rounding alone: raise the threshold or supply, widen the tolerance or turn the check off | Launch: the smallest pool graduation could seed is too small for the price-check probes at this tolerance. |
| 6028 | 0x178c | `AccountCannotSend` | A token account is marked non-transferable, so tokens sent to it could never leave | Launch: one of the curve's vaults is marked so, for example because the quote token is non-transferable. Buys: the buyer's token account is. Use another token account for the same mint. `graduate`: the vault the new market declares for the token or the quote is. |
| 6029 | 0x178d | `FeeAccountCannotReceive` | A Pipeline fee account of the new market can't be paid, so trades there would fail | `graduate`: a fee account that trades between the token and the quote would use already exists and is frozen, or lacks the state the mint's transfer fee or transfer hook needs; or it doesn't exist and would be created frozen with nobody able to thaw it. The curve refunds once its graduation window closes. |
| 6030 | 0x178e | `BountyNotDue` | The bounty isn't due: a graduated curve's market must be registered with Pipeline and have its token and quote fee accounts, and only a curve that can never graduate returns it | `claim_bounty`: the curve hasn't graduated, its market isn't registered yet, or the market's fee account for the token or the quote doesn't exist. `return_bounty`: the curve has graduated or still can, as it is trading, waiting for funds or within its graduation window. |

## Anchor errors

The curve's account constraints also fail with Anchor's own errors, which use the same
numbers in every Anchor program. The ones a client is likely to meet:

| Code | Hex | Name | Usual cause |
|---|---|---|---|
| 101 | 0x65 | `InstructionFallbackNotFound` | Unknown instruction discriminator: the wrong program, or a client built for another version. |
| 102 | 0x66 | `InstructionDidNotDeserialize` | The instruction's arguments don't decode: a client built for another version. |
| 2000 | 0x7d0 | `ConstraintMut` | An account that must be writable was passed read-only. |
| 2001 | 0x7d1 | `ConstraintHasOne` | An account doesn't match the curve's record of it: a claim or `set_fee_recipient` signed by someone other than the curve's fee recipient, allocation owner or leftover recipient, or the wrong mint, vault or token program. |
| 2002 | 0x7d2 | `ConstraintSigner` | An account that must sign didn't. |
| 2006 | 0x7d6 | `ConstraintSeeds` | An address isn't the expected PDA, such as the seed authority or rent payer in `graduate`. |
| 3002 | 0xbba | `AccountDiscriminatorMismatch` | The curve account isn't a curve on the current layout. |
| 3005 | 0xbbd | `AccountNotEnoughKeys` | Too few accounts were passed to the instruction. |
| 3007 | 0xbbf | `AccountOwnedByWrongProgram` | An account isn't owned by the program it should be. |
| 3012 | 0xbc4 | `AccountNotInitialized` | An account that must exist doesn't, such as a curve that was never launched. |

The full list is in [`anchor-lang`](https://docs.rs/anchor-lang/latest/anchor_lang/error/enum.ErrorCode.html).
