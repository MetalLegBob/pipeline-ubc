//! Pipeline's universal bonding curve.
//!
//! Anyone launches a token on a curve through the router's `create_market`. Buyers buy
//! from the curve and sellers sell back to it, through Pipeline like any other market.
//! When the curve has raised its graduation threshold, trading stops and anyone can call
//! `graduate`. That moves the raised quote and the reserved tokens into a new market on
//! the AMM the creator chose, through the target's `pipeline_seed_liquidity`, at the
//! curve's final price.
//!
//! At launch the curve asks the target's read-only `pipeline_check_seed` whether it would
//! accept the seed, so a launch into a target that would refuse it fails at once.
//!
//! If the curve hasn't graduated 3 days after completing, or hasn't completed by its
//! optional deadline, it refunds instead: holders return their tokens with `redeem` and
//! all receive the same share of the quote raised, at the average price paid.
//!
//! Every launch also puts up a fixed bounty in SOL for whoever graduates it and sets its
//! market up on Pipeline, so that anyone can run a keeper without losing money on it.
//!
//! Two launch modes:
//! - **New mint:** setup creates a Token-2022 mint with built-in metadata at
//!   `["mint", mint key]`, where the mint key is a fresh keypair that signs the launch. It
//!   mints the whole supply into the curve and removes the mint authority. The curve lives
//!   at `["curve", mint]`.
//! - **Existing mint:** any SPL or Token-2022 token. The curve lives at
//!   `["curve", mint, quote_mint, sha256(init data)]` and opens once `fund_curve`
//!   deposits the supply. Leftover tokens at graduation are claimed with
//!   `claim_leftover`.
//!
//! The creator allocation stays in the curve until graduation, and is forfeited if the
//! curve refunds.
//!
//! The quote vault holds the quote raised plus two fee buckets: the creator's curve fee and
//! the optional anti-sniper launch fee, which goes into the graduated pool (or the refunds after
//! the graduation window; at a missed deadline, nobody gets it). The token vault holds unsold curve
//! tokens, the pool's tokens and any unclaimed allocation. `pipeline-curve-math` has the pricing.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::{
    get_return_data, invoke, invoke_signed, set_return_data,
};
use anchor_lang::solana_program::system_instruction;
use anchor_spl::associated_token::{self, AssociatedToken};
use anchor_spl::token_2022::spl_token_2022::{
    self,
    extension::{
        default_account_state::DefaultAccountState,
        non_transferable::NonTransferableAccount,
        transfer_fee::{TransferFeeAmount, TransferFeeConfig},
        transfer_hook::{TransferHook, TransferHookAccount},
        BaseStateWithExtensions, ExtensionType, StateWithExtensions,
    },
    instruction::AuthorityType,
    state::AccountState,
};
use anchor_spl::token_2022_extensions::spl_pod::optional_keys::OptionalNonZeroPubkey;
use anchor_spl::token_2022_extensions::{
    metadata_pointer_initialize, token_metadata_initialize, token_metadata_update_authority,
    MetadataPointerInitialize, TokenMetadataInitialize, TokenMetadataUpdateAuthority,
};
use anchor_spl::token_interface::{self, Mint, TokenInterface};
use pipeline_curve_math as math;
use pipeline_strategy_interface::{self as psi, seeds as pipeline_seeds, TradeMode};

declare_id!("ETrmUegraeyB7B6fXBfANmV7w9aEwM3wUEUzFHqo5zAb");

#[cfg(not(feature = "no-entrypoint"))]
solana_security_txt::security_txt! {
    name: "Pipeline universal bonding curve",
    project_url: "https://github.com/MetalLegBob/pipeline-ubc",
    contacts: "email:fraudsworthassociation@gmail.com,twitter:fffactoryhq",
    policy: "Please report vulnerabilities privately to the contacts above before disclosing them.",
    preferred_languages: "en",
    source_code: "https://github.com/MetalLegBob/pipeline-ubc"
}

/// Market mint order: the launched token, then the quote token.
pub const TOKEN_INDEX: u8 = 0;
pub const QUOTE_INDEX: u8 = 1;
/// The creator's curve fee is at most 10%.
pub const MAX_CURVE_FEE_BPS: u16 = 1_000;
/// The anti-sniper launch fee starts at most at 90%.
pub const MAX_LAUNCH_FEE_BPS: u16 = 9_000;
/// Both together are at most 95%, so at least 5% of every buy goes towards the threshold.
pub const MAX_COMBINED_FEE_BPS: u16 = 9_500;
/// The graduation reward is a keeper tip, so like other keeper tips it is at most 1% (of
/// the graduation threshold).
pub const MAX_GRADUATION_REWARD_BPS: u16 = 100;
/// 0.015 SOL that every launch's creator puts up, whatever the quote token is. Whoever
/// graduates the curve and sets its market up on Pipeline is paid it by `claim_bounty`. If
/// the curve can never graduate, `return_bounty` sends it to the fee recipient.
///
/// It is kept as SOL in the curve's account above what rent needs, so a curve from before
/// version 1.7 simply holds none.
pub const GRADUATION_BOUNTY_LAMPORTS: u64 = 15_000_000;
/// A complete curve may graduate until this long after completion. From then on it
/// refunds instead.
pub const GRADUATION_WINDOW_SECONDS: i64 = 3 * 24 * 60 * 60;
pub const INCINERATOR: Pubkey =
    Pubkey::from_str_const("1nc1nerator11111111111111111111111111111111");
/// Room for a graduation target's setup data (larger AMMs' parameters take about 100
/// bytes).
pub const MAX_SEED_DATA: usize = 256;
pub const MAX_NAME: usize = 32;
pub const MAX_SYMBOL: usize = 10;
/// Typical IPFS and Arweave URIs are 60–90 characters. At 128, a launch with the longest
/// name, symbol and URI still fits a legacy transaction if its metadata is frozen; with a
/// metadata authority as well it needs a v0 transaction with a lookup table.
pub const MAX_URI: usize = 128;
/// A price tolerance of 100% turns graduation's price check off.
pub const MAX_PRICE_TOLERANCE_BPS: u16 = 10_000;
/// With the price check on, each side of the least pool must be at least this divided by
/// the tolerance in basis points, in raw units: 200,000 at the default 1%. The probes are
/// then at least 200 units, and the probes' rounding moves the mid price by at most about
/// a quarter of the tolerance.
pub const PRICE_CHECK_SIDE_FACTOR: u64 = 20_000_000;
/// The least each side of that pool may be at any tolerance below 100%, so a probe is
/// never so few units that one unit of rounding decides the check.
pub const PRICE_CHECK_LEAST_SIDE: u64 = 20_000;
/// What a curve account starts with: `sha256("account:CurveV1_5")[..8]`, then the version
/// of the account's layout, 1. Any later layout change takes the next version and keeps the
/// first 8 bytes. Because the version is part of the discriminator, no instruction can read
/// a curve of another version with this layout. Curves from before the version byte carry
/// `CurveV1_2`, `CurveV1_1` or `Curve`, whose layouts differ too.
pub const CURVE_DISCRIMINATOR: &[u8; 9] = &[109, 184, 105, 146, 226, 212, 84, 187, 1];

const BPS: u64 = 10_000;
/// Gross quote paid per unit raised at the highest combined fee.
const MAX_FEE_MULTIPLE: u128 = BPS as u128 / (BPS as u128 - MAX_COMBINED_FEE_BPS as u128);
/// The length of an SPL multisig account.
const MULTISIG_LEN: usize = 355;
const SYSTEM_PROGRAM_ID: Pubkey = Pubkey::from_str_const("11111111111111111111111111111111");

#[program]
pub mod bonding_curve {
    use super::*;

    /// Called by the Pipeline router from `create_market`. `data` is a Borsh-encoded
    /// [`InitParams`].
    ///
    /// The target must be a registered strategy whose `pipeline_check_seed` accepts the
    /// least seed graduation can offer, with the launch's seed data; otherwise the launch
    /// fails.
    ///
    /// Remaining accounts: for a new mint, its mint key (see [`new_mint_address`]), which
    /// signs. The rest are passed to the target's check, read-only.
    pub fn pipeline_init_market<'info>(
        ctx: Context<'info, InitMarket<'info>>,
        data: Vec<u8>,
    ) -> Result<()> {
        let params = InitParams::try_from_slice(&data).map_err(|_| CurveError::BadInitData)?;
        params.validate()?;
        let accounts = &ctx.accounts;
        let curve_key = accounts.curve.key();
        let market_signer = pipeline_market_signer(&curve_key);
        require_keys_eq!(
            accounts.market_signer.key(),
            market_signer,
            CurveError::NotPipeline
        );
        // A launch into a target that isn't a registered, deployed strategy could never
        // graduate.
        require_registered_strategy(
            &params.target_program,
            &accounts.target_program,
            &accounts.target_registration,
        )?;
        let new_mint = matches!(params.launch, Launch::NewMint { .. });
        let token_mint = accounts.token_mint.key();
        let (mint_key, check_accounts) = if new_mint {
            let (mint_key, rest) = ctx
                .remaining_accounts
                .split_first()
                .ok_or(CurveError::MintNotFresh)?;
            (Some(mint_key), rest)
        } else {
            (None, ctx.remaining_accounts)
        };
        let params_hash = if new_mint {
            [0u8; 32]
        } else {
            solana_sha256_hasher::hashv(&[&data]).to_bytes()
        };
        let quote_mint = accounts.quote_mint.key();
        let (expected, bump) = curve_address(&token_mint, &quote_mint, new_mint, &params_hash);
        require_keys_eq!(curve_key, expected, CurveError::WrongAccount);

        // The creator's split decides the curve, so the pool opens at its final price.
        let shape = math::solve_split(
            params.total_supply,
            params.sold_bps,
            params.pool_bps,
            params.graduation_threshold,
        )
        .map_err(|_| CurveError::BadSplit)?;
        // Below a minimum virtual quote, the curve's rounding is a noticeable share of the
        // raise, and the completing buy would collect it.
        require!(
            shape.has_enough_virtual_quote(params.graduation_threshold),
            CurveError::BadSplit
        );
        // A curve that can complete must be able to graduate: at completion the pool
        // gets at least `threshold − reward` quote and `graduation + leftover` tokens, at
        // the lowest final price (everything sold). Otherwise the raise would be locked.
        let completed = math::Curve {
            virtual_quote: shape.virtual_quote,
            virtual_tokens: shape.virtual_tokens,
            curve_tokens: shape.curve_tokens,
            threshold: params.graduation_threshold,
            sold: shape.curve_tokens,
            raised: params.graduation_threshold,
        };
        let (least_pool_quote, least_pool_tokens) = completed
            .graduation_amounts(
                params.graduation_threshold - params.graduation_reward,
                shape.graduation_tokens + shape.leftover,
            )
            .ok_or(CurveError::BadSplit)?;
        // The curve account.
        let bump_seed = [bump];
        let curve_seeds =
            curve_signer_seeds(&token_mint, &quote_mint, new_mint, &params_hash, &bump_seed);
        create_pda_account(
            &accounts.payer.to_account_info(),
            &accounts.curve.to_account_info(),
            CURVE_DISCRIMINATOR.len() + Curve::INIT_SPACE,
            0,
            GRADUATION_BOUNTY_LAMPORTS,
            &crate::ID,
            &curve_seeds,
        )?;

        // The token.
        match &params.launch {
            Launch::NewMint {
                decimals,
                name,
                symbol,
                uri,
                metadata_authority,
            } => {
                require_keys_eq!(
                    accounts.token_program.key(),
                    spl_token_2022::ID,
                    CurveError::WrongAccount
                );
                create_new_mint(
                    accounts,
                    mint_key.ok_or(CurveError::MintNotFresh)?,
                    &curve_seeds,
                    *decimals,
                    name,
                    symbol,
                    uri,
                    *metadata_authority,
                )?;
            }
            Launch::ExistingMint { .. } => {
                require_keys_eq!(
                    *accounts.token_mint.owner,
                    accounts.token_program.key(),
                    CurveError::WrongAccount
                );
                // Refused now if the mint could ever create, seize or freeze units;
                // its supply is checked when the curve opens.
                existing_mint_supply(&accounts.token_mint, Clock::get()?.epoch)?;
            }
        }
        require_keys_eq!(
            *accounts.quote_mint.to_account_info().owner,
            accounts.quote_token_program.key(),
            CurveError::WrongAccount
        );
        require_keys_neq!(
            token_mint,
            accounts.quote_mint.key(),
            CurveError::BadInitData
        );

        for (vault, mint, program) in [
            (
                &accounts.token_vault,
                accounts.token_mint.to_account_info(),
                accounts.token_program.to_account_info(),
            ),
            (
                &accounts.quote_vault,
                accounts.quote_mint.to_account_info(),
                accounts.quote_token_program.to_account_info(),
            ),
        ] {
            associated_token::create_idempotent(CpiContext::new(
                accounts.associated_token_program.key(),
                associated_token::Create {
                    payer: accounts.payer.to_account_info(),
                    associated_token: vault.to_account_info(),
                    authority: accounts.curve.to_account_info(),
                    mint,
                    system_program: accounts.system_program.to_account_info(),
                    token_program: program,
                },
            ))?;
            // An existing mint's address may have been another mint's before. A vault left
            // over from that mint is accepted above, but if it can't send, nothing that
            // enters the curve could ever leave.
            require!(can_send(vault)?, CurveError::AccountCannotSend);
        }

        let clock = Clock::get()?;
        let slot = clock.slot;
        let status = if new_mint {
            token_interface::mint_to(
                CpiContext::new_with_signer(
                    accounts.token_program.key(),
                    token_interface::MintTo {
                        mint: accounts.token_mint.to_account_info(),
                        to: accounts.token_vault.to_account_info(),
                        authority: accounts.curve.to_account_info(),
                    },
                    &[&curve_seeds[..]],
                ),
                params.total_supply,
            )?;
            token_interface::set_authority(
                CpiContext::new_with_signer(
                    accounts.token_program.key(),
                    token_interface::SetAuthority {
                        current_authority: accounts.curve.to_account_info(),
                        account_or_mint: accounts.token_mint.to_account_info(),
                    },
                    &[&curve_seeds[..]],
                ),
                AuthorityType::MintTokens,
                None,
            )?;
            Status::Trading
        } else {
            Status::AwaitingFunds
        };

        // The runtime refuses a transfer hook that re-enters the program running it, so a
        // target that is the token's or the quote's transfer hook could never move the seed.
        for mint in [
            accounts.token_mint.to_account_info(),
            accounts.quote_mint.to_account_info(),
        ] {
            require!(
                transfer_hook_program(&mint)? != Some(params.target_program),
                CurveError::TargetIsTransferHook
            );
        }

        // What the least seed amounts to in the escrows, and then in the new market's
        // vaults, less any transfer fee on the way.
        let least_seed = [
            least_amount_after_transfer_fee(&accounts.token_mint, least_pool_tokens, clock.epoch)?,
            least_amount_after_transfer_fee(
                &accounts.quote_mint.to_account_info(),
                least_pool_quote,
                clock.epoch,
            )?,
        ];
        let least_delivered = [
            least_amount_after_transfer_fee(&accounts.token_mint, least_seed[0], clock.epoch)?,
            least_amount_after_transfer_fee(
                &accounts.quote_mint.to_account_info(),
                least_seed[1],
                clock.epoch,
            )?,
        ];

        // Graduation's price check probes the new pool with 0.1% of each side, and the
        // pool rounds each answer by up to a unit. On a small pool rounding alone can put
        // the mid price outside the tolerance, and no graduation could ever pass. With the
        // check on, each side must be large enough for rounding to stay well inside it.
        if params.price_tolerance_bps < MAX_PRICE_TOLERANCE_BPS {
            let least_side = PRICE_CHECK_SIDE_FACTOR
                .div_ceil(params.price_tolerance_bps as u64)
                .max(PRICE_CHECK_LEAST_SIDE);
            require!(
                least_delivered.iter().all(|side| *side >= least_side),
                CurveError::PoolTooSmallForPriceCheck
            );
        }

        // The target must accept the seed now, or a launch it would refuse at graduation
        // raises money that can only be refunded. It is offered the least graduation can
        // offer, as it would arrive in the escrows.
        check_target_accepts_seed(
            accounts,
            check_accounts,
            &params.target_program,
            least_seed,
            &params.target_seed_data,
        )?;

        let curve_key_for_lp = curve_key;
        let curve = Curve {
            status,
            new_mint,
            params_hash,
            token_mint,
            quote_mint: accounts.quote_mint.key(),
            token_vault: accounts.token_vault.key(),
            quote_vault: accounts.quote_vault.key(),
            token_program: accounts.token_program.key(),
            quote_program: accounts.quote_token_program.key(),
            market_signer,
            virtual_quote: shape.virtual_quote,
            virtual_tokens: shape.virtual_tokens,
            curve_tokens: shape.curve_tokens,
            graduation_tokens: shape.graduation_tokens,
            threshold: params.graduation_threshold,
            sold: 0,
            raised: 0,
            total_supply: params.total_supply,
            creator_fees: 0,
            launch_fees: 0,
            token_reserve: token_balance(&accounts.token_vault)?,
            quote_reserve: token_balance(&accounts.quote_vault)?,
            curve_fee_bps: params.curve_fee_bps,
            fee_recipient: params.fee_recipient,
            allocation_owner: params.allocation_owner,
            allocation_total: shape.allocation,
            allocation_claimed: 0,
            vest_seconds: params.vest_seconds,
            launch_fee_bps: params.launch_fee_bps,
            launch_fee_slots: params.launch_fee_slots,
            trading_delay_slots: params.trading_delay_slots,
            start_slot: slot,
            trading_opens_slot: slot.saturating_add(params.trading_delay_slots),
            // An existing-mint curve opens when it is funded.
            opened_at: if new_mint { clock.unix_timestamp } else { 0 },
            deadline_seconds: params.deadline_seconds,
            target_program: params.target_program,
            target_seed_data: params.target_seed_data.clone(),
            lp_recipient: match params.lp_policy {
                LpPolicy::Locked => lp_lock_address(&curve_key_for_lp),
                LpPolicy::Burn => INCINERATOR,
                LpPolicy::Creator(owner) => owner,
            },
            leftover_recipient: match params.launch {
                Launch::ExistingMint { leftover_recipient } => leftover_recipient,
                Launch::NewMint { .. } => Pubkey::default(),
            },
            leftover_owed: 0,
            graduation_reward: params.graduation_reward,
            price_tolerance_bps: params.price_tolerance_bps,
            completed_at: 0,
            graduated_at: 0,
            graduated_program: Pubkey::default(),
            graduated_market_state: Pubkey::default(),
            refund_quote: 0,
            refund_tokens: 0,
            redeemed: 0,
            bump,
        };
        let curve_info = accounts.curve.to_account_info();
        let mut account_data = curve_info.try_borrow_mut_data()?;
        let mut writer: &mut [u8] = &mut account_data;
        curve.try_serialize(&mut writer)?;
        Ok(())
    }

    pub fn pipeline_market_info(ctx: Context<MarketInfoAccounts>) -> Result<()> {
        let curve = &ctx.accounts.curve;
        let info = psi::MarketInfo {
            mints: vec![curve.token_mint.to_bytes(), curve.quote_mint.to_bytes()],
            vaults: vec![curve.token_vault.to_bytes(), curve.quote_vault.to_bytes()],
            supports_exact_out: true,
        };
        // Pipeline takes its fee in the quote on buys and on sells, whatever the quote is,
        // so it never needs to hold the launched token.
        set_return_data(&psi::encode_market_info(&info, Some(QUOTE_INDEX)));
        Ok(())
    }

    /// The only strategy-specific account a swap needs is the output vault.
    pub fn pipeline_resolve_accounts(
        ctx: Context<ReadTrade>,
        request: psi::ResolveRequest,
    ) -> Result<()> {
        let (_, output_vault) = ctx.accounts.curve.vaults(&request.trade)?;
        let result = psi::ResolveResult {
            accounts: vec![psi::AccountRef {
                address: output_vault.to_bytes(),
                writable: true,
            }],
            complete: true,
        };
        set_return_data(&borsh_encode(&result)?);
        Ok(())
    }

    pub fn pipeline_quote(ctx: Context<ReadTrade>, request: psi::TradeRequest) -> Result<()> {
        let clock = Clock::get()?;
        let fill = ctx.accounts.curve.fill(&request, request.amount, &clock)?;
        let quote = psi::QuoteResult {
            amount_in: fill.amount_in,
            amount_out: fill.amount_out,
        };
        set_return_data(&borsh_encode(&quote)?);
        Ok(())
    }

    /// Remaining accounts: the output vault, then any transfer-hook accounts.
    pub fn pipeline_swap<'info>(
        ctx: Context<'info, SwapAccounts<'info>>,
        request: psi::SwapRequest,
    ) -> Result<()> {
        let curve = &ctx.accounts.curve;
        require_keys_eq!(
            ctx.accounts.market_signer.key(),
            curve.market_signer,
            CurveError::NotPipeline
        );
        let trade = &request.trade;
        let (input_vault, output_vault) = curve.vaults(trade)?;
        require_keys_eq!(
            ctx.accounts.input_vault.key(),
            input_vault,
            CurveError::WrongAccount
        );
        let output_vault_info = ctx
            .remaining_accounts
            .first()
            .ok_or(CurveError::WrongAccount)?;
        require_keys_eq!(
            output_vault_info.key(),
            output_vault,
            CurveError::WrongAccount
        );
        // The trader's accounts are never the curve's own: a transfer from a vault to itself
        // succeeds without moving anything, and the fill would be recorded all the same.
        for trader_account in [&ctx.accounts.trader_input, &ctx.accounts.trader_output] {
            require!(
                trader_account.key() != curve.token_vault
                    && trader_account.key() != curve.quote_vault,
                CurveError::WrongAccount
            );
        }
        let hook_accounts = &ctx.remaining_accounts[1..];

        let buying = trade.input_index == QUOTE_INDEX;
        // A buyer's account may be left over from an earlier mint at an existing mint's
        // address, and then what it buys could never be sold or redeemed.
        require!(
            !buying || can_send(&ctx.accounts.trader_output)?,
            CurveError::AccountCannotSend
        );
        let reserve_in = if buying {
            curve.quote_reserve
        } else {
            curve.token_reserve
        };
        let vault_in_balance = token_balance(&ctx.accounts.input_vault)?;
        let received = psi::credited_input(vault_in_balance, reserve_in, request.amount_sent);
        let clock = Clock::get()?;
        let amount = match trade.mode {
            TradeMode::ExactIn => received,
            TradeMode::ExactOut => trade.amount,
        };
        let fill = curve.fill(trade, amount, &clock)?;
        require!(fill.amount_in <= received, CurveError::InsufficientInput);
        let refund = received - fill.amount_in;
        let launch_bps = curve.launch_fee_now(clock.slot);
        let launch_share = launch_fee_share(fill.fee, curve.curve_fee_bps, launch_bps);

        let bump = [curve.bump];
        let seeds = curve.signer_seeds(&bump);
        let curve_info = ctx.accounts.curve.to_account_info();
        if refund > 0 {
            transfer_checked(
                &ctx.accounts.input_token_program,
                &ctx.accounts.input_vault,
                &ctx.accounts.input_mint,
                &ctx.accounts.trader_input,
                &curve_info,
                hook_accounts,
                refund,
                &[&seeds[..]],
            )?;
        }
        if fill.amount_out > 0 {
            transfer_checked(
                &ctx.accounts.output_token_program,
                output_vault_info,
                &ctx.accounts.output_mint,
                &ctx.accounts.trader_output,
                &curve_info,
                hook_accounts,
                fill.amount_out,
                &[&seeds[..]],
            )?;
        }

        let input_balance = token_balance(&ctx.accounts.input_vault)?;
        let output_balance = token_balance(output_vault_info)?;
        let curve = &mut ctx.accounts.curve;
        curve.sold = fill.after.sold;
        curve.raised = fill.after.raised;
        curve.launch_fees += launch_share;
        curve.creator_fees += fill.fee - launch_share;
        if buying {
            curve.quote_reserve = input_balance;
            curve.token_reserve = output_balance;
        } else {
            curve.token_reserve = input_balance;
            curve.quote_reserve = output_balance;
        }
        if fill.after.is_complete() {
            curve.status = Status::Complete;
            curve.completed_at = clock.unix_timestamp;
        }
        Ok(())
    }

    /// Custom action for existing-mint launches: deposits tokens into the curve. The
    /// curve opens once its vault holds the whole supply. Remaining accounts are
    /// transfer-hook accounts.
    pub fn fund_curve<'info>(ctx: Context<'info, FundCurve<'info>>, amount: u64) -> Result<()> {
        require!(
            ctx.accounts.curve.status == Status::AwaitingFunds,
            CurveError::WrongStatus
        );
        transfer_checked(
            &ctx.accounts.token_program,
            &ctx.accounts.funder_token,
            &ctx.accounts.token_mint,
            &ctx.accounts.token_vault,
            &ctx.accounts.funder.to_account_info(),
            ctx.remaining_accounts,
            amount,
            &[],
        )?;
        let balance = token_balance(&ctx.accounts.token_vault)?;
        let clock = Clock::get()?;
        if balance >= ctx.accounts.curve.total_supply {
            // The curve opens only holding every unit of the mint: exactly its declared
            // supply in its vault, plus transfer fees withheld in the vault or the mint,
            // which nobody can withdraw. Otherwise units it never sold could be sold back or
            // redeemed against its buyers' quote, and units beyond the declared supply would
            // reach the leftover recipient at graduation outside the split and its vesting.
            let supply = existing_mint_supply(&ctx.accounts.token_mint, clock.epoch)?;
            let held = (balance as u128)
                + withheld_fees_or_zero(&ctx.accounts.token_vault) as u128
                + mint_withheld_fees(&ctx.accounts.token_mint)? as u128;
            require!(
                balance == ctx.accounts.curve.total_supply && held == supply as u128,
                CurveError::UnsafeExistingMint
            );
        }
        let curve = &mut ctx.accounts.curve;
        curve.token_reserve = balance;
        if balance >= curve.total_supply {
            curve.status = Status::Trading;
            curve.start_slot = clock.slot;
            curve.trading_opens_slot = clock.slot.saturating_add(curve.trading_delay_slots);
            curve.opened_at = clock.unix_timestamp;
        }
        Ok(())
    }

    /// Custom action for existing-mint launches that haven't opened, or that reached their
    /// deadline with nothing sold: the leftover recipient cancels the launch and takes back
    /// every token in the curve, as nobody holds tokens bought from it. Anyone can deposit
    /// before a curve opens, and the whole vault goes to the leftover recipient, so whoever
    /// funds a launch trusts its leftover recipient with the deposit. The curve is closed
    /// for good. Remaining accounts are transfer-hook accounts.
    pub fn cancel_launch<'info>(ctx: Context<'info, CancelLaunch<'info>>) -> Result<()> {
        require!(
            ctx.accounts.curve.cancellable(Clock::get()?.unix_timestamp),
            CurveError::WrongStatus
        );
        let amount = token_balance(&ctx.accounts.token_vault)?;
        if amount > 0 {
            let curve = &ctx.accounts.curve;
            let bump = [curve.bump];
            let seeds = curve.signer_seeds(&bump);
            transfer_checked(
                &ctx.accounts.token_program,
                &ctx.accounts.token_vault,
                &ctx.accounts.token_mint,
                &ctx.accounts.destination,
                &ctx.accounts.curve.to_account_info(),
                ctx.remaining_accounts,
                amount,
                &[&seeds[..]],
            )?;
        }
        let balance = token_balance(&ctx.accounts.token_vault)?;
        let curve = &mut ctx.accounts.curve;
        curve.status = Status::Cancelled;
        curve.token_reserve = balance;
        Ok(())
    }

    /// Custom action: the fee recipient withdraws the curve fees collected so far, and once the
    /// curve is past its deadline or cancelled, gifts to the quote vault (those that arrive after
    /// the first `redeem` stay in the curve). Remaining accounts are transfer-hook accounts.
    pub fn claim_creator_fees<'info>(ctx: Context<'info, ClaimCreatorFees<'info>>) -> Result<()> {
        // Gifts are paid out here even if nobody ever redeems (the first `redeem` would
        // book them otherwise). Launch fees never are: see `gifts_owed`.
        let now = Clock::get()?.unix_timestamp;
        let quote_vault_balance = token_balance(&ctx.accounts.quote_vault)?;
        let curve = &ctx.accounts.curve;
        let amount = curve.creator_fees + curve.gifts_owed(quote_vault_balance, now);
        if amount > 0 {
            let curve = &ctx.accounts.curve;
            let bump = [curve.bump];
            let seeds = curve.signer_seeds(&bump);
            transfer_checked(
                &ctx.accounts.quote_token_program,
                &ctx.accounts.quote_vault,
                &ctx.accounts.quote_mint,
                &ctx.accounts.destination,
                &ctx.accounts.curve.to_account_info(),
                ctx.remaining_accounts,
                amount,
                &[&seeds[..]],
            )?;
        }
        let balance = token_balance(&ctx.accounts.quote_vault)?;
        let curve = &mut ctx.accounts.curve;
        curve.creator_fees = 0;
        curve.quote_reserve = balance;
        Ok(())
    }

    /// Custom action: the fee recipient names a new fee recipient.
    pub fn set_fee_recipient(ctx: Context<SetFeeRecipient>, new_recipient: Pubkey) -> Result<()> {
        ctx.accounts.curve.fee_recipient = new_recipient;
        Ok(())
    }

    /// Custom action: the allocation owner claims the creator allocation unlocked so far.
    /// Nothing unlocks before graduation. Without vesting the whole allocation unlocks at
    /// graduation; with vesting it unlocks linearly from graduation. Remaining accounts are
    /// transfer-hook accounts.
    pub fn claim_allocation<'info>(ctx: Context<'info, ClaimAllocation<'info>>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let amount = ctx.accounts.curve.claimable_allocation(now);
        if amount > 0 {
            let curve = &ctx.accounts.curve;
            let bump = [curve.bump];
            let seeds = curve.signer_seeds(&bump);
            transfer_checked(
                &ctx.accounts.token_program,
                &ctx.accounts.token_vault,
                &ctx.accounts.token_mint,
                &ctx.accounts.destination,
                &ctx.accounts.curve.to_account_info(),
                ctx.remaining_accounts,
                amount,
                &[&seeds[..]],
            )?;
        }
        let balance = token_balance(&ctx.accounts.token_vault)?;
        let curve = &mut ctx.accounts.curve;
        curve.allocation_claimed += amount;
        curve.token_reserve = balance;
        Ok(())
    }

    /// Custom action: the leftover recipient of an existing-mint launch claims the
    /// tokens left over at graduation. Remaining accounts are transfer-hook accounts.
    pub fn claim_leftover<'info>(ctx: Context<'info, ClaimLeftover<'info>>) -> Result<()> {
        let amount = ctx.accounts.curve.leftover_owed;
        if amount > 0 {
            let curve = &ctx.accounts.curve;
            let bump = [curve.bump];
            let seeds = curve.signer_seeds(&bump);
            transfer_checked(
                &ctx.accounts.token_program,
                &ctx.accounts.token_vault,
                &ctx.accounts.token_mint,
                &ctx.accounts.destination,
                &ctx.accounts.curve.to_account_info(),
                ctx.remaining_accounts,
                amount,
                &[&seeds[..]],
            )?;
        }
        let balance = token_balance(&ctx.accounts.token_vault)?;
        let curve = &mut ctx.accounts.curve;
        curve.leftover_owed = 0;
        curve.token_reserve = balance;
        Ok(())
    }

    /// Custom action, permissionless once the curve is complete and until
    /// [`GRADUATION_WINDOW_SECONDS`] after: seeds a new market on the target strategy with
    /// the raised quote (less creator fees and the caller's reward, plus any launch fees)
    /// and the tokens worth that much at the final price.
    ///
    /// Only two escrows owned by `["seed", curve]` and a rent payer `["rent", curve]`
    /// funded with at most `max_rent_lamports` from the caller are exposed to the target.
    /// Leftover tokens are burned (new mints) or owed to the leftover recipient, who claims
    /// them with `claim_leftover`.
    ///
    /// The target's own `pipeline_market_info` then names the new market's vaults, which
    /// must have received everything the target took from the escrows. Unless the curve's
    /// price tolerance is 100%, the new market must also quote a small buy and a small
    /// sell whose mid price is within the tolerance of the price the curve offered it.
    /// Otherwise the whole graduation reverts.
    ///
    /// Remaining accounts, in order:
    /// 1. the target's own seed accounts, which must include the new market's vaults,
    ///    ending with `hook_accounts` transfer-hook accounts, which are also used for this
    ///    program's own transfers;
    /// 2. `buy_quote_accounts` accounts for the target's quote of a buy (quote in, token
    ///    out) on the new market: the fixed trade accounts
    ///    (`pipeline_strategy_interface::trade_accounts`, with the new market's quote
    ///    vault as the input vault), then whatever the target's
    ///    `pipeline_resolve_accounts` lists for that trade;
    /// 3. `sell_quote_accounts` accounts for a sell (token in, quote out), the same way;
    /// 4. `market_info_accounts` accounts the target's `pipeline_market_info` reads after
    ///    the new market state, passed read-only.
    pub fn graduate<'info>(
        ctx: Context<'info, Graduate<'info>>,
        max_rent_lamports: u64,
        hook_accounts: u8,
        buy_quote_accounts: u8,
        sell_quote_accounts: u8,
        market_info_accounts: u8,
    ) -> Result<()> {
        let clock = Clock::get()?;
        let accounts = &ctx.accounts;
        let curve = &accounts.curve;
        require!(curve.status == Status::Complete, CurveError::WrongStatus);
        require!(
            clock.unix_timestamp < curve.graduation_closes_at(),
            CurveError::GraduationClosed
        );
        let target = curve.target_program;
        require_registered_strategy(
            &target,
            &accounts.target_program,
            &accounts.target_registration,
        )?;
        require_keys_eq!(
            accounts.lp_recipient.key(),
            curve.lp_recipient,
            CurveError::WrongAccount
        );
        let tail_count = buy_quote_accounts as usize
            + sell_quote_accounts as usize
            + market_info_accounts as usize;
        let seed_count = ctx
            .remaining_accounts
            .len()
            .checked_sub(tail_count)
            .ok_or(CurveError::WrongAccount)?;
        let (seed_accounts, tail) = ctx.remaining_accounts.split_at(seed_count);
        let (buy_accounts, tail) = tail.split_at(buy_quote_accounts as usize);
        let (sell_accounts, info_accounts) = tail.split_at(sell_quote_accounts as usize);
        let hook_count = hook_accounts as usize;
        require!(hook_count <= seed_count, CurveError::WrongAccount);
        let hooks = &seed_accounts[seed_count - hook_count..];

        // Raises a wrapped-SOL vault to what the records and today's rent need, before
        // anything is measured. The caller pays any shortfall.
        top_up_native_vault(
            &accounts.caller.to_account_info(),
            &accounts.quote_vault,
            &accounts.quote_mint,
            &accounts.quote_token_program,
            curve
                .raised
                .saturating_add(curve.launch_fees)
                .saturating_add(curve.creator_fees),
        )?;

        // The seed is what the curve's own records say it holds for the pool: the quote
        // raised plus launch fees, and the tokens it hasn't sold. Anything sent to the
        // vaults on top (a gift) is left out, so nobody can move the seed the target was
        // checked against at launch by sending a few units, and the vaults can only hold
        // more than the records, never less.
        let quote_booked = curve
            .raised
            .checked_add(curve.launch_fees)
            .ok_or(CurveError::NothingToGraduate)?;
        let quote_held = token_balance(&accounts.quote_vault)?
            .checked_sub(curve.creator_fees)
            .ok_or(CurveError::NothingToGraduate)?;
        let reward = curve.graduation_reward;
        let quote_before_reward = quote_booked.min(quote_held);
        let quote_available = quote_before_reward
            .checked_sub(reward)
            .ok_or(CurveError::NothingToGraduate)?;
        let allocation_left = curve.allocation_total - curve.allocation_claimed;
        let tokens_booked = curve
            .total_supply
            .checked_sub(curve.sold)
            .ok_or(CurveError::NothingToGraduate)?;
        let tokens_available = token_balance(&accounts.token_vault)?
            .min(tokens_booked)
            .checked_sub(allocation_left)
            .ok_or(CurveError::NothingToGraduate)?;
        let math = curve.math();
        let (pool_quote, pool_tokens) = math
            .graduation_amounts(quote_available, tokens_available)
            .ok_or(CurveError::NothingToGraduate)?;
        // The tokens the reward's quote would have been paired with. On an existing mint
        // they stay in the curve for good rather than going to the leftover recipient, so
        // the reward is worth at most its quote (decision 66), as on a new mint, where
        // they are burned with the rest of the leftover.
        let reward_tokens = if reward > 0 {
            math.graduation_amounts(quote_before_reward, tokens_available)
                .map_or(0, |(_, tokens)| tokens.saturating_sub(pool_tokens))
        } else {
            0
        };

        let curve_key = curve.key();
        let bump = [curve.bump];
        let curve_seeds = curve.signer_seeds(&bump);
        let (_, seed_bump) =
            Pubkey::find_program_address(&[b"seed", curve_key.as_ref()], &crate::ID);
        let (_, rent_bump) =
            Pubkey::find_program_address(&[b"rent", curve_key.as_ref()], &crate::ID);
        let seed_signer: &[&[u8]] = &[b"seed", curve_key.as_ref(), &[seed_bump]];
        let rent_signer: &[&[u8]] = &[b"rent", curve_key.as_ref(), &[rent_bump]];
        let curve_info = accounts.curve.to_account_info();

        // Move the seed amounts into the escrows. The target is offered what actually
        // arrived, which is less than what was sent for tokens with a transfer fee.
        let mut seeded = [0u64; 2];
        for (i, (escrow, mint, program, vault, amount)) in [
            (
                &accounts.token_escrow,
                &accounts.token_mint,
                &accounts.token_program,
                &accounts.token_vault,
                pool_tokens,
            ),
            (
                &accounts.quote_escrow,
                &accounts.quote_mint,
                &accounts.quote_token_program,
                &accounts.quote_vault,
                pool_quote,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            associated_token::create_idempotent(CpiContext::new(
                accounts.associated_token_program.key(),
                associated_token::Create {
                    payer: accounts.caller.to_account_info(),
                    associated_token: escrow.to_account_info(),
                    authority: accounts.seed_authority.to_account_info(),
                    mint: mint.to_account_info(),
                    system_program: accounts.system_program.to_account_info(),
                    token_program: program.to_account_info(),
                },
            ))?;
            let before = token_balance(escrow)?;
            transfer_checked(
                program,
                vault,
                mint,
                escrow,
                &curve_info,
                hooks,
                amount,
                &[&curve_seeds[..]],
            )?;
            seeded[i] = token_balance(escrow)? - before;
        }
        require!(
            seeded[0] > 0 && seeded[1] > 0,
            CurveError::NothingToGraduate
        );
        let token_escrow_before = token_balance(&accounts.token_escrow)?;
        let quote_escrow_before = token_balance(&accounts.quote_escrow)?;

        // The target must create the market state now, not point at one that already
        // exists (lamports sent to the address in advance are fine).
        // Nor may it be one of the curve's own signing PDAs: the target would then see its
        // market state signed for, and assets held by it could never move again.
        require!(
            *accounts.new_market_state.owner == SYSTEM_PROGRAM_ID
                && accounts.new_market_state.data_is_empty()
                && accounts.new_market_state.key() != accounts.seed_authority.key()
                && accounts.new_market_state.key() != accounts.rent_payer.key(),
            CurveError::WrongAccount
        );

        // Pipeline must be able to record the new market. Its record lives at a fixed
        // address for the target and market state, and records are permanent, so a
        // market state address used before (and since closed) could only graduate into a
        // market the router refuses to register.
        let new_market_record =
            pipeline_market_signer_for(&target, &accounts.new_market_state.key());
        require_keys_eq!(
            accounts.new_market_record.key(),
            new_market_record,
            CurveError::WrongAccount
        );
        require!(
            accounts.new_market_record.data_is_empty(),
            CurveError::MarketAlreadyRecorded
        );
        // Its fee accounts, which are read after seeding.
        let new_fee_authority = pipeline_fee_authority(&new_market_record);
        for (account, mint, token_program) in [
            (
                &accounts.token_fee_account,
                &curve.token_mint,
                &curve.token_program,
            ),
            (
                &accounts.quote_fee_account,
                &curve.quote_mint,
                &curve.quote_program,
            ),
        ] {
            require_keys_eq!(
                account.key(),
                associated_token::get_associated_token_address_with_program_id(
                    &new_fee_authority,
                    mint,
                    token_program,
                ),
                CurveError::WrongAccount
            );
        }

        // Fund the rent payer with the caller's bounded SOL.
        if max_rent_lamports > 0 {
            invoke_signed(
                &system_instruction::transfer(
                    accounts.caller.key,
                    accounts.rent_payer.key,
                    max_rent_lamports,
                ),
                &[
                    accounts.caller.to_account_info(),
                    accounts.rent_payer.to_account_info(),
                ],
                &[],
            )?;
        }

        // What the target's own accounts hold before seeding, and the transfer fees they
        // have withheld, so the new market's vaults can be checked for what they received.
        let seed_balances_before: Vec<u64> =
            seed_accounts.iter().map(token_balance_or_zero).collect();
        let seed_withheld_before: Vec<u64> =
            seed_accounts.iter().map(withheld_fees_or_zero).collect();

        // Call the target's `pipeline_seed_liquidity`. The account lists are sized once:
        // the heap is a bump allocator that never frees, so a list that grows leaves each
        // smaller copy behind.
        let mut metas = Vec::with_capacity(11 + seed_accounts.len());
        metas.extend([
            AccountMeta::new_readonly(accounts.seed_authority.key(), true),
            AccountMeta::new(accounts.new_market_state.key(), false),
            AccountMeta::new(accounts.rent_payer.key(), true),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(accounts.lp_recipient.key(), false),
            AccountMeta::new_readonly(accounts.token_mint.key(), false),
            AccountMeta::new(accounts.token_escrow.key(), false),
            AccountMeta::new_readonly(accounts.token_program.key(), false),
            AccountMeta::new_readonly(accounts.quote_mint.key(), false),
            AccountMeta::new(accounts.quote_escrow.key(), false),
            AccountMeta::new_readonly(accounts.quote_token_program.key(), false),
        ]);
        let mut infos = Vec::with_capacity(12 + seed_accounts.len());
        infos.extend([
            accounts.seed_authority.to_account_info(),
            accounts.new_market_state.to_account_info(),
            accounts.rent_payer.to_account_info(),
            accounts.system_program.to_account_info(),
            accounts.lp_recipient.to_account_info(),
            accounts.token_mint.to_account_info(),
            accounts.token_escrow.to_account_info(),
            accounts.token_program.to_account_info(),
            accounts.quote_mint.to_account_info(),
            accounts.quote_escrow.to_account_info(),
            accounts.quote_token_program.to_account_info(),
        ]);
        for account in seed_accounts {
            metas.push(if account.is_writable {
                AccountMeta::new(account.key(), false)
            } else {
                AccountMeta::new_readonly(account.key(), false)
            });
            infos.push(account.clone());
        }
        infos.push(accounts.target_program.to_account_info());
        invoke_signed(
            &Instruction {
                program_id: target,
                accounts: metas,
                data: seed_request_data(
                    psi::discriminator::SEED_LIQUIDITY,
                    seeded,
                    &curve.target_seed_data,
                ),
            },
            &infos,
            &[seed_signer, rent_signer],
        )?;

        // The target must have created the market and left the rent payer a plain
        // system account.
        require_keys_eq!(
            *accounts.new_market_state.owner,
            target,
            CurveError::TargetFailed
        );
        require_keys_eq!(
            *accounts.rent_payer.owner,
            SYSTEM_PROGRAM_ID,
            CurveError::TargetFailed
        );
        require!(
            accounts.rent_payer.data_is_empty(),
            CurveError::TargetFailed
        );
        // The target must take the whole seed. Whatever it left would stay in the
        // escrows for good, and none of it belongs to anyone but the market: taking a sliver
        // would let a target open a token market while the raise stayed behind.
        let token_taken = token_escrow_before
            .checked_sub(token_balance(&accounts.token_escrow)?)
            .ok_or(CurveError::TargetFailed)?;
        let quote_taken = quote_escrow_before
            .checked_sub(token_balance(&accounts.quote_escrow)?)
            .ok_or(CurveError::TargetFailed)?;
        require!(
            token_taken >= seeded[0] && quote_taken >= seeded[1],
            CurveError::TargetFailed
        );

        // The accounts after the per-mint ones are the caller's choice, not the creator's.
        // Bind the seed to the market: the vaults the target itself declares for the new
        // market must be held by the new market state and have received the seed, so a
        // caller can't have a target that fills whichever accounts it is given send the
        // pool elsewhere.
        let new_sides = NewVaults {
            target: &accounts.target_program,
            market_state: &accounts.new_market_state,
            fee_authority: new_fee_authority,
            fee_accounts: [&accounts.token_fee_account, &accounts.quote_fee_account],
            info_accounts,
            seed_accounts,
            balances_before: &seed_balances_before,
            withheld_before: &seed_withheld_before,
            excluded: [
                curve.token_vault,
                curve.quote_vault,
                accounts.token_escrow.key(),
                accounts.quote_escrow.key(),
            ],
        }
        .check(
            [
                (&accounts.token_mint, curve.token_program, seeded[0]),
                (&accounts.quote_mint, curve.quote_program, seeded[1]),
            ],
            clock.epoch,
        )?;

        // The new market must quote the price it was offered. The probes are 0.1% of each
        // side and the market's own quotes decide, so this shows the market quotes the
        // offered mid price within the tolerance; it doesn't show the market's depth, its
        // spread or that it holds what it was offered. A curve whose target can't pass it
        // refunds once the graduation window closes.
        if curve.price_tolerance_bps < MAX_PRICE_TOLERANCE_BPS {
            let new_market = NewMarket {
                target: &accounts.target_program,
                market_signer: new_market_record,
                market_state: accounts.new_market_state.key(),
                token_mint: curve.token_mint,
                quote_mint: curve.quote_mint,
                token_program: curve.token_program,
                quote_program: curve.quote_program,
                sides: new_sides.sides,
            };
            // The price offered is the seed less the transfer fees charged on its way into
            // the market's vaults, which no target can avoid.
            let [token_offered, quote_offered] = new_sides.delivered;
            let buy = new_market.quote(buy_accounts, true, math::probe_amount(quote_offered))?;
            let sell = new_market.quote(sell_accounts, false, math::probe_amount(token_offered))?;
            let probes = math::Probes {
                buy_quote_in: buy.amount_in,
                buy_tokens_out: buy.amount_out,
                sell_tokens_in: sell.amount_in,
                sell_quote_out: sell.amount_out,
            };
            require!(
                math::mid_price_within(
                    quote_offered,
                    token_offered,
                    &probes,
                    curve.price_tolerance_bps
                ),
                CurveError::PoolOffPrice
            );
        }

        // The target took the whole seed, so anything left in the escrows is a gift someone
        // sent there. It stays: moving it would add transfers whose amount a stranger
        // chooses, and with them the hook accounts and rent the caller has to provide.

        // Pay the caller's reward.
        if curve.graduation_reward > 0 {
            transfer_checked(
                &accounts.quote_token_program,
                &accounts.quote_vault,
                &accounts.quote_mint,
                &accounts.reward_account,
                &curve_info,
                hooks,
                curve.graduation_reward,
                &[&curve_seeds[..]],
            )?;
        }

        // Tokens neither seeded nor owed to the allocation owner.
        let leftover = token_balance(&accounts.token_vault)? - allocation_left;
        let mut leftover_owed = 0;
        if leftover > 0 {
            if curve.new_mint {
                token_interface::burn(
                    CpiContext::new_with_signer(
                        accounts.token_program.key(),
                        token_interface::Burn {
                            mint: accounts.token_mint.to_account_info(),
                            from: accounts.token_vault.to_account_info(),
                            authority: curve_info.clone(),
                        },
                        &[&curve_seeds[..]],
                    ),
                    leftover,
                )?;
            } else {
                // Owed, not pushed: the recipient claims it with `claim_leftover`, so
                // nothing the recipient does to its own accounts can block graduation.
                leftover_owed = leftover.saturating_sub(reward_tokens);
            }
        }

        // Return the rent payer's unspent SOL.
        let unspent = accounts.rent_payer.lamports();
        if unspent > 0 {
            invoke_signed(
                &system_instruction::transfer(
                    accounts.rent_payer.key,
                    accounts.caller.key,
                    unspent,
                ),
                &[
                    accounts.rent_payer.to_account_info(),
                    accounts.caller.to_account_info(),
                ],
                &[rent_signer],
            )?;
        }

        let token_balance_after = token_balance(&accounts.token_vault)?;
        let quote_balance_after = token_balance(&accounts.quote_vault)?;
        let new_market_state = accounts.new_market_state.key();
        let curve = &mut ctx.accounts.curve;
        // Whatever quote is left (the creator's fees and any gifts) goes to the fee
        // recipient rather than staying stranded in a closed curve.
        curve.creator_fees = quote_balance_after;
        curve.leftover_owed = leftover_owed;
        curve.token_reserve = token_balance_after;
        curve.quote_reserve = quote_balance_after;
        curve.status = Status::Graduated;
        curve.graduated_at = clock.unix_timestamp;
        curve.graduated_program = target;
        curve.graduated_market_state = new_market_state;
        Ok(())
    }

    /// Custom action, permissionless once the curve has graduated: pays the launch's bounty
    /// to `recipient`, which the caller chooses.
    ///
    /// It waits until the new market is on Pipeline and the fee accounts for the token and
    /// the quote exist, so the bounty pays for the whole job: someone who only graduated
    /// would leave the rest to others. Put it at the end of the transaction that does the
    /// job, as anyone may claim once it is done.
    ///
    /// With no bounty left (already paid, or a curve from before version 1.7) it pays
    /// nothing and succeeds.
    pub fn claim_bounty(ctx: Context<ClaimBounty>) -> Result<()> {
        let accounts = &ctx.accounts;
        let curve = &accounts.curve;
        require!(curve.status == Status::Graduated, CurveError::BountyNotDue);
        let market =
            pipeline_market_signer_for(&curve.graduated_program, &curve.graduated_market_state);
        require_keys_eq!(
            accounts.market_record.key(),
            market,
            CurveError::WrongAccount
        );
        // `graduate` requires the record to be empty, so this one is the new market's.
        require!(
            accounts.market_record.owner.to_bytes() == psi::PIPELINE_PROGRAM_ID
                && !accounts.market_record.data_is_empty(),
            CurveError::BountyNotDue
        );
        let fee_authority = pipeline_fee_authority(&market);
        for (account, mint, token_program) in [
            (
                &accounts.token_fee_account,
                &curve.token_mint,
                &curve.token_program,
            ),
            (
                &accounts.quote_fee_account,
                &curve.quote_mint,
                &curve.quote_program,
            ),
        ] {
            require_keys_eq!(
                account.key(),
                associated_token::get_associated_token_address_with_program_id(
                    &fee_authority,
                    mint,
                    token_program,
                ),
                CurveError::WrongAccount
            );
            require!(
                account.owner == token_program && !account.data_is_empty(),
                CurveError::BountyNotDue
            );
        }
        pay_bounty(curve, &accounts.recipient)
    }

    /// Custom action, permissionless once the curve can never graduate (it refunds or was
    /// cancelled): sends the launch's bounty to the fee recipient's wallet.
    pub fn return_bounty(ctx: Context<ReturnBounty>) -> Result<()> {
        let curve = &ctx.accounts.curve;
        require!(
            curve.status == Status::Cancelled || curve.refunds_open(Clock::get()?.unix_timestamp),
            CurveError::BountyNotDue
        );
        pay_bounty(curve, &ctx.accounts.fee_recipient)
    }

    /// Custom action, for any holder once the curve refunds: returns `amount` tokens to
    /// the curve for the same share of the refund pool per token as every other holder.
    ///
    /// Refunds open when a complete curve hasn't graduated within
    /// [`GRADUATION_WINDOW_SECONDS`], or when a curve with a deadline hasn't completed by
    /// it. The first `redeem` fixes the rate for good: the refund pool over the tokens the
    /// curve sold. After the graduation window, the pool is the quote vault less the
    /// creator's unclaimed curve fees (so the raise, launch fees and any donations). After
    /// a deadline, the pool is the quote raised only, so the rate is the average price
    /// paid and never above what a last-second buyer pays. Donations then go to the fee
    /// recipient, and launch fees stay in the curve for good: paid to the creator, they
    /// would make failing worth more than graduating. Each `redeem` pays `floor(received × pool / sold)` for the tokens
    /// that actually arrive, so redemptions in any order and size never pay out more than
    /// the pool. Redeemed tokens stay in the curve for good, like its unsold tokens and
    /// the forfeited allocation. Remaining accounts are transfer-hook accounts, used for
    /// both transfers.
    pub fn redeem<'info>(ctx: Context<'info, Redeem<'info>>, amount: u64) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let accounts = &ctx.accounts;
        let curve = &accounts.curve;
        require!(curve.refunds_open(now), CurveError::RefundsNotOpen);
        let mut gifts = 0;
        let (refund_quote, refund_tokens) = if curve.status == Status::Refunding {
            (curve.refund_quote, curve.refund_tokens)
        } else {
            // The creator's curve fees stay claimable, so they come out first. If rent rose and a
            // wrapped-SOL vault was synced, this can saturate at 0 until the vault is topped up.
            let quote_vault_balance = token_balance(&accounts.quote_vault)?;
            let held = quote_vault_balance.saturating_sub(curve.creator_fees);
            gifts = curve.gifts_owed(quote_vault_balance, now);
            let pool = match curve.status {
                Status::Trading => held.min(curve.raised),
                _ => held,
            };
            (pool, curve.sold)
        };

        // Measured, because tokens with a transfer fee arrive short.
        let token_before = token_balance(&accounts.token_vault)?;
        transfer_checked(
            &accounts.token_program,
            &accounts.holder_token,
            &accounts.token_mint,
            &accounts.token_vault,
            &accounts.holder.to_account_info(),
            ctx.remaining_accounts,
            amount,
            &[],
        )?;
        let received = token_balance(&accounts.token_vault)? - token_before;
        let redeemed = curve
            .redeemed
            .checked_add(received)
            .filter(|total| *total <= refund_tokens)
            .ok_or(CurveError::RedemptionsExceedSold)?;
        let payout = math::refund_payout(received, refund_quote, refund_tokens)
            .filter(|payout| *payout > 0)
            .ok_or(CurveError::NothingToRedeem)?;

        let bump = [curve.bump];
        let seeds = curve.signer_seeds(&bump);
        transfer_checked(
            &accounts.quote_token_program,
            &accounts.quote_vault,
            &accounts.quote_mint,
            &accounts.destination,
            &curve.to_account_info(),
            ctx.remaining_accounts,
            payout,
            &[&seeds[..]],
        )?;

        let token_balance_after = token_balance(&accounts.token_vault)?;
        let quote_balance_after = token_balance(&accounts.quote_vault)?;
        let curve = &mut ctx.accounts.curve;
        curve.status = Status::Refunding;
        curve.creator_fees += gifts;
        curve.refund_quote = refund_quote;
        curve.refund_tokens = refund_tokens;
        curve.redeemed = redeemed;
        curve.token_reserve = token_balance_after;
        curve.quote_reserve = quote_balance_after;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Parameters and state
// ---------------------------------------------------------------------------------------

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub enum Launch {
    /// Create a Token-2022 mint with built-in metadata at the mint key's
    /// [`new_mint_address`]. `metadata_authority` may later update the metadata; `None`
    /// freezes it.
    NewMint {
        decimals: u8,
        name: String,
        symbol: String,
        uri: String,
        metadata_authority: Option<Pubkey>,
    },
    /// Launch an existing mint, funded with `fund_curve`. Tokens left over at graduation
    /// go to `leftover_recipient`.
    ExistingMint { leftover_recipient: Pubkey },
}

/// What happens to LP tokens or positions the graduation target issues.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LpPolicy {
    /// Held by `["lp", curve]`, which nothing can move: locked for good.
    Locked,
    /// Sent to the incinerator.
    Burn,
    /// Sent to this wallet, which can withdraw the liquidity.
    Creator(Pubkey),
}

/// `create_market` setup data.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct InitParams {
    pub launch: Launch,
    /// Tokens in the launch, including any creator allocation.
    pub total_supply: u64,
    /// Share of `total_supply` sold on the curve.
    pub sold_bps: u16,
    /// Share of `total_supply` seeded into the graduated pool. It must be smaller than
    /// the sold share. Whatever is left after the two shares is the creator allocation.
    pub pool_bps: u16,
    /// Quote to raise (after fees) before the curve completes. With the split, it sets
    /// the starting price and how steep the curve is.
    pub graduation_threshold: u64,
    /// The creator's fee on every curve trade, in the quote token.
    pub curve_fee_bps: u16,
    pub fee_recipient: Pubkey,
    /// Owner of the creator allocation (the supply neither sold nor seeded). Nothing is
    /// claimable before graduation, and the allocation is forfeited if the curve refunds.
    pub allocation_owner: Pubkey,
    /// 0 unlocks the whole allocation at graduation; otherwise it unlocks linearly over
    /// this long from graduation.
    pub vest_seconds: i64,
    /// Optional anti-sniper fee: starts at `launch_fee_bps` and falls to 0 over
    /// `launch_fee_slots`. Proceeds go into the graduated pool, or the refunds if the
    /// graduation window closes. At a missed deadline they stay in the curve for good.
    pub launch_fee_bps: u16,
    pub launch_fee_slots: u64,
    /// Slots after opening before the first trade.
    pub trading_delay_slots: u64,
    /// 0 for none. Otherwise, if the curve hasn't completed this many seconds after it
    /// opened (at setup, or when an existing-mint curve is funded), trading stops and it
    /// refunds.
    pub deadline_seconds: i64,
    /// Registered strategy to graduate into, and its `pipeline_seed_liquidity` data. If
    /// graduation hasn't happened 3 days after completion, the curve refunds.
    pub target_program: Pubkey,
    pub target_seed_data: Vec<u8>,
    pub lp_policy: LpPolicy,
    /// Paid in the quote token to whoever runs `graduate`. At most 1% of
    /// `graduation_threshold`.
    pub graduation_reward: u64,
    /// How far the graduated pool's mid price may be from the price the curve offered
    /// it, in basis points. 10,000 (the most) turns the check off.
    pub price_tolerance_bps: u16,
}

impl InitParams {
    fn validate(&self) -> Result<()> {
        require!(
            self.curve_fee_bps <= MAX_CURVE_FEE_BPS,
            CurveError::BadInitData
        );
        require!(
            self.launch_fee_bps <= MAX_LAUNCH_FEE_BPS,
            CurveError::BadInitData
        );
        // Each is within its own limit by now, so the sum can't overflow.
        require!(
            self.curve_fee_bps + self.launch_fee_bps <= MAX_COMBINED_FEE_BPS,
            CurveError::BadInitData
        );
        require!(
            self.vest_seconds >= 0 && self.deadline_seconds >= 0,
            CurveError::BadInitData
        );
        // A tolerance of 0 never passes: the probes' outputs are rounded down.
        require!(
            self.price_tolerance_bps > 0 && self.price_tolerance_bps <= MAX_PRICE_TOLERANCE_BPS,
            CurveError::BadInitData
        );
        require!(
            self.target_seed_data.len() <= MAX_SEED_DATA,
            CurveError::BadInitData
        );
        require!(
            self.graduation_reward as u128 * BPS as u128
                <= self.graduation_threshold as u128 * MAX_GRADUATION_REWARD_BPS as u128,
            CurveError::BadInitData
        );
        // With the largest combined fee buyers pay up to 20 times the threshold, all of it
        // held in one quote vault, so that must fit in a token account or the curve could
        // become impossible to complete.
        require!(
            self.graduation_threshold as u128 * MAX_FEE_MULTIPLE <= u64::MAX as u128,
            CurveError::BadInitData
        );
        if let Launch::NewMint {
            name, symbol, uri, ..
        } = &self.launch
        {
            require!(
                name.len() <= MAX_NAME && symbol.len() <= MAX_SYMBOL && uri.len() <= MAX_URI,
                CurveError::BadInitData
            );
        }
        Ok(())
    }
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub enum Status {
    /// Existing-mint launch waiting for `fund_curve`.
    AwaitingFunds,
    Trading,
    /// The threshold is reached; waiting for `graduate`.
    Complete,
    Graduated,
    /// Graduation's window closed, or the deadline passed before completion: holders
    /// `redeem`. Set by the first `redeem`; until then the curve keeps its earlier status
    /// but refunds are already open.
    Refunding,
    /// An existing-mint launch cancelled before it opened, or after its deadline with
    /// nothing sold (`cancel_launch`).
    Cancelled,
}

/// The market state of a launch. The version of this layout is the last byte of
/// [`CURVE_DISCRIMINATOR`].
#[account(discriminator = CURVE_DISCRIMINATOR)]
#[derive(InitSpace)]
pub struct Curve {
    pub status: Status,
    /// Whether setup created the mint (and so the curve's seeds omit `params_hash`).
    pub new_mint: bool,
    pub params_hash: [u8; 32],
    pub token_mint: Pubkey,
    pub quote_mint: Pubkey,
    pub token_vault: Pubkey,
    pub quote_vault: Pubkey,
    pub token_program: Pubkey,
    pub quote_program: Pubkey,
    /// The Pipeline market PDA allowed to call `pipeline_swap`.
    pub market_signer: Pubkey,
    pub virtual_quote: u64,
    pub virtual_tokens: u64,
    pub curve_tokens: u64,
    pub graduation_tokens: u64,
    pub threshold: u64,
    pub sold: u64,
    pub raised: u64,
    pub total_supply: u64,
    /// Quote-vault buckets beyond `raised`.
    pub creator_fees: u64,
    pub launch_fees: u64,
    /// Vault balances after the last operation, for crediting swap input.
    pub token_reserve: u64,
    pub quote_reserve: u64,
    pub curve_fee_bps: u16,
    pub fee_recipient: Pubkey,
    pub allocation_owner: Pubkey,
    pub allocation_total: u64,
    pub allocation_claimed: u64,
    pub vest_seconds: i64,
    pub launch_fee_bps: u16,
    pub launch_fee_slots: u64,
    pub trading_delay_slots: u64,
    pub start_slot: u64,
    pub trading_opens_slot: u64,
    /// When the curve opened, as a Unix timestamp (0 until an existing-mint curve is
    /// funded). The deadline counts from here.
    pub opened_at: i64,
    pub deadline_seconds: i64,
    pub target_program: Pubkey,
    #[max_len(MAX_SEED_DATA)]
    pub target_seed_data: Vec<u8>,
    pub lp_recipient: Pubkey,
    pub leftover_recipient: Pubkey,
    /// Existing-mint launches: tokens left over at graduation, claimable by the
    /// leftover recipient.
    pub leftover_owed: u64,
    pub graduation_reward: u64,
    pub price_tolerance_bps: u16,
    pub completed_at: i64,
    pub graduated_at: i64,
    pub graduated_program: Pubkey,
    pub graduated_market_state: Pubkey,
    /// Refunds: the quote shared out and the tokens it is shared between, fixed by the
    /// first `redeem`, and the tokens redeemed so far.
    pub refund_quote: u64,
    pub refund_tokens: u64,
    pub redeemed: u64,
    pub bump: u8,
}

impl Curve {
    fn math(&self) -> math::Curve {
        math::Curve {
            virtual_quote: self.virtual_quote,
            virtual_tokens: self.virtual_tokens,
            curve_tokens: self.curve_tokens,
            threshold: self.threshold,
            sold: self.sold,
            raised: self.raised,
        }
    }

    fn signer_seeds<'a>(&'a self, bump: &'a [u8]) -> Vec<&'a [u8]> {
        curve_signer_seeds(
            &self.token_mint,
            &self.quote_mint,
            self.new_mint,
            &self.params_hash,
            bump,
        )
    }

    /// Input and output vaults for a trade.
    fn vaults(&self, trade: &psi::TradeRequest) -> Result<(Pubkey, Pubkey)> {
        match (trade.input_index, trade.output_index) {
            (QUOTE_INDEX, TOKEN_INDEX) => Ok((self.quote_vault, self.token_vault)),
            (TOKEN_INDEX, QUOTE_INDEX) => Ok((self.token_vault, self.quote_vault)),
            _ => err!(CurveError::WrongAccount),
        }
    }

    fn launch_fee_now(&self, slot: u64) -> u16 {
        // Decays from when trading opens, so a trading delay doesn't use it up.
        math::launch_fee_bps(
            self.launch_fee_bps,
            self.trading_opens_slot,
            self.launch_fee_slots,
            slot,
        )
    }

    /// When trading stops if the curve hasn't completed, if it has a deadline.
    fn deadline(&self) -> Option<i64> {
        (self.deadline_seconds > 0).then(|| self.opened_at.saturating_add(self.deadline_seconds))
    }

    fn past_deadline(&self, now: i64) -> bool {
        self.deadline().is_some_and(|deadline| now >= deadline)
    }

    /// The first moment a complete curve can no longer graduate.
    fn graduation_closes_at(&self) -> i64 {
        self.completed_at.saturating_add(GRADUATION_WINDOW_SECONDS)
    }

    /// Whether holders may `redeem` now: the curve already refunds, a complete curve's
    /// graduation window has closed, or a trading curve's deadline has passed.
    fn refunds_open(&self, now: i64) -> bool {
        match self.status {
            Status::Refunding => true,
            Status::Complete => now >= self.graduation_closes_at(),
            Status::Trading => self.past_deadline(now),
            Status::AwaitingFunds | Status::Graduated | Status::Cancelled => false,
        }
    }

    /// Whether `cancel_launch` may close the curve: an existing-mint launch from which
    /// nobody holds tokens and nobody can buy any more.
    fn cancellable(&self, now: i64) -> bool {
        match self.status {
            Status::AwaitingFunds => true,
            Status::Trading => !self.new_mint && self.past_deadline(now) && self.sold == 0,
            _ => false,
        }
    }

    /// For a curve past its deadline and not refunding yet, or a cancelled one, what its
    /// quote vault holds beyond its records: gifts, which go to the fee recipient. 0
    /// otherwise.
    ///
    /// Launch fees are neither the fee recipient's nor the refund pool's here, and stay in
    /// the vault for good. The creator chooses the launch fee and can make a launch fail,
    /// so paying them the fees would reward failing. Trading was open until the last
    /// second, so a pool above the average price paid would pay a buy just before the
    /// deadline more than it cost, out of earlier holders' refunds.
    fn gifts_owed(&self, quote_vault_balance: u64, now: i64) -> u64 {
        let failed = match self.status {
            Status::Trading => self.past_deadline(now),
            Status::Cancelled => true,
            _ => false,
        };
        if !failed {
            return 0;
        }
        quote_vault_balance
            .saturating_sub(self.creator_fees)
            .saturating_sub(self.raised)
            .saturating_sub(self.launch_fees)
    }

    /// The single pricing function behind both `pipeline_quote` and `pipeline_swap`.
    fn fill(&self, trade: &psi::TradeRequest, amount: u64, clock: &Clock) -> Result<math::Fill> {
        self.vaults(trade)?;
        require!(self.status == Status::Trading, CurveError::WrongStatus);
        require!(
            !self.past_deadline(clock.unix_timestamp),
            CurveError::TradingClosed
        );
        let slot = clock.slot;
        require!(slot >= self.trading_opens_slot, CurveError::NotOpenYet);
        let fee_bps = self.curve_fee_bps + self.launch_fee_now(slot);
        let curve = self.math();
        let fill = match (trade.input_index == QUOTE_INDEX, trade.mode) {
            (true, TradeMode::ExactIn) => curve.buy_exact_in(amount, fee_bps),
            (true, TradeMode::ExactOut) => curve.buy_exact_out(amount, fee_bps),
            (false, TradeMode::ExactIn) => curve.sell_exact_in(amount, fee_bps),
            (false, TradeMode::ExactOut) => curve.sell_exact_out(amount, fee_bps),
        };
        fill.ok_or(error!(CurveError::CannotFill))
    }

    /// Nothing before graduation (and so nothing if the curve refunds); then all of it, or
    /// linearly over the vesting period.
    fn claimable_allocation(&self, now: i64) -> u64 {
        let unlocked = if self.status != Status::Graduated {
            0
        } else if self.vest_seconds == 0 {
            self.allocation_total
        } else {
            let elapsed = (now - self.graduated_at).clamp(0, self.vest_seconds);
            (self.allocation_total as u128 * elapsed as u128 / self.vest_seconds as u128) as u64
        };
        unlocked.saturating_sub(self.allocation_claimed)
    }
}

/// The launch-fee part of a trade's fee, in proportion to the two fee rates.
fn launch_fee_share(fee: u64, curve_bps: u16, launch_bps: u16) -> u64 {
    let total = curve_bps as u128 + launch_bps as u128;
    if total == 0 {
        return 0;
    }
    (fee as u128 * launch_bps as u128 / total) as u64
}

fn curve_signer_seeds<'a>(
    mint: &'a Pubkey,
    quote_mint: &'a Pubkey,
    new_mint: bool,
    params_hash: &'a [u8; 32],
    bump: &'a [u8],
) -> Vec<&'a [u8]> {
    if new_mint {
        vec![b"curve", mint.as_ref(), bump]
    } else {
        vec![
            b"curve",
            mint.as_ref(),
            quote_mint.as_ref(),
            params_hash.as_ref(),
            bump,
        ]
    }
}

/// The address of the mint a launch creates with `mint_key`, and its bump. The mint key is
/// a fresh keypair that signs the launch, so only its holder can take the address.
///
/// Only this program can create an account there, and it never creates a mint that can be
/// closed. So the address can't have been another mint's before, and no token account for
/// it can exist before the launch. At an address the launcher chose freely, both could:
/// token accounts outlive a closed mint and keep the restrictions it gave them.
pub fn new_mint_address(mint_key: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[b"mint", mint_key.as_ref()], &crate::ID)
}

/// The curve's address: `["curve", mint]` for new mints (only the mint key's holder can
/// create it), otherwise `["curve", mint, quote_mint, sha256(init data)]`, so
/// nobody can occupy an existing-mint launch's address with other parameters or another
/// quote token.
pub fn curve_address(
    mint: &Pubkey,
    quote_mint: &Pubkey,
    new_mint: bool,
    params_hash: &[u8; 32],
) -> (Pubkey, u8) {
    if new_mint {
        Pubkey::find_program_address(&[b"curve", mint.as_ref()], &crate::ID)
    } else {
        Pubkey::find_program_address(
            &[b"curve", mint.as_ref(), quote_mint.as_ref(), params_hash],
            &crate::ID,
        )
    }
}

/// The PDA that holds LP for curves with [`LpPolicy::Locked`]. This program has no
/// instruction that signs for it.
pub fn lp_lock_address(curve: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"lp", curve.as_ref()], &crate::ID).0
}

/// The Pipeline market PDA for a curve of this program.
fn pipeline_market_signer(curve: &Pubkey) -> Pubkey {
    pipeline_market_signer_for(&crate::ID, curve)
}

/// The Pipeline market PDA for a market state of `program`.
fn pipeline_market_signer_for(program: &Pubkey, market_state: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[
            pipeline_seeds::MARKET,
            program.as_ref(),
            market_state.as_ref(),
        ],
        &Pubkey::new_from_array(psi::PIPELINE_PROGRAM_ID),
    )
    .0
}

/// The market a graduation has just created, for quoting it.
struct NewMarket<'a, 'info> {
    target: &'a AccountInfo<'info>,
    market_signer: Pubkey,
    market_state: Pubkey,
    token_mint: Pubkey,
    quote_mint: Pubkey,
    token_program: Pubkey,
    quote_program: Pubkey,
    /// The market's token and quote, as its `pipeline_market_info` declares them.
    sides: [MarketSide; 2],
}

impl<'info> NewMarket<'_, 'info> {
    /// The target's `pipeline_quote` for an exact-in trade of `amount`: a buy (quote in,
    /// token out) or a sell, with the mint indices the market's own info declares.
    ///
    /// `accounts` are the fixed trade accounts and then the target's own. The fixed ones
    /// that identify the trade must be this market's, including the input vault, which
    /// must be the one the market declares for the input mint (as the router requires in
    /// a swap); the trader accounts are placeholders. No other token account of the
    /// token or the quote mint may appear anywhere in the list (trader slots, resolved
    /// accounts): the keeper chooses them, and a quote that prices from an unchecked
    /// account's balance would otherwise let it pass an off-price pool. All are passed
    /// read-only, as quotes don't write.
    fn quote(
        &self,
        accounts: &[AccountInfo<'info>],
        buying: bool,
        amount: u64,
    ) -> Result<psi::QuoteResult> {
        use psi::trade_accounts as ix;
        require!(accounts.len() >= ix::LEN, CurveError::WrongAccount);
        let [token, quote] = self.sides;
        let (input, output) = if buying {
            (quote, token)
        } else {
            (token, quote)
        };
        let (input_mint, output_mint, input_program, output_program) = if buying {
            (
                self.quote_mint,
                self.token_mint,
                self.quote_program,
                self.token_program,
            )
        } else {
            (
                self.token_mint,
                self.quote_mint,
                self.token_program,
                self.quote_program,
            )
        };
        for (index, expected) in [
            (ix::MARKET_SIGNER, self.market_signer),
            (ix::MARKET_STATE, self.market_state),
            (ix::INPUT_MINT, input_mint),
            (ix::OUTPUT_MINT, output_mint),
            (ix::INPUT_TOKEN_PROGRAM, input_program),
            (ix::OUTPUT_TOKEN_PROGRAM, output_program),
        ] {
            require_keys_eq!(accounts[index].key(), expected, CurveError::WrongAccount);
        }
        require_keys_eq!(
            accounts[ix::INPUT_VAULT].key(),
            input.vault,
            CurveError::WrongQuoteVault
        );
        for account in accounts {
            let Some(mint) = token_account_mint(account) else {
                continue;
            };
            for (curve_mint, side) in [(self.token_mint, token), (self.quote_mint, quote)] {
                if mint == curve_mint {
                    require_keys_eq!(account.key(), side.vault, CurveError::WrongQuoteVault);
                }
            }
        }
        let request = psi::TradeRequest {
            mode: TradeMode::ExactIn,
            input_index: input.index,
            output_index: output.index,
            amount,
            trader: None,
            extra: vec![],
        };
        let metas = accounts
            .iter()
            .map(|account| AccountMeta::new_readonly(account.key(), false))
            .collect();
        let mut infos = Vec::with_capacity(accounts.len() + 1);
        infos.extend_from_slice(accounts);
        infos.push(self.target.clone());
        // Clear the target's seed result, so a quote that sets no return data can't be
        // read as one.
        set_return_data(&[]);
        invoke(
            &Instruction {
                program_id: self.target.key(),
                accounts: metas,
                data: psi::instruction_data(psi::discriminator::QUOTE, &request),
            },
            &infos,
        )?;
        let (program, data) = get_return_data().ok_or(CurveError::BadQuote)?;
        require_keys_eq!(program, self.target.key(), CurveError::BadQuote);
        psi::QuoteResult::try_from_slice(&data).map_err(|_| error!(CurveError::BadQuote))
    }
}

/// Where one of the curve's mints sits in the new market: its index in the market's mints
/// and the vault the market declares for it.
#[derive(Clone, Copy)]
struct MarketSide {
    index: u8,
    vault: Pubkey,
}

/// The owner of a market's Pipeline fee accounts.
fn pipeline_fee_authority(market_record: &Pubkey) -> Pubkey {
    let pipeline = Pubkey::new_from_array(psi::PIPELINE_PROGRAM_ID);
    let seeds = [pipeline_seeds::FEE_AUTHORITY, market_record.as_ref()];
    Pubkey::find_program_address(&seeds, &pipeline).0
}

/// What [`NewVaults::check`] established about the new market.
struct CheckedVaults {
    /// Where the token and the quote sit in the market.
    sides: [MarketSide; 2],
    /// The token and quote seed less the transfer fees withheld on their way into the
    /// vaults.
    delivered: [u64; 2],
}

/// The new market's vaults, bound to the seed after `pipeline_seed_liquidity`.
struct NewVaults<'a, 'info> {
    target: &'a AccountInfo<'info>,
    market_state: &'a AccountInfo<'info>,
    /// The owner of the new market's Pipeline fee accounts.
    fee_authority: Pubkey,
    /// Those for the token and the quote, which may not exist yet.
    fee_accounts: [&'a AccountInfo<'info>; 2],
    /// Further accounts the target's `pipeline_market_info` reads, after the market state.
    info_accounts: &'a [AccountInfo<'info>],
    /// The target's own seed accounts, which must include its vaults.
    seed_accounts: &'a [AccountInfo<'info>],
    /// Their token balances just before seeding.
    balances_before: &'a [u64],
    /// The Token-2022 transfer fees they held withheld just before seeding.
    withheld_before: &'a [u64],
    /// The curve's vaults and the escrows, which are never the new market's.
    excluded: [Pubkey; 4],
}

impl<'info> NewVaults<'_, 'info> {
    /// Calls the target's read-only `pipeline_market_info` on the new market and returns
    /// where it lists the token and the quote mint, and the vaults it declares for them.
    /// The market may list its mints in any order and may have others besides, and may
    /// declare a fee mint. `sides` are each mint, its token program and the seed that must
    /// reach the vault.
    ///
    /// The market info must pass the router's own checks (2 to `MAX_MARKET_MINTS` distinct
    /// mints, a vault for each, a fee mint among them, no vault that is one of the market's
    /// own fee accounts), so the market can be registered.
    /// Each vault must be:
    /// - one of the target's seed accounts (the only accounts it could have filled);
    /// - an initialised token account of that mint (decoded as the token program does);
    /// - held by the new market state, with no delegate and no close authority. An honest
    ///   market holds its vaults itself, while a target that adopts whatever accounts the
    ///   caller names would declare accounts someone else controls;
    /// - able to send tokens on. The vault may be left over from an earlier mint at an
    ///   existing mint's address, and a pool that can't pay one side out would trap the
    ///   other, with refunds closed for good;
    /// - credited with at least the required amount, counting the transfer fees withheld
    ///   in it during seeding, in any number of transfers. The fees counted are at most
    ///   the mint's uncapped rate on the required amount (plus one unit of rounding for a
    ///   second transfer), so they never excuse more than was actually charged.
    ///
    /// The fee accounts that trades between the token and the quote will pay Pipeline
    /// through must also be able to receive (see [`can_receive`]): the router takes the fee
    /// in the same instruction as the trade, so if one refused it, those trades would fail
    /// for good.
    ///
    /// A target that lies in its market info is a hostile target, which the creator chose.
    fn check(
        &self,
        sides: [(&AccountInfo<'info>, Pubkey, u64); 2],
        epoch: u64,
    ) -> Result<CheckedVaults> {
        // Clear the seed result, so market info that sets no return data can't be read
        // as some.
        set_return_data(&[]);
        let mut metas = Vec::with_capacity(1 + self.info_accounts.len());
        let mut infos = Vec::with_capacity(2 + self.info_accounts.len());
        metas.push(AccountMeta::new_readonly(self.market_state.key(), false));
        infos.push(self.market_state.clone());
        for account in self.info_accounts {
            metas.push(AccountMeta::new_readonly(account.key(), false));
            infos.push(account.clone());
        }
        infos.push(self.target.clone());
        invoke(
            &Instruction {
                program_id: self.target.key(),
                accounts: metas,
                data: psi::discriminator::MARKET_INFO.to_vec(),
            },
            &infos,
        )?;
        let (program, data) = get_return_data().ok_or(CurveError::BadMarketInfo)?;
        require_keys_eq!(program, self.target.key(), CurveError::BadMarketInfo);
        // Decoded as the router does: a bare `MarketInfo`, or one followed by the
        // market's fee mint.
        let (info, fee_mint) = psi::decode_market_info(&data).ok_or(CurveError::BadMarketInfo)?;
        require!(
            info.mints.len() >= 2
                && info.mints.len() <= psi::MAX_MARKET_MINTS
                && info.vaults.len() == info.mints.len()
                && fee_mint.is_none_or(|index| (index as usize) < info.mints.len()),
            CurveError::BadMarketInfo
        );
        for (i, mint) in info.mints.iter().enumerate() {
            require!(!info.mints[..i].contains(mint), CurveError::BadMarketInfo);
        }

        let mut found = [MarketSide {
            index: 0,
            vault: Pubkey::default(),
        }; 2];
        let mut delivered = [0u64; 2];
        for (i, (mint, token_program, required)) in sides.into_iter().enumerate() {
            let index = info
                .mints
                .iter()
                .position(|listed| *listed == mint.key.to_bytes())
                .ok_or(CurveError::BadMarketInfo)?;
            let vault = Pubkey::new_from_array(info.vaults[index]);
            require!(
                !self.excluded.contains(&vault),
                CurveError::SeedNotDelivered
            );
            let position = self
                .seed_accounts
                .iter()
                .position(|account| *account.key == vault)
                .ok_or(CurveError::SeedNotDelivered)?;
            let account = &self.seed_accounts[position];
            require_keys_eq!(*account.owner, token_program, CurveError::SeedNotDelivered);
            // Decoded in full (both token programs share this layout): an initialised token
            // account, never a multisig or another account whose bytes merely look like one.
            let balance = {
                let data = account.try_borrow_data()?;
                let state = StateWithExtensions::<spl_token_2022::state::Account>::unpack(&data)
                    .map_err(|_| error!(CurveError::SeedNotDelivered))?;
                require_keys_eq!(state.base.mint, mint.key(), CurveError::SeedNotDelivered);
                require!(
                    state.base.owner == self.market_state.key()
                        && state.base.delegate.is_none()
                        && state.base.close_authority.is_none(),
                    CurveError::VaultOwnedByWallet
                );
                require!(!never_sends(&state), CurveError::AccountCannotSend);
                state.base.amount
            };
            let received = balance
                .checked_sub(self.balances_before[position])
                .ok_or(CurveError::SeedNotDelivered)?;
            // Fees harvested out of the vault during seeding only count for less.
            let withheld =
                withheld_fees_or_zero(account).saturating_sub(self.withheld_before[position]);
            let fees = withheld.min(transfer_fee_allowance(mint, required, epoch)?);
            require!(
                received.saturating_add(fees) >= required,
                CurveError::SeedNotDelivered
            );
            found[i] = MarketSide {
                index: index as u8,
                vault,
            };
            delivered[i] = required.saturating_sub(fees);
        }
        // As the router will record it: the declared fee mint, else wrapped SOL, else none.
        // A trade that involves the fee mint pays in it, and any other pays in its input.
        let fee_index = fee_mint
            .map(usize::from)
            .or_else(|| info.mints.iter().position(|mint| *mint == psi::NATIVE_MINT));
        let pays_in_one_side = found
            .iter()
            .any(|side| fee_index == Some(side.index.into()));
        for (i, (mint, ..)) in sides.into_iter().enumerate() {
            let used = !pays_in_one_side || fee_index == Some(found[i].index.into());
            require!(
                !used || can_receive(self.fee_accounts[i], mint)?,
                CurveError::FeeAccountCannotReceive
            );
        }
        // The router refuses a vault that is the market's own fee account for its mint.
        // The token and quote vaults are held by the market state, so they never are; any
        // other mint the market lists is checked here.
        for (i, (mint, vault)) in info.mints.iter().zip(&info.vaults).enumerate() {
            if found.iter().any(|side| side.index as usize == i) {
                continue;
            }
            let mint = Pubkey::new_from_array(*mint);
            let vault = Pubkey::new_from_array(*vault);
            for token_program in [anchor_spl::token::ID, spl_token_2022::ID] {
                require_keys_neq!(
                    vault,
                    associated_token::get_associated_token_address_with_program_id(
                        &self.fee_authority,
                        &mint,
                        &token_program,
                    ),
                    CurveError::VaultIsFeeAccount
                );
            }
        }
        Ok(CheckedVaults {
            sides: found,
            delivered,
        })
    }
}

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

/// Moves what is left of a launch's bounty to `recipient`. That is the SOL the curve holds
/// above what rent needs, and at most one bounty at a time: a rise in rent makes it smaller,
/// and SOL that somebody sent the curve goes to whoever asks for it next.
fn pay_bounty<'info>(curve: &Account<'info, Curve>, recipient: &AccountInfo<'info>) -> Result<()> {
    let curve = curve.to_account_info();
    let rent = Rent::get()?.minimum_balance(curve.data_len());
    let bounty = curve
        .lamports()
        .saturating_sub(rent)
        .min(GRADUATION_BOUNTY_LAMPORTS);
    curve.sub_lamports(bounty)?;
    recipient.add_lamports(bounty)?;
    Ok(())
}

/// Checks that `program` is `expected`, deployed, and registered with the router as a
/// strategy: `registration` must be the router-owned `["strategy", expected]` account.
fn require_registered_strategy(
    expected: &Pubkey,
    program: &AccountInfo,
    registration: &AccountInfo,
) -> Result<()> {
    require_keys_eq!(program.key(), *expected, CurveError::WrongAccount);
    require!(program.executable, CurveError::WrongAccount);
    let pipeline = Pubkey::new_from_array(psi::PIPELINE_PROGRAM_ID);
    let expected_registration =
        Pubkey::find_program_address(&[pipeline_seeds::STRATEGY, expected.as_ref()], &pipeline).0;
    require_keys_eq!(
        registration.key(),
        expected_registration,
        CurveError::TargetNotRegistered
    );
    require_keys_eq!(
        *registration.owner,
        pipeline,
        CurveError::TargetNotRegistered
    );
    Ok(())
}

/// Creates a PDA account of `space` bytes owned by `owner`, even if someone sent it lamports
/// first. It is left with the rent for `extra_space` more bytes, which its owner may add,
/// and `extra_lamports` on top.
fn create_pda_account<'info>(
    payer: &AccountInfo<'info>,
    account: &AccountInfo<'info>,
    space: usize,
    extra_space: usize,
    extra_lamports: u64,
    owner: &Pubkey,
    seeds: &[&[u8]],
) -> Result<()> {
    let lamports = Rent::get()?.minimum_balance(space + extra_space) + extra_lamports;
    let infos = [payer.clone(), account.clone()];
    if account.lamports() == 0 {
        invoke_signed(
            &system_instruction::create_account(
                payer.key,
                account.key,
                lamports,
                space as u64,
                owner,
            ),
            &infos,
            &[seeds],
        )?;
        return Ok(());
    }
    let top_up = lamports.saturating_sub(account.lamports());
    if top_up > 0 {
        invoke_signed(
            &system_instruction::transfer(payer.key, account.key, top_up),
            &infos,
            &[],
        )?;
    }
    invoke_signed(
        &system_instruction::allocate(account.key, space as u64),
        &[account.clone()],
        &[seeds],
    )?;
    invoke_signed(
        &system_instruction::assign(account.key, owner),
        &[account.clone()],
        &[seeds],
    )?;
    Ok(())
}

/// Creates the launch's Token-2022 mint at `mint_key`'s [`new_mint_address`], with its
/// metadata stored in the mint itself.
/// The curve is the mint authority until setup mints the supply and removes it. There
/// is never a freeze authority.
fn create_new_mint<'info>(
    accounts: &InitMarket<'info>,
    mint_key: &AccountInfo<'info>,
    curve_seeds: &[&[u8]],
    decimals: u8,
    name: &str,
    symbol: &str,
    uri: &str,
    metadata_authority: Option<Pubkey>,
) -> Result<()> {
    let mint = accounts.token_mint.to_account_info();
    let curve = accounts.curve.to_account_info();
    let token_program = accounts.token_program.key();
    require!(mint_key.is_signer, CurveError::MintNotFresh);
    let (address, bump) = new_mint_address(mint_key.key);
    require_keys_eq!(mint.key(), address, CurveError::WrongAccount);
    let base_space = ExtensionType::try_calculate_account_len::<spl_token_2022::state::Mint>(&[
        ExtensionType::MetadataPointer,
    ])?;
    // TLV header, update authority, mint, three strings and an empty additional list.
    let mut metadata_space = 4 + 32 + 32 + 4 + name.len() + 4 + symbol.len() + 4 + uri.len() + 4;
    // Token-2022 pads a mint whose length would equal a multisig's by the size of an
    // extension type (2 bytes), so the two can't be confused.
    if base_space + metadata_space == MULTISIG_LEN {
        metadata_space += 2;
    }
    create_pda_account(
        &accounts.payer.to_account_info(),
        &mint,
        base_space,
        metadata_space,
        0,
        &token_program,
        &[b"mint", mint_key.key.as_ref(), &[bump]],
    )?;
    metadata_pointer_initialize(
        CpiContext::new(
            token_program,
            MetadataPointerInitialize {
                token_program_id: accounts.token_program.to_account_info(),
                mint: mint.clone(),
            },
        ),
        None,
        Some(mint.key()),
    )?;
    token_interface::initialize_mint2(
        CpiContext::new(
            token_program,
            token_interface::InitializeMint2 { mint: mint.clone() },
        ),
        decimals,
        &curve.key(),
        None,
    )?;
    token_metadata_initialize(
        CpiContext::new_with_signer(
            token_program,
            TokenMetadataInitialize {
                program_id: accounts.token_program.to_account_info(),
                metadata: mint.clone(),
                update_authority: curve.clone(),
                mint_authority: curve.clone(),
                mint: mint.clone(),
            },
            &[curve_seeds],
        ),
        name.to_string(),
        symbol.to_string(),
        uri.to_string(),
    )?;
    let new_authority =
        OptionalNonZeroPubkey::try_from(metadata_authority).map_err(|_| CurveError::BadInitData)?;
    token_metadata_update_authority(
        CpiContext::new_with_signer(
            token_program,
            TokenMetadataUpdateAuthority {
                program_id: accounts.token_program.to_account_info(),
                metadata: mint.clone(),
                current_authority: curve.clone(),
                new_authority: curve.clone(),
            },
            &[curve_seeds],
        ),
        new_authority,
    )?;
    Ok(())
}

fn borsh_encode<T: AnchorSerialize>(value: &T) -> Result<Vec<u8>> {
    let mut encoded = Vec::new();
    value.serialize(&mut encoded)?;
    Ok(encoded)
}

/// Instruction data of `pipeline_seed_liquidity` or `pipeline_check_seed` (by
/// `discriminator`) for a [`psi::SeedRequest`] of `amounts` (token, then quote) and `data`,
/// encoded straight from the curve's seed data rather than from a copy of it.
fn seed_request_data(discriminator: [u8; 8], amounts: [u64; 2], data: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(8 + 4 + 16 + 4 + data.len());
    encoded.extend_from_slice(&discriminator);
    encoded.extend_from_slice(&(amounts.len() as u32).to_le_bytes());
    for amount in amounts {
        encoded.extend_from_slice(&amount.to_le_bytes());
    }
    encoded.extend_from_slice(&(data.len() as u32).to_le_bytes());
    encoded.extend_from_slice(data);
    encoded
}

/// Calls the target's read-only `pipeline_check_seed` with `amounts` (token, then quote)
/// and the curve's seed data. Mints and token programs are in the order graduation passes
/// them, then every extra account the launcher passed. Nothing signs and nothing is
/// writable, whatever the launch transaction marks, so the target can only read and
/// answer. Its refusal is its own error.
fn check_target_accepts_seed<'info>(
    accounts: &InitMarket<'info>,
    extra_accounts: &[AccountInfo<'info>],
    target: &Pubkey,
    amounts: [u64; 2],
    seed_data: &[u8],
) -> Result<()> {
    let fixed = [
        accounts.token_mint.to_account_info(),
        accounts.token_program.to_account_info(),
        accounts.quote_mint.to_account_info(),
        accounts.quote_token_program.to_account_info(),
    ];
    // Sized once: the heap is a bump allocator that never frees, so a list that grows
    // leaves each smaller copy behind.
    let mut metas = Vec::with_capacity(fixed.len() + extra_accounts.len());
    let mut infos = Vec::with_capacity(fixed.len() + extra_accounts.len() + 1);
    for account in fixed.iter().chain(extra_accounts) {
        metas.push(AccountMeta::new_readonly(account.key(), false));
        infos.push(account.clone());
    }
    infos.push(accounts.target_program.to_account_info());
    invoke(
        &Instruction {
            program_id: *target,
            accounts: metas,
            data: seed_request_data(psi::discriminator::CHECK_SEED, amounts, seed_data),
        },
        &infos,
    )?;
    Ok(())
}

/// The least that arrives when `amount` of `mint` is transferred in `epoch` or later:
/// `amount` less the higher of the Token-2022 transfer fee in force and one scheduled for a
/// later epoch, if it has a transfer fee. A mint keeps the fee it had before its last
/// change, which counts only until the change takes effect.
fn least_amount_after_transfer_fee(mint: &AccountInfo, amount: u64, epoch: u64) -> Result<u64> {
    if *mint.owner != spl_token_2022::ID {
        return Ok(amount);
    }
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&data)?;
    let Ok(config) = state.get_extension::<TransferFeeConfig>() else {
        return Ok(amount);
    };
    let newer = config.newer_transfer_fee;
    let in_force = config.get_epoch_fee(epoch);
    let mut highest = 0;
    for fee in [in_force, &newer] {
        let fee = fee.calculate_fee(amount).ok_or(CurveError::BadInitData)?;
        highest = highest.max(fee);
    }
    Ok(amount - highest)
}

/// The transfer-hook program of a Token-2022 `mint`, if it has one.
fn transfer_hook_program(mint: &AccountInfo) -> Result<Option<Pubkey>> {
    if *mint.owner != spl_token_2022::ID {
        return Ok(None);
    }
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&data)?;
    Ok(state
        .get_extension::<TransferHook>()
        .ok()
        .and_then(|hook| Option::<Pubkey>::from(hook.program_id)))
}

/// If `mint` is a native (wrapped SOL) mint, makes sure `vault` holds at least `records`
/// tokens, with today's rent-exempt minimum on top of its whole token balance (gifts
/// included, as the fee recipient can claim them). `payer` sends any shortfall.
///
/// A wrapped-SOL account's rent reserve is fixed when it is created. If rent has risen
/// since, draining the vault below the new minimum fails. `SyncNative`, which anyone can
/// call, sets the reserve to the new minimum instead, which lowers the token balance by the
/// difference, below what the curve's records say it holds.
fn top_up_native_vault<'info>(
    payer: &AccountInfo<'info>,
    vault: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    records: u64,
) -> Result<()> {
    if mint.key() != anchor_spl::token::spl_token::native_mint::ID
        && mint.key() != spl_token_2022::native_mint::ID
    {
        return Ok(());
    }
    let shortfall = Rent::get()?
        .minimum_balance(vault.data_len())
        .saturating_add(records.max(token_balance(vault)?))
        .saturating_sub(vault.lamports());
    if shortfall > 0 {
        invoke(
            &system_instruction::transfer(payer.key, vault.key, shortfall),
            &[payer.clone(), vault.clone()],
        )?;
    }
    // Lamports may also be there already without counting as tokens: someone can sync the
    // vault and then send the difference back.
    if token_balance(vault)? < records {
        invoke(
            &spl_token_2022::instruction::sync_native(token_program.key, vault.key)?,
            &[vault.clone(), token_program.clone()],
        )?;
    }
    Ok(())
}

fn token_balance(account: &AccountInfo) -> Result<u64> {
    let data = account.try_borrow_data()?;
    require!(data.len() >= 72, CurveError::WrongAccount);
    Ok(u64::from_le_bytes(data[64..72].try_into().unwrap()))
}

/// The token balance of `account` if it is a token account of either token program;
/// otherwise 0 (for example an account a seed target creates during the call).
fn token_balance_or_zero(account: &AccountInfo) -> u64 {
    let token_owned =
        *account.owner == anchor_spl::token::ID || *account.owner == spl_token_2022::ID;
    match account.try_borrow_data() {
        Ok(data) if token_owned && data.len() >= 72 => {
            u64::from_le_bytes(data[64..72].try_into().unwrap())
        }
        _ => 0,
    }
}

/// The most Token-2022 transfer fees a seeded vault may count towards `amount` of `mint`
/// in `epoch`: the rate in force without its `maximum_fee` cap, rounded up, plus one unit
/// (two transfers round up at most one unit more than one). Uncapped, so a target that
/// moves one side in several capped transfers isn't refused. 0 for SPL Token mints and
/// mints without a transfer fee.
fn transfer_fee_allowance(mint: &AccountInfo, amount: u64, epoch: u64) -> Result<u64> {
    if *mint.owner != spl_token_2022::ID {
        return Ok(0);
    }
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&data)?;
    let Ok(config) = state.get_extension::<TransferFeeConfig>() else {
        return Ok(0);
    };
    let bps = u16::from(config.get_epoch_fee(epoch).transfer_fee_basis_points);
    if bps == 0 {
        return Ok(0);
    }
    let fee = (amount as u128 * bps as u128).div_ceil(10_000);
    Ok(u64::try_from(fee + 1).unwrap_or(u64::MAX))
}

/// The transfer fees withheld in `account` if it is a Token-2022 token account with a
/// transfer fee amount; otherwise 0.
fn withheld_fees_or_zero(account: &AccountInfo) -> u64 {
    if *account.owner != spl_token_2022::ID {
        return 0;
    }
    let Ok(data) = account.try_borrow_data() else {
        return 0;
    };
    let Ok(state) = StateWithExtensions::<spl_token_2022::state::Account>::unpack(&data) else {
        return 0;
    };
    state
        .get_extension::<TransferFeeAmount>()
        .map_or(0, |amount| u64::from(amount.withheld_amount))
}

/// The supply of an existing mint a curve may launch, if it is one: no mint authority (so
/// the supply is fixed) and no freeze authority, and among Token-2022 extensions only ones
/// that can't create, seize or freeze units. A transfer hook is allowed: it can refuse
/// transfers, which is flagged to buyers rather than refused. A transfer fee must have no
/// authorities (its rate can't change and withheld fees can't be withdrawn into
/// circulation) and no change still to come. Unknown extensions are refused.
fn existing_mint_supply(mint: &AccountInfo, epoch: u64) -> Result<u64> {
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&data)
        .map_err(|_| error!(CurveError::UnsafeExistingMint))?;
    require!(
        state.base.mint_authority.is_none() && state.base.freeze_authority.is_none(),
        CurveError::UnsafeExistingMint
    );
    let extensions = state
        .get_extension_types()
        .map_err(|_| error!(CurveError::UnsafeExistingMint))?;
    for extension in extensions {
        let allowed = match extension {
            ExtensionType::MetadataPointer
            | ExtensionType::TokenMetadata
            | ExtensionType::GroupPointer
            | ExtensionType::TokenGroup
            | ExtensionType::GroupMemberPointer
            | ExtensionType::TokenGroupMember
            | ExtensionType::InterestBearingConfig
            | ExtensionType::ScaledUiAmount
            | ExtensionType::MintCloseAuthority => true,
            // A hook program decides every transfer and could refuse holders' transfers
            // after graduation. Allowed by design (decision 89): the API and SDK flag every
            // hooked mint (`transfer-hook`, and `transfer-hook-authority` if it can change).
            ExtensionType::TransferHook => true,
            // The fee in force must be the fee forever: a change scheduled before the
            // authority was dropped would still take effect (up to 100%, which would trap
            // every unit sold).
            ExtensionType::TransferFeeConfig => {
                state.get_extension::<TransferFeeConfig>().is_ok_and(|fee| {
                    Option::<Pubkey>::from(fee.transfer_fee_config_authority).is_none()
                        && Option::<Pubkey>::from(fee.withdraw_withheld_authority).is_none()
                        && (u64::from(fee.newer_transfer_fee.epoch) <= epoch
                            || (fee.newer_transfer_fee.transfer_fee_basis_points
                                == fee.older_transfer_fee.transfer_fee_basis_points
                                && fee.newer_transfer_fee.maximum_fee
                                    == fee.older_transfer_fee.maximum_fee))
                })
            }
            _ => false,
        };
        require!(allowed, CurveError::UnsafeExistingMint);
    }
    Ok(state.base.supply)
}

/// Transfer fees withheld in a Token-2022 mint (harvested from its accounts); 0 for SPL
/// Token mints and mints without a transfer fee.
fn mint_withheld_fees(mint: &AccountInfo) -> Result<u64> {
    if *mint.owner != spl_token_2022::ID {
        return Ok(0);
    }
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&data)?;
    Ok(state
        .get_extension::<TransferFeeConfig>()
        .map_or(0, |config| u64::from(config.withheld_amount)))
}

/// Whether tokens in `account` can be sent on (see [`never_sends`]).
fn can_send(account: &AccountInfo) -> Result<bool> {
    if *account.owner != spl_token_2022::ID {
        return Ok(true);
    }
    let data = account.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Account>::unpack(&data)?;
    Ok(!never_sends(&state))
}

/// Whether a token account was made for a non-transferable mint. Nothing in it can ever be
/// sent, even if that mint has been closed since and another one made at its address:
/// Token-2022 marks the token account itself.
fn never_sends(state: &StateWithExtensions<spl_token_2022::state::Account>) -> bool {
    state.get_extension::<NonTransferableAccount>().is_ok()
}

/// Whether `account`, an associated token account of `mint`, can be paid.
///
/// One that exists must not be frozen, and must have the state the mint's transfers write
/// to. An account made for an earlier mint at the same address can lack that state, and one
/// frozen before the mint gave up its freeze authority stays frozen.
///
/// One that doesn't exist yet can be, unless the mint makes accounts frozen and has nobody
/// left to thaw them.
fn can_receive(account: &AccountInfo, mint: &AccountInfo) -> Result<bool> {
    let mint_data = mint.try_borrow_data()?;
    let mint_state = StateWithExtensions::<spl_token_2022::state::Mint>::unpack(&mint_data)?;
    if account.owner != mint.owner {
        let made_frozen = mint_state
            .get_extension::<DefaultAccountState>()
            .is_ok_and(|default| default.state == AccountState::Frozen as u8);
        return Ok(!made_frozen || mint_state.base.freeze_authority.is_some());
    }
    let data = account.try_borrow_data()?;
    let state = StateWithExtensions::<spl_token_2022::state::Account>::unpack(&data)?;
    if state.base.is_frozen() {
        return Ok(false);
    }
    let lacks_fee_state = mint_state.get_extension::<TransferFeeConfig>().is_ok()
        && state.get_extension::<TransferFeeAmount>().is_err();
    let lacks_hook_state = mint_state.get_extension::<TransferHook>().is_ok()
        && state.get_extension::<TransferHookAccount>().is_err();
    Ok(!lacks_fee_state && !lacks_hook_state)
}

/// The mint of `account` if it is a token account of either token program (not a mint or
/// a multisig); otherwise `None`.
fn token_account_mint(account: &AccountInfo) -> Option<Pubkey> {
    if *account.owner != anchor_spl::token::ID && *account.owner != spl_token_2022::ID {
        return None;
    }
    // 165 bytes for a plain account; a Token-2022 account with extensions is longer and
    // says it is an account (type 2) right after the base layout.
    const BASE_LEN: usize = 165;
    const ACCOUNT_TYPE: u8 = 2;
    let data = account.try_borrow_data().ok()?;
    let is_account =
        data.len() == BASE_LEN || (data.len() > BASE_LEN && data[BASE_LEN] == ACCOUNT_TYPE);
    is_account.then(|| Pubkey::new_from_array(data[..32].try_into().unwrap()))
}

fn mint_decimals(mint: &AccountInfo) -> Result<u8> {
    let data = mint.try_borrow_data()?;
    require!(data.len() >= 82, CurveError::WrongAccount);
    Ok(data[44])
}

/// `transfer_checked` that forwards transfer-hook accounts to the token program.
#[allow(clippy::too_many_arguments)]
fn transfer_checked<'info>(
    token_program: &AccountInfo<'info>,
    from: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    hook_accounts: &[AccountInfo<'info>],
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let decimals = mint_decimals(mint)?;
    let mut data = Vec::with_capacity(10);
    data.push(12u8);
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(decimals);
    // Sized once, as the heap never frees a list that grows.
    let mut metas = Vec::with_capacity(4 + hook_accounts.len());
    metas.extend([
        AccountMeta::new(from.key(), false),
        AccountMeta::new_readonly(mint.key(), false),
        AccountMeta::new(to.key(), false),
        AccountMeta::new_readonly(authority.key(), true),
    ]);
    let mut infos = Vec::with_capacity(5 + hook_accounts.len());
    infos.extend([from.clone(), mint.clone(), to.clone(), authority.clone()]);
    for account in hook_accounts {
        metas.push(if account.is_writable {
            AccountMeta::new(account.key(), false)
        } else {
            AccountMeta::new_readonly(account.key(), false)
        });
        infos.push(account.clone());
    }
    infos.push(token_program.clone());
    invoke_signed(
        &Instruction {
            program_id: token_program.key(),
            accounts: metas,
            data,
        },
        &infos,
        signer_seeds,
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------------------

/// Accounts passed by the router to `pipeline_init_market`: the four fixed accounts,
/// then this strategy's own, then any accounts the target's `pipeline_check_seed` reads
/// (passed to it read-only).
#[derive(Accounts)]
pub struct InitMarket<'info> {
    pub market_signer: Signer<'info>,
    /// CHECK: the curve PDA, created and checked in the handler.
    #[account(mut)]
    pub curve: UncheckedAccount<'info>,
    /// The router's setup payer, funded by the market creator.
    #[account(mut)]
    pub payer: Signer<'info>,
    pub system_program: Program<'info, System>,
    /// CHECK: a new mint's address or an existing mint; checked in the handler.
    #[account(mut)]
    pub token_mint: UncheckedAccount<'info>,
    pub quote_mint: InterfaceAccount<'info, Mint>,
    /// CHECK: the curve's associated token account; the associated token program checks it.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: the curve's associated token account; the associated token program checks it.
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub quote_token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    /// CHECK: the launch's graduation target; checked in the handler.
    pub target_program: UncheckedAccount<'info>,
    /// CHECK: the router's registration of the target; checked in the handler.
    pub target_registration: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct MarketInfoAccounts<'info> {
    pub curve: Account<'info, Curve>,
}

/// The fixed trade accounts, read-only, for quotes and account resolution. Only the
/// curve is read; the others may be placeholders.
#[derive(Accounts)]
pub struct ReadTrade<'info> {
    /// CHECK: unused in reads.
    pub market_signer: UncheckedAccount<'info>,
    pub curve: Account<'info, Curve>,
    /// CHECK: unused in reads.
    pub trader: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub trader_input: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub trader_output: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub input_vault: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub input_mint: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub output_mint: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub input_token_program: UncheckedAccount<'info>,
    /// CHECK: unused in reads.
    pub output_token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SwapAccounts<'info> {
    pub market_signer: Signer<'info>,
    #[account(mut)]
    pub curve: Account<'info, Curve>,
    /// CHECK: identity only; never a signer here.
    pub trader: UncheckedAccount<'info>,
    /// CHECK: receives refunds; the token program checks it.
    #[account(mut)]
    pub trader_input: UncheckedAccount<'info>,
    /// CHECK: receives output; the token program checks it.
    #[account(mut)]
    pub trader_output: UncheckedAccount<'info>,
    /// CHECK: compared with the curve's vault for the input mint.
    #[account(mut)]
    pub input_vault: UncheckedAccount<'info>,
    /// CHECK: one of the curve's mints; the token program checks it in transfers.
    pub input_mint: UncheckedAccount<'info>,
    /// CHECK: one of the curve's mints; the token program checks it in transfers.
    pub output_mint: UncheckedAccount<'info>,
    pub input_token_program: Interface<'info, TokenInterface>,
    pub output_token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct FundCurve<'info> {
    pub funder: Signer<'info>,
    #[account(mut, has_one = token_mint, has_one = token_vault, has_one = token_program)]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: the token program checks the source.
    #[account(mut)]
    pub funder_token: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct CancelLaunch<'info> {
    pub leftover_recipient: Signer<'info>,
    #[account(
        mut,
        has_one = leftover_recipient,
        has_one = token_mint,
        has_one = token_vault,
        has_one = token_program,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: any token account of the token mint but the vault itself (a transfer to
    /// itself would move nothing); the token program checks it.
    #[account(mut, constraint = destination.key() != token_vault.key() @ CurveError::WrongAccount)]
    pub destination: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct ClaimCreatorFees<'info> {
    pub fee_recipient: Signer<'info>,
    #[account(
        mut,
        has_one = fee_recipient,
        has_one = quote_mint,
        has_one = quote_vault,
        constraint = curve.quote_program == quote_token_program.key() @ CurveError::WrongAccount,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub quote_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,
    /// CHECK: any token account of the quote mint but the vault itself (a transfer to
    /// itself would move nothing); the token program checks it.
    #[account(mut, constraint = destination.key() != quote_vault.key() @ CurveError::WrongAccount)]
    pub destination: UncheckedAccount<'info>,
    pub quote_token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct ClaimBounty<'info> {
    #[account(mut)]
    pub curve: Account<'info, Curve>,
    /// CHECK: whoever the caller wants paid.
    #[account(mut)]
    pub recipient: UncheckedAccount<'info>,
    /// CHECK: checked in the handler: the router's record of the market the curve became.
    pub market_record: UncheckedAccount<'info>,
    /// CHECK: checked in the handler: that market's fee account for the token.
    pub token_fee_account: UncheckedAccount<'info>,
    /// CHECK: checked in the handler: that market's fee account for the quote.
    pub quote_fee_account: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct ReturnBounty<'info> {
    #[account(mut, has_one = fee_recipient)]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub fee_recipient: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SetFeeRecipient<'info> {
    pub fee_recipient: Signer<'info>,
    #[account(mut, has_one = fee_recipient)]
    pub curve: Account<'info, Curve>,
}

#[derive(Accounts)]
pub struct ClaimAllocation<'info> {
    pub allocation_owner: Signer<'info>,
    #[account(
        mut,
        has_one = allocation_owner,
        has_one = token_mint,
        has_one = token_vault,
        has_one = token_program,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: any token account of the token mint but the vault itself (a transfer to
    /// itself would move nothing); the token program checks it.
    #[account(mut, constraint = destination.key() != token_vault.key() @ CurveError::WrongAccount)]
    pub destination: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct ClaimLeftover<'info> {
    pub leftover_recipient: Signer<'info>,
    #[account(
        mut,
        has_one = leftover_recipient,
        has_one = token_mint,
        has_one = token_vault,
        has_one = token_program,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: any token account of the token mint but the vault itself (a transfer to
    /// itself would move nothing); the token program checks it.
    #[account(mut, constraint = destination.key() != token_vault.key() @ CurveError::WrongAccount)]
    pub destination: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct Redeem<'info> {
    pub holder: Signer<'info>,
    #[account(
        mut,
        has_one = token_mint,
        has_one = quote_mint,
        has_one = token_vault,
        has_one = quote_vault,
        has_one = token_program,
        constraint = curve.quote_program == quote_token_program.key() @ CurveError::WrongAccount,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve.
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    pub quote_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,
    /// CHECK: the holder's token account (never the vault); the token program checks it
    /// and the holder's signature.
    #[account(mut, constraint = holder_token.key() != token_vault.key() @ CurveError::WrongAccount)]
    pub holder_token: UncheckedAccount<'info>,
    /// CHECK: any token account of the quote mint but the vault itself; the token program
    /// checks it.
    #[account(mut, constraint = destination.key() != quote_vault.key() @ CurveError::WrongAccount)]
    pub destination: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub quote_token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct Graduate<'info> {
    #[account(mut)]
    pub caller: Signer<'info>,
    #[account(
        mut,
        has_one = token_mint,
        has_one = quote_mint,
        has_one = token_vault,
        has_one = quote_vault,
        has_one = token_program,
        constraint = curve.quote_program == quote_token_program.key() @ CurveError::WrongAccount,
    )]
    pub curve: Account<'info, Curve>,
    /// CHECK: matched against the curve; writable for burning leftovers.
    #[account(mut)]
    pub token_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    pub quote_mint: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub token_vault: UncheckedAccount<'info>,
    /// CHECK: matched against the curve.
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub quote_token_program: Interface<'info, TokenInterface>,
    /// CHECK: PDA that owns the escrows and signs for the target.
    #[account(seeds = [b"seed", curve.key().as_ref()], bump)]
    pub seed_authority: UncheckedAccount<'info>,
    /// CHECK: the seed authority's associated token account; created idempotently.
    #[account(mut)]
    pub token_escrow: UncheckedAccount<'info>,
    /// CHECK: the seed authority's associated token account; created idempotently.
    #[account(mut)]
    pub quote_escrow: UncheckedAccount<'info>,
    /// CHECK: PDA lent the caller's bounded SOL to pay the target's rent.
    #[account(mut, seeds = [b"rent", curve.key().as_ref()], bump)]
    pub rent_payer: UncheckedAccount<'info>,
    /// CHECK: matched against the curve's LP policy.
    pub lp_recipient: UncheckedAccount<'info>,
    /// CHECK: any token account of the quote mint but the curve's vault; the token program
    /// checks it.
    #[account(mut, constraint = reward_account.key() != quote_vault.key() @ CurveError::WrongAccount)]
    pub reward_account: UncheckedAccount<'info>,
    /// CHECK: the curve's target; checked in the handler.
    pub target_program: UncheckedAccount<'info>,
    /// CHECK: the router's registration of the target; checked in the handler.
    pub target_registration: UncheckedAccount<'info>,
    /// CHECK: created by the target; its owner is checked afterwards.
    #[account(mut)]
    pub new_market_state: UncheckedAccount<'info>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: the router's record for the new market, `["market", target,
    /// new_market_state]`; checked in the handler to be unused.
    pub new_market_record: UncheckedAccount<'info>,
    /// CHECK: the new market's Pipeline fee account for the token; checked in the handler.
    /// It may not exist yet.
    pub token_fee_account: UncheckedAccount<'info>,
    /// CHECK: the same for the quote.
    pub quote_fee_account: UncheckedAccount<'info>,
}

#[error_code]
pub enum CurveError {
    #[msg("Init data is not valid InitParams")]
    BadInitData,
    #[msg("Caller is not this curve's Pipeline market")]
    NotPipeline,
    #[msg("Unexpected account")]
    WrongAccount,
    #[msg("A new mint needs a mint key: a fresh keypair that signs, passed first after the launch's own accounts")]
    MintNotFresh,
    #[msg("Not allowed in the curve's current status")]
    WrongStatus,
    #[msg("Trading has not opened yet")]
    NotOpenYet,
    #[msg("The curve cannot fill that trade")]
    CannotFill,
    #[msg("Not enough input for the requested output")]
    InsufficientInput,
    #[msg("Graduation closed 3 days after completion; the curve refunds instead")]
    GraduationClosed,
    #[msg("The target strategy is not registered with Pipeline")]
    TargetNotRegistered,
    #[msg("Nothing to graduate")]
    NothingToGraduate,
    #[msg("The target did not create and fund the new market")]
    TargetFailed,
    #[msg("The split can't open the graduated pool at the curve's final price")]
    BadSplit,
    #[msg("The target's quote of the new pool could not be read")]
    BadQuote,
    #[msg("The new pool's price is outside the curve's price tolerance")]
    PoolOffPrice,
    #[msg("The target's market info for the new market is unreadable or doesn't list the token and quote mints")]
    BadMarketInfo,
    #[msg(
        "The vaults the new market declares did not receive what the target took from the escrows"
    )]
    SeedNotDelivered,
    #[msg("A price-check quote names a token account of the token or quote mint other than the new market's declared vault for it")]
    WrongQuoteVault,
    #[msg("Refunds are not open: the curve is still trading without a passed deadline, within its graduation window, or graduated")]
    RefundsNotOpen,
    #[msg("A vault the new market declares isn't held by the new market state alone (it has another owner, a delegate or a close authority)")]
    VaultOwnedByWallet,
    #[msg("The curve's deadline has passed: trading is closed and it refunds instead")]
    TradingClosed,
    #[msg("These tokens redeem for nothing")]
    NothingToRedeem,
    #[msg("More tokens would be redeemed than the curve sold")]
    RedemptionsExceedSold,
    #[msg("An existing mint must have no mint or freeze authority, no extension that can create, seize or freeze units or change its transfer fee, and exactly its declared supply in the curve")]
    UnsafeExistingMint,
    #[msg("Pipeline already has a record for the new market's address, so it couldn't register the new market")]
    MarketAlreadyRecorded,
    #[msg("The target program is the transfer hook of the token or the quote mint, so it could never receive the seed")]
    TargetIsTransferHook,
    #[msg("A vault the new market declares is one of the market's Pipeline fee accounts")]
    VaultIsFeeAccount,
    #[msg("The graduated pool would be too small for the price check to pass on rounding alone: raise the threshold or supply, widen the tolerance or turn the check off")]
    PoolTooSmallForPriceCheck,
    #[msg("A token account is marked non-transferable, so tokens sent to it could never leave")]
    AccountCannotSend,
    #[msg("A Pipeline fee account of the new market can't be paid, so trades there would fail")]
    FeeAccountCannotReceive,
    #[msg("The bounty isn't due: a graduated curve's market must be registered with Pipeline and have its token and quote fee accounts, and only a curve that can never graduate returns it")]
    BountyNotDue,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_request_data_matches_the_interface_encoding() {
        for data in [vec![], vec![7u8; 3], vec![255u8; MAX_SEED_DATA]] {
            let amounts = [123_456_789, u64::MAX];
            let request = psi::SeedRequest {
                amounts: amounts.to_vec(),
                data: data.clone(),
            };
            for discriminator in [
                psi::discriminator::SEED_LIQUIDITY,
                psi::discriminator::CHECK_SEED,
            ] {
                assert_eq!(
                    seed_request_data(discriminator, amounts, &data),
                    psi::instruction_data(discriminator, &request)
                );
            }
        }
    }
}
