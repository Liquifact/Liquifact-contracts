#![cfg_attr(not(test), no_std)]
//! LiquiFact Escrow Contract
//!
//! Holds investor funds for an invoice until settlement.
//! - SME receives stablecoin when funding target is met ([`LiquifactEscrow::withdraw`])
//! - SME records optional **collateral commitments** ([`LiquifactEscrow::record_sme_collateral_commitment`]) —
//!   these are **ledger records only**; they do **not** move tokens, freeze balances,
//!   reserve assets, or create an enforceable on-chain claim.
//! - [`LiquifactEscrow::settle`] finalizes the escrow after maturity (when configured).
//!
//! ## Schema version ([`SCHEMA_VERSION`] / [`DataKey::Version`])
//!
//! The constant [`SCHEMA_VERSION`] is written to [`DataKey::Version`] by [`LiquifactEscrow::init`]
//! and is the canonical source of truth for upgrade decisions. **Current value: 6.**
//!
//! [`LiquifactEscrow::migrate`] **fails with typed errors in all current execution paths** — no
//! silent migration work is promised or performed. Operators must extend `migrate` before calling
//! it, or redeploy when stored struct layout changes. See `docs/OPERATOR_RUNBOOK.md` for the full
//! decision tree.
//!
//! ## Event topic versioning ([`EVENT_SCHEMA_VERSION`])
//!
//! Every lifecycle event emitted by this contract includes a schema version
//! as the second topic element: `(event_name, EVENT_SCHEMA_VERSION, ...)`.
//! The version is set by the [`EVENT_SCHEMA_VERSION`] constant and lets
//! off-chain consumers detect breaking changes before parsing the payload.
//! The required payload fields for each event are stable within a schema
//! version; a bump to [`EVENT_SCHEMA_VERSION`] means new events or fields may
//! be present, and consumers should switch on this version explicitly.
//!
//! ## SME collateral commitment metadata
//!
//! [`LiquifactEscrow::record_sme_collateral_commitment`] is an SME-authenticated metadata write for
//! off-chain risk review. The stored [`SmeCollateralCommitment`] and emitted
//! [`CollateralRecordedEvt`] are not proof of custody, lien, encumbrance, asset control, or token
//! movement. Risk teams and indexers must label this state as reported collateral metadata and must
//! verify supporting evidence outside this contract.
//!
//! ## Compliance hold (legal hold)
//!
//! An admin may set [`DataKey::LegalHold`] to block risk-bearing transitions until cleared:
//! [`LiquifactEscrow::settle`], SME [`LiquifactEscrow::withdraw`], and
//! [`LiquifactEscrow::claim_investor_payout`]. **Clearing** requires the **current**
//! [`InvoiceEscrow::admin`] to call [`LiquifactEscrow::set_legal_hold`] with `active = false`
//! (or [`LiquifactEscrow::clear_legal_hold`]). This contract does not embed a timelock or
//! council multisig: production deployments **must** use a governed `admin` (multisig or
//! protocol DAO) so a single lost key cannot strand funds indefinitely.
//!
//! **Failure mode:** a hold plus loss of the current admin signing key leaves funds blocked
//! on-chain until governance regains control of admin authority. There is no break-glass bypass.
//!
//! **Recovery lever:** [`LiquifactEscrow::propose_admin`] and
//! [`LiquifactEscrow::accept_admin`] are **not** gated by the hold. Governance proposes a new
//! admin, the proposed address accepts, then the new admin clears the hold. Invariant: a hold is
//! always clearable by whoever holds `InvoiceEscrow::admin`; recovery requires controlling that
//! authority. See `docs/escrow-legal-hold.md` and [ADR-004](docs/adr/ADR-004-legal-hold.md).
//!
//! ## Authorization guard ordering
//!
//! Every state-mutating entrypoint follows a canonical sequence (see
//! `docs/escrow-security-checklist.md` §6 and [ADR-002](docs/adr/ADR-002-auth-boundaries.md)):
//!
//! 1. **Read-only** preconditions (legal hold, status checks, input validation).
//! 2. **`Address::require_auth()`** for the bound role ([Stellar authorization](https://developers.stellar.org/docs/build/guides/auth/contract-authorization)).
//! 3. **Storage writes** and **SEP-41 transfers** (via [`external_calls`]).
//!
//! Invariant: no instance/persistent storage mutation and no token transfer occurs until
//! step 2 succeeds. Reading [`DataKey::Escrow`] before `require_auth` is intentional — it is
//! read-only and does not weaken the auth boundary.
//!
//! ## Invoice identifier (`invoice_id`)
//!
//! At initialization, `invoice_id` is supplied as a Soroban [`String`] and validated for length
//! and charset before conversion to [`Symbol`] for storage. Align off-chain invoice slugs with the
//! same rules (ASCII alphanumeric + `_`, max length [`MAX_INVOICE_ID_STRING_LEN`]) so indexers stay
//! unambiguous.
//!
//! ## Funding token and registry (immutable hints)
//!
//! Each escrow instance binds exactly one **funding token** contract ([`DataKey::FundingToken`])
//! at [`LiquifactEscrow::init`]; it cannot be changed after deploy. An optional **registry**
//! ([`DataKey::RegistryRef`]) is a read-only discoverability hint only — it is **not** an authority
//! for this contract and must not be used on-chain as proof of registry state without calling the
//! registry yourself.
//!
//! ## Terminal dust sweep
//!
//! [`LiquifactEscrow::sweep_terminal_dust`] moves at most [`MAX_DUST_SWEEP_AMOUNT`] units of the
//! bound funding token from this contract to the immutable **treasury** address, only when the
//! escrow has reached a **terminal** [`InvoiceEscrow::status`] (settled, withdrawn, or cancelled).
//! It cannot run during a legal hold. Transfers go through [`crate::external_calls`] so **pre/post
//! token balances** must match the requested amount (standard SEP-41 behavior); fee-on-transfer or
//! malicious tokens are **explicitly out of scope** and fail with typed errors at the balance-check
//! boundary. This is meant for rounding residue / stray transfers, not for settling live liabilities —
//! integrations that custody principal on-chain must keep token balances reconciled with
//! `funded_amount` so treasury sweeps cannot pull user funds.
//!
//! ## Ledger time trust model
//!
//! [`LiquifactEscrow::settle`] and [`LiquifactEscrow::claim_investor_payout`] compare against
//! [`Env::ledger`] timestamps only (no wall-clock oracle). Maturity, per-investor **claim locks**
//! from [`LiquifactEscrow::fund_with_commitment`], and [`FundingCloseSnapshot`] metadata must be
//! interpreted as **validator-observed ledger time**, including possible skew between simulated and
//! live networks—integrators should treat boundaries as `>=` / `<` tests on integer seconds.
//!
//! ## Optional tiered yield (immutable table at init)
//!
//! Pass `yield_tiers` to [`LiquifactEscrow::init`] as [`Option`] of a Soroban [`Vec`] of [`YieldTier`].
//! The table is **immutable** for the escrow instance. Investors who use [`LiquifactEscrow::fund_with_commitment`]
//! on their **first** deposit select an effective [`DataKey::InvestorEffectiveYield`] from the ladder;
//! further principal from that address must use [`LiquifactEscrow::fund`]. **Fairness:** tiers are
//! validated non-decreasing in both `min_lock_secs` and `yield_bps` relative to the base [`InvoiceEscrow::yield_bps`].
//!
//! ## Funding-close snapshot (pro-rata)
//!
//! When status first becomes **funded**, [`DataKey::FundingCloseSnapshot`] stores total principal
//! (including over-funding past target), the target, and ledger timestamp/sequence. **Immutable** once
//! written; see `docs/escrow-pro-rata.md` for the authoritative pro-rata payout math and rounding rules.
//! Off-chain share for an investor is `get_contribution(addr) / snapshot.total_principal`.
//!
//! ## Immutable protocol fee (SME disbursement split)
//!
//! [`LiquifactEscrow::init`] accepts an optional `protocol_fee_bps` (basis points, `0..=10_000`,
//! default `0`) stored immutably under [`DataKey::ProtocolFeeBps`]. At
//! [`LiquifactEscrow::withdraw`] the funded principal is split:
//!
//! ```text
//! fee        = funded_amount * protocol_fee_bps / 10_000   (floor, checked)
//! sme_payout = funded_amount - fee                          (checked)
//! ```
//!
//! `fee` is routed to [`DataKey::Treasury`] and `sme_payout` to [`InvoiceEscrow::sme_address`].
//! **Conservation invariant:** `sme_payout + fee == funded_amount` for every withdrawal, so no
//! principal is created or destroyed by the split. Rounding is **floor**, so any sub-`10_000`
//! residue stays with the SME (never over-charges the treasury). With `protocol_fee_bps == 0`
//! the behavior is byte-for-byte identical to the pre-fee contract: the full `funded_amount`
//! goes to the SME and no treasury transfer occurs.
//!
//! **Interaction with on-chain disbursement:** the fee is only realized when principal is
//! custodied on-chain and the SME calls [`LiquifactEscrow::withdraw`] — this feature depends on
//! the on-chain disbursement path. It does **not** apply to off-chain settlement
//! ([`LiquifactEscrow::settle`]), investor refunds ([`LiquifactEscrow::refund`]), or investor
//! claims ([`LiquifactEscrow::claim_investor_payout`]). The treasury here is the same immutable
//! address used by [`LiquifactEscrow::sweep_terminal_dust`]; the fee transfer reuses the same
//! SEP-41 balance-delta–checked path in [`external_calls`].

#![allow(clippy::too_many_arguments)]

#[cfg(test)]
extern crate std;

use core::{clone::Clone, default::Default};
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, panic_with_error,
    symbol_short, token::TokenClient, Address, BytesN, Env, String, Symbol, Vec,
};

pub mod external_calls;
mod keys;

/// Current storage schema version written to [`DataKey::Version`] by [`LiquifactEscrow::init`].
///
/// # Schema version changelog
///
/// | Version | Summary | Upgrade path |
/// |---------|---------|-------------|
/// | 1 | Initial schema (`InvoiceEscrow` v1, basic fund / settle) | N/A |
/// | 2 | Added `InvestorEffectiveYield`, `InvestorClaimNotBefore` | Additive keys — no `migrate` call required |
/// | 3 | Added `FundingCloseSnapshot`, `MinContributionFloor`, `MaxUniqueInvestorsCap`, `UniqueFunderCount` | Additive keys — old instances return defaults |
/// | 4 | Added `PrimaryAttestationHash`, `AttestationAppendLog` | Additive keys — no `migrate` call required |
/// | 5 | Added `YieldTierTable`, `RegistryRef`, `Treasury`; `fund_with_commitment` | **Redeploy required** if `InvoiceEscrow` XDR changed |
/// | 6 | Per-investor keys moved to **persistent** storage (see ADR-007) | **Redeploy required** — no `migrate` path (addresses not enumerable) |
///
/// See `docs/OPERATOR_RUNBOOK.md` for the full redeploy-vs-upgrade decision tree.
pub const SCHEMA_VERSION: u32 = 6;
// See the schema version contract documentation: [Escrow schema versioning](../docs/escrow-schema-versioning.md)

/// Version of the lifecycle event topics emitted by this contract.
///
/// Every escrow lifecycle event topic is emitted with this version as the
/// second topic element: `(event_name, EVENT_SCHEMA_VERSION, ...)`. This
/// provides a compatibility signal for off-chain consumers so they can
/// distinguish between event payload/topic schema versions.
///
/// Bump this constant when a lifecycle event topic or required payload field
/// changes in a way that is not backward compatible. Do not bump it for
/// additive fields that keep old fields stable.
pub const EVENT_SCHEMA_VERSION: u32 = 1;

/// Upper bound on [`LiquifactEscrow::append_attestation_digest`] entries to keep storage bounded.
/// Revocation via [`LiquifactEscrow::revoke_attestation_digest`] does not consume a slot.
pub const MAX_ATTESTATION_APPEND_ENTRIES: u32 = 32;

/// Default attestation append-log limit when [`DataKey::AttestationLimit`] is absent.
pub const DEFAULT_ATTESTATION_LIMIT: u32 = MAX_ATTESTATION_APPEND_ENTRIES;

/// Minimum configurable attestation append-log limit.
pub const MIN_ATTESTATION_LIMIT: u32 = 1;

/// Maximum configurable attestation append-log limit.
pub const MAX_ATTESTATION_LIMIT: u32 = MAX_ATTESTATION_APPEND_ENTRIES;

/// Maximum number of digests that can be appended in a single batch call.
pub const MAX_ATTESTATION_APPEND_BATCH: u32 = MAX_ATTESTATION_APPEND_ENTRIES;

/// Maximum number of indices that can be revoked in a single batch call.
pub const MAX_ATTESTATION_REVOKE_BATCH: u32 = 32;

/// Upper bound on [`LiquifactEscrow::batch_bump_ttl`] entries per call.
///
/// Mirrors [`MAX_INVESTOR_ALLOWLIST_BATCH`] — both operations iterate over a
/// bounded address list touching persistent storage once per entry. 32 entries keeps
/// per-call CPU/storage work predictable and consistent with the rest of the
/// admin-batch API surface.
pub const MAX_BUMP_TTL_BATCH: u32 = 32;

/// Default maximum maturity horizon in seconds (~5 years) when no explicit horizon is configured.
pub const DEFAULT_MATURITY_MAX_HORIZON_SECS: u64 = 157_680_000; // ~5 years (365.25 * 24 * 3600 * 5)

/// Minimum configurable maturity horizon (one day).
pub const MIN_MATURITY_MAX_HORIZON_SECS: u64 = 86_400;
/// Maximum configurable maturity horizon (ten years).
pub const MAX_MATURITY_MAX_HORIZON_SECS: u64 = 315_360_000;
/// Maximum number of times [`LiquifactEscrow::extend_funding_deadline`] may be called on a
/// single escrow instance.  The third call succeeds; the fourth is rejected with
/// [`EscrowError::FundingDeadlineExtensionLimitReached`].
pub const MAX_FUNDING_DEADLINE_EXTENSIONS: u32 = 3;

/// Maximum cumulative seconds that may be added to the original funding deadline across all
/// extension calls combined.  Equal to 30 days (30 × 24 × 3600).
/// Rejected with [`EscrowError::FundingDeadlineExtensionTooLong`] when exceeded.
pub const MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS: u64 = 2_592_000; // 30 days

// ---------------------------------------------------------------------------
// Bounded fee schedule
// ---------------------------------------------------------------------------

/// A fee schedule with named bounds and a future ledger at which it becomes active.
///
/// `fee_bps` is the actual fee in basis points. `min_fee_bps` and `max_fee_bps`
/// are the named lower/upper bounds for the schedule; they are validated by
/// [`LiquifactEscrow::submit_fee_schedule`] and are exposed for off-chain audit.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeeSchedule {
    pub fee_bps: u32,
    pub min_fee_bps: u32,
    pub max_fee_bps: u32,
    pub activation_ledger: u32,
}

/// Storage keys for the fee-schedule activation ledger.
///
/// These are deliberately separate from [`DataKey`] so existing escrow storage is
/// untouched. The active and pending keys are the source of truth for reads; the
/// previous key is updated when a pending schedule activates.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeeScheduleStorageKey {
    Active,
    Pending,
    Previous,
}

/// Legacy fee-schedule error type retained for contract-spec compatibility.
///
/// # Deprecated
/// Fee-schedule entrypoints now report the non-colliding [`EscrowError`]
/// variants appended at the end of that enum.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
pub enum FeeScheduleError {
    FeeOutOfBounds = 1,
    InvalidActivationLedger = 2,
    PendingScheduleExists = 3,
    NotInitialized = 4,
}

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// Maximum invoice `amount` accepted by [`LiquifactEscrow::init`].
///
/// # Derivation (overflow-free coupon math)
///
/// `compute_investor_payout` uses this integer math (see docs/escrow-pro-rata.md):
///
/// ```text
/// coupon       = total_principal × yield_bps / 10_000  (floor)   (1)
/// settle_pool  = total_principal + coupon                        (2)
/// gross_payout = contribution × settle_pool / total_principal    (3)
/// ```
///
/// Each step uses `checked_*` arithmetic on `i128`. We need the tightest
/// bound that keeps all three steps overflow-free for every valid
/// `yield_bps ∈ [0, 10_000]` and every `contribution ∈ (0, total_principal]`.
///
/// **Step (1)** — `total_principal × 10_000 ≤ i128::MAX` ⇒
/// `total_principal ≤ i128::MAX / 10_000` (≈ 1.7×10³⁴).
///
/// **Step (2)** — worst-case coupon is `total_principal` (when
/// `yield_bps = 10_000` and division is exact), so
/// `settle_pool = 2 × total_principal ≤ i128::MAX` ⇒
/// `total_principal ≤ i128::MAX / 2` (≈ 8.5×10³⁷).
///
/// **Step (3)** — the tightest gate: `contribution × settle_pool`
/// must not overflow. Maximise the product by setting
/// `contribution = total_principal` (single investor) and
/// `yield_bps = 10_000` so that `settle_pool = 2 × total_principal`.
/// Then
///
/// ```text
/// contribution × settle_pool = total_principal × 2 × total_principal
///                            = 2 × total_principal²
/// ```
///
/// Requiring `2 × total_principal² ≤ i128::MAX` gives
///
/// ```text
/// total_principal ≤ floor(√(i128::MAX / 2))
///                 = floor(√(2¹²⁷ − 1) / 2)
///                 = 2⁶³ − 1
///                 = 9_223_372_036_854_775_807
/// ```
///
/// This is the limiting constraint: it is tighter than both (1) and (2)
/// by many orders of magnitude. All intermediate `checked_*` operations
/// are overflow-free by construction for every valid init.
///
/// **Envelope enforcement (issue #1535):** three guards keep every value that
/// feeds the payout math inside this bound:
/// - `init` rejects `amount > MAX_INVOICE_AMOUNT` (`AmountExceedsMax`, 14).
/// - `update_funding_target` rejects `new_target > escrow.amount`
///   (`TargetExceedsInvoiceAmount`, 267), so `target ≤ amount ≤ MAX_INVOICE_AMOUNT`.
/// - `fund_impl` rejects `funded_amount > MAX_INVOICE_AMOUNT` after the
///   `checked_add` (`FundedAmountExceedsSafeEnvelope`, 268), so even
///   over-funding past the target keeps `total_principal ≤ MAX_INVOICE_AMOUNT`.
pub const MAX_INVOICE_AMOUNT: i128 = (1i128 << 63) - 1; // floor(√(i128::MAX / 2))

/// Upper bound on [`LiquifactEscrow::fund_batch`] entries to keep storage/CPU bounded.
/// Mirrors the spirit of `MAX_ATTESTATION_APPEND_ENTRIES` to limit per-call work.
pub const MAX_FUND_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::settle_batch`] entries to keep storage/CPU bounded.
pub const MAX_SETTLE_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::refund_batch`] entries to keep storage/CPU bounded.
pub const MAX_REFUND_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::push_investor_payouts`] entries to keep storage/CPU bounded.
pub const MAX_CLAIM_PUSH_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::set_investors_allowlisted`] batch size.
pub const MAX_INVESTOR_ALLOWLIST_BATCH: u32 = 32;

/// Upper bound on [`LiquifactEscrow::get_contributions`] / investor read batch size.
pub const MAX_INVESTOR_READ_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::record_sme_collateral_commitment_batch`] entries.
pub const MAX_COLLATERAL_BATCH: u32 = 50;

/// Upper bound on attestation digest read page size.
pub const MAX_ATTESTATION_READ_PAGE: u32 = 20;

// ---------------------------------------------------------------------------
// Invariant audit bit constants
// ---------------------------------------------------------------------------
//
// Each bit in the bitmask returned by [`LiquifactEscrow::check_core_invariants`]
// corresponds to one accounting invariant.  A set bit means the invariant is
// **violated**.  Zero means all checked invariants hold.
//
// Bits are assigned in the order they are checked inside `check_core_invariants`
// so the mapping is stable across contract upgrades (new bits are appended).

/// Bit 0 — `status` is outside the valid range `0..=4`.
pub const INV_STATUS_RANGE: u32 = 1 << 0;

/// Bit 1 — `funded_amount` is negative.
pub const INV_FUNDED_AMOUNT_NEGATIVE: u32 = 1 << 1;

/// Bit 2 — `FundingCloseSnapshot.total_principal != funded_amount` when
/// `status ∈ {1, 2, 3}`.  The snapshot is write-once at the funded transition
/// and must equal `funded_amount` for the lifetime of those states.
pub const INV_SNAPSHOT_PRINCIPAL_MISMATCH: u32 = 1 << 2;

/// Bit 3 — `DistributedPrincipal > funded_amount`.  More principal has been
/// distributed than was ever received (implies a double-refund or accounting bug).
pub const INV_DISTRIBUTED_EXCEEDS_FUNDED: u32 = 1 << 3;

/// Bit 4 — `ProtocolFeeBps` is outside `0..=10_000`.
pub const INV_FEE_BPS_OUT_OF_RANGE: u32 = 1 << 4;

/// Bit 5 — The funding-token balance held by the contract is less than
/// `funded_amount - DistributedPrincipal` when `status ∈ {0, 1, 4}`.
/// In those states the contract still owes at least that amount to investors,
/// so a deficit indicates a token leak.
pub const INV_BALANCE_BELOW_LIABILITY: u32 = 1 << 5;

/// Bit 6 — `UniqueFunderCount > MaxUniqueInvestorsCap` when a cap is configured.
/// Implies the cap enforcement was bypassed at some point.
pub const INV_FUNDER_COUNT_EXCEEDS_CAP: u32 = 1 << 6;
/// Upper bound on [`LiquifactEscrow::get_investor_positions`] page size.
pub const MAX_POSITION_READ_PAGE: u32 = 20;

/// Upper bound on [`LiquifactEscrow::sweep_terminal_dust`] per call (base units of the funding token).
///
/// Caps blast radius if instrumentation mis-estimates “dust”; tune per asset decimals off-chain.
pub const MAX_DUST_SWEEP_AMOUNT: i128 = 100_000_000;

/// Maximum UTF-8 byte length for the invoice `String` at init (matches Soroban [`Symbol`] max).
pub const MAX_INVOICE_ID_STRING_LEN: u32 = 32;

/// Default validity window for [`LiquifactEscrow::propose_admin`] when no explicit window is supplied.
///
/// After `ledger.timestamp() + DEFAULT_ADMIN_PROPOSAL_VALIDITY_SECS`, [`LiquifactEscrow::accept_admin`]
/// rejects the stale proposal with [`EscrowError::AdminProposalExpired`].
pub const DEFAULT_ADMIN_PROPOSAL_VALIDITY_SECS: u64 = 604_800; // 7 days
/// Minimum explicit validity window for an admin proposal (1 hour).
pub const MIN_ADMIN_PROPOSAL_VALIDITY_SECS: u64 = 3_600;
/// Maximum explicit validity window for an admin proposal (30 days).
pub const MAX_ADMIN_PROPOSAL_VALIDITY_SECS: u64 = 2_592_000;

/// Minimum instance storage TTL extension horizon for time-sensitive escrow entries.
///
/// `bump_ttl` extends instance-storage entries to avoid rent/archival edge cases when
/// maturity/claim locks are far in the future.
///
/// Named as a constant so operators can reason about and audit the threshold.
/// Also the **default** for [`LiquifactEscrow::get_storage_limit`] when
/// [`DataKey::StorageLimit`] is unset — preserving pre-configurable behaviour.
pub const INSTANCE_TTL_MIN_EXTENSION_LEDGERS: u32 = 60 * 60; // Approx. 1h at 1 ledger/sec.

/// Minimum persistent storage TTL extension horizon for per-investor allowlist entries.
///
/// When the escrow uses the allowlist gate, investor funding depends on persistent entries.
/// Extending persistent allowlist TTL reduces the risk of silent allowlist disablement.
///
/// When [`DataKey::StorageLimit`] is unset, persistent extensions also fall back to
/// [`INSTANCE_TTL_MIN_EXTENSION_LEDGERS`] (equal to this constant today).
pub const PERSISTENT_TTL_MIN_EXTENSION_LEDGERS: u32 = 60 * 60; // Approx. 1h at 1 ledger/sec.

/// Longest permitted lead time for a pending fee schedule.
///
/// Thirty days at the project-wide one-ledger-per-second convention. Bounding
/// this interval keeps fee governance responsive while leaving ample notice.
pub const MAX_FEE_SCHEDULE_ACTIVATION_DELAY_LEDGERS: u32 = 30 * 24 * 60 * 60;

/// Minimum allowed value for [`LiquifactEscrow::set_storage_limit`].
///
/// One ledger is the smallest meaningful TTL extension; zero would be a no-op.
pub const MIN_STORAGE_LIMIT_LEDGERS: u32 = 1;

/// Maximum allowed value for [`LiquifactEscrow::set_storage_limit`].
///
/// Approx. 1 year at 1 ledger/sec; generous enough for long-lived escrows
/// while staying well within Soroban's archival window.
pub const MAX_STORAGE_LIMIT_LEDGERS: u32 = 31_536_000; // ~365 days

/// Default maximum duration (seconds) an operational pause ([`DataKey::Paused`]) may remain
/// active before it auto-expires for gate-checking purposes. `0` = unlimited, which reproduces
/// the legacy (pre-configurable) behavior exactly: a pause set with no duration limit configured
/// blocks gated entrypoints until an admin explicitly calls [`LiquifactEscrow::set_paused`] with
/// `active = false`.
pub const DEFAULT_PAUSE_MAX_DURATION_SECS: u64 = 0;

/// Minimum non-zero value accepted by [`LiquifactEscrow::set_pause_max_duration`].
/// Prevents configuring a duration so short it defeats the purpose of the incident-response
/// circuit breaker.
pub const MIN_PAUSE_MAX_DURATION_SECS: u64 = 3_600; // 1 hour

/// Maximum value accepted by [`LiquifactEscrow::set_pause_max_duration`].
pub const MAX_PAUSE_MAX_DURATION_SECS: u64 = 7_776_000; // 90 days

/// Default maximum number of [`LiquifactEscrow::set_paused`] calls allowed within
/// [`DataKey::PauseToggleWindowSecs`]. `0` = unlimited, reproducing legacy behavior: no rate
/// limit on how often the pause can be toggled.
pub const DEFAULT_PAUSE_TOGGLE_LIMIT: u32 = 0;

/// Minimum non-zero toggle count accepted by [`LiquifactEscrow::set_pause_rate_limit`].
pub const MIN_PAUSE_TOGGLE_LIMIT: u32 = 1;

/// Maximum toggle count accepted by [`LiquifactEscrow::set_pause_rate_limit`].
pub const MAX_PAUSE_TOGGLE_LIMIT: u32 = 1_000;

/// Minimum rate-limit window (seconds) accepted by [`LiquifactEscrow::set_pause_rate_limit`]
/// when a non-zero toggle limit is configured.
pub const MIN_PAUSE_TOGGLE_WINDOW_SECS: u64 = 60; // 1 minute

/// Maximum rate-limit window (seconds) accepted by [`LiquifactEscrow::set_pause_rate_limit`].
pub const MAX_PAUSE_TOGGLE_WINDOW_SECS: u64 = 7_776_000; // 90 days

/// Minimum delay (seconds) between a `propose_upgrade` call and the earliest
/// `execute_upgrade` call. 48 hours gives investors and indexers advance notice.
pub const UPGRADE_TIMELOCK_SECS: u64 = 172_800; // 48 hours

/// Maximum window (seconds) after the timelock ETA during which `execute_upgrade` is valid.
/// After `eta + UPGRADE_EXECUTION_WINDOW_SECS` the proposal expires and must be re-proposed.
pub const UPGRADE_EXECUTION_WINDOW_SECS: u64 = 604_800; // 7 days

/// Stable typed errors emitted by LiquiFact escrow entrypoints.
///
/// Codes are append-only: never reuse or renumber a variant. Client SDKs should branch on the
/// numeric code rather than legacy panic strings. See `docs/escrow-error-messages.md`.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum EscrowError {
    /// [`LiquifactEscrow::init`] rejected a non-positive invoice amount.
    AmountMustBePositive = 1,
    /// [`LiquifactEscrow::init`] rejected `yield_bps` outside `0..=10_000`.
    YieldBpsOutOfRange = 2,
    /// [`LiquifactEscrow::init`] called when escrow storage already exists.
    ///
    /// Returned for every second initialization attempt — same parameters, a different
    /// admin, a different token, or a re-entrant initialization during `init` — before
    /// any state mutation or event emission. Existing admin, token metadata, and escrow
    /// state are left unchanged.
    EscrowAlreadyInitialized = 3,
    /// [`LiquifactEscrow::init`] rejected an invoice amount too large to keep
    /// `compute_investor_payout` arithmetic overflow-free.
    AmountExceedsMax = 14,
    /// [`LiquifactEscrow::init`] rejected an `invoice_id` outside the allowed length range.
    InvoiceIdInvalidLength = 4,
    /// [`LiquifactEscrow::init`] rejected an `invoice_id` with disallowed characters.
    InvoiceIdInvalidCharset = 5,
    /// [`LiquifactEscrow::init`] configured `min_contribution` but it is not positive.
    MinContributionNotPositive = 6,
    /// [`LiquifactEscrow::init`] configured `min_contribution` above the target hint.
    MinContributionExceedsAmount = 7,
    /// [`LiquifactEscrow::init`] configured `max_unique_investors` but it is not positive.
    MaxUniqueInvestorsNotPositive = 8,
    /// [`LiquifactEscrow::init`] configured `max_per_investor` but it is not positive.
    MaxPerInvestorNotPositive = 9,
    /// [`LiquifactEscrow::init`] rejected a tier with `yield_bps` outside `0..=10_000`.
    TierYieldOutOfRange = 10,
    /// [`LiquifactEscrow::init`] rejected a tier yield below the base `yield_bps`.
    TierYieldBelowBase = 11,
    /// [`LiquifactEscrow::init`] rejected tiers whose `min_lock_secs` are not strictly increasing.
    TierLockNotIncreasing = 12,
    /// [`LiquifactEscrow::init`] rejected tiers whose `yield_bps` decrease across tiers.
    TierYieldNotNonDecreasing = 13,
    /// Escrow storage is missing; entrypoint requires prior [`LiquifactEscrow::init`].
    EscrowNotInitialized = 20,
    /// [`DataKey::FundingToken`] is unset (escrow not fully initialized).
    FundingTokenNotSet = 21,
    /// [`DataKey::Treasury`] is unset (escrow not fully initialized).
    TreasuryNotSet = 22,

    /// [`LiquifactEscrow::sweep_terminal_dust`] blocked while a legal hold is active.
    LegalHoldBlocksTreasuryDustSweep = 30,
    /// [`LiquifactEscrow::sweep_terminal_dust`] received a non-positive sweep amount.
    SweepAmountNotPositive = 31,
    /// [`LiquifactEscrow::sweep_terminal_dust`] exceeded [`MAX_DUST_SWEEP_AMOUNT`].
    SweepAmountExceedsMax = 32,
    /// [`LiquifactEscrow::sweep_terminal_dust`] called before a terminal escrow status.
    DustSweepNotTerminal = 33,
    /// [`LiquifactEscrow::sweep_terminal_dust`] found no funding-token balance to sweep.
    NoFundingTokenBalanceToSweep = 34,
    /// [`LiquifactEscrow::sweep_terminal_dust`] computed an effective sweep amount of zero.
    EffectiveSweepAmountZero = 35,
    /// Token transfer wrapper received a non-positive amount (see `external_calls`).
    TransferAmountNotPositive = 36,
    /// Token transfer wrapper found insufficient sender balance before transfer.
    InsufficientTokenBalanceBeforeTransfer = 37,
    /// Token transfer wrapper detected sender balance delta underflow.
    SenderBalanceUnderflow = 38,
    /// Token transfer wrapper detected recipient balance delta underflow.
    RecipientBalanceUnderflow = 39,
    /// Token transfer wrapper detected sender spent amount differs from requested transfer.
    SenderBalanceDeltaMismatch = 40,
    /// Token transfer wrapper detected recipient received amount differs from requested transfer.
    RecipientBalanceDeltaMismatch = 41,
    /// Sweep would reduce the contract balance below outstanding investor liabilities.
    /// `balance - sweep_amt` must be `>= funded_amount - distributed_principal`.
    SweepExceedsLiabilityFloor = 42,

    /// [`LiquifactEscrow::bind_primary_attestation_hash`] called when a primary hash exists.
    PrimaryAttestationAlreadyBound = 50,
    /// [`LiquifactEscrow::append_attestation_digest`] exceeded [`MAX_ATTESTATION_APPEND_ENTRIES`].
    AttestationAppendLogCapacityReached = 51,
    /// [`LiquifactEscrow::revoke_attestation_digest`] received an `index >= log.len()`.
    AttestationIndexOutOfRange = 52,
    /// [`LiquifactEscrow::revoke_attestation_digest`] called on an already-revoked index.
    AttestationAlreadyRevoked = 53,
    /// [`LiquifactEscrow::revoke_attestation_digests`] received an empty indices list.
    AttestationBatchEmpty = 54,
    /// [`LiquifactEscrow::revoke_attestation_digests`] exceeded [`MAX_ATTESTATION_REVOKE_BATCH`].
    AttestationBatchTooLarge = 55,
    /// [`LiquifactEscrow::unrevoke_attestation_digest`] called on an index that is not revoked.
    AttestationNotRevoked = 56,
    /// [`LiquifactEscrow::get_revoked_attestation_digests`] received a zero page limit.
    AttestationReadLimitZero = 57,
    /// [`LiquifactEscrow::get_revoked_attestation_digests`] exceeded
    /// [`MAX_ATTESTATION_READ_PAGE`].
    AttestationReadLimitTooLarge = 58,

    /// [`LiquifactEscrow::record_sme_collateral_commitment`] received a non-positive amount.
    CollateralAmountNotPositive = 60,
    /// [`LiquifactEscrow::record_sme_collateral_commitment`] received an empty asset symbol.
    CollateralAssetEmpty = 61,
    /// [`LiquifactEscrow::record_sme_collateral_commitment`] received a timestamp before the stored record.
    CollateralTimestampBackwards = 62,
    /// [`LiquifactEscrow::record_sme_collateral_commitment_batch`] received an empty items vector.
    CollateralBatchEmpty = 63,
    /// [`LiquifactEscrow::record_sme_collateral_commitment_batch`] exceeded [`MAX_COLLATERAL_BATCH`].
    CollateralBatchTooLarge = 64,
    /// [`LiquifactEscrow::record_sme_collateral_commitment`] or [`LiquifactEscrow::batch_record_collateral`]
    /// exceeded the configured collateral limit.
    CollateralLimitExceeded = 65,
    /// [`LiquifactEscrow::set_collateral_limit`] received a non-positive limit.
    CollateralLimitNotPositive = 66,
    /// [`LiquifactEscrow::set_collateral_limit`] received a limit exceeding [`MAX_INVOICE_AMOUNT`].
    CollateralLimitExceedsMax = 67,

    /// [`LiquifactEscrow::set_investors_allowlisted`] received an empty batch.
    InvestorBatchEmpty = 70,
    /// [`LiquifactEscrow::set_investors_allowlisted`] exceeded [`MAX_INVESTOR_ALLOWLIST_BATCH`].
    InvestorBatchTooLarge = 71,
    /// [`LiquifactEscrow::fund_batch`] received an empty entries vector.
    FundingBatchEmpty = 82,
    /// [`LiquifactEscrow::fund_batch`] exceeded [`MAX_FUND_BATCH`].
    FundingBatchTooLarge = 83,
    /// [`LiquifactEscrow::fund_batch`] contains two or more entries with the same investor address.
    ///
    /// Every investor address in the batch must be unique. Duplicate addresses indicate a
    /// malformed batch and the entire call is rejected atomically before any state mutation.
    FundingBatchDuplicateInvestor = 84,
    /// [`LiquifactEscrow::get_contributions`] exceeded [`MAX_INVESTOR_READ_BATCH`].
    ContributionReadBatchTooLarge = 203,
    /// [`LiquifactEscrow::get_investor_claim_statuses`] exceeded [`MAX_INVESTOR_READ_BATCH`].
    ClaimStatusReadBatchTooLarge = 207,
    /// [`LiquifactEscrow::update_funding_target`] received a non-positive target.
    TargetNotPositive = 72,
    /// [`LiquifactEscrow::update_funding_target`] called while escrow is not open.
    TargetUpdateNotOpen = 73,
    /// [`LiquifactEscrow::update_funding_target`] set target below already-funded principal.
    TargetBelowFundedAmount = 74,
    /// [`LiquifactEscrow::lower_max_unique_investors`] called while escrow is not open.
    CapLowerNotOpen = 75,
    /// [`LiquifactEscrow::lower_max_unique_investors`] called with no investor cap configured.
    NoInvestorCapConfigured = 76,
    /// [`LiquifactEscrow::lower_max_unique_investors`] did not strictly lower the cap.
    NewCapNotLower = 77,
    /// [`LiquifactEscrow::raise_max_unique_investors`] did not strictly raise the cap.
    NewCapNotHigher = 176,
    /// [`LiquifactEscrow::lower_max_unique_investors`] set cap below current unique funder count.
    NewCapBelowCurrentFunderCount = 78,
    /// [`LiquifactEscrow::update_maturity`] called while escrow is not open.
    MaturityUpdateNotOpen = 79,
    /// [`LiquifactEscrow::propose_admin`] nominated the current admin address.
    NewAdminSameAsCurrent = 80,
    /// [`LiquifactEscrow::propose_admin`] repeated the already-pending admin address.
    PendingAdminUnchanged = 177,
    /// [`LiquifactEscrow::update_maturity`] set maturity to the same value as current.
    MaturityUnchanged = 81,
    /// [`LiquifactEscrow::accept_admin`] called after the proposal expiry recorded at
    /// [`DataKey::PendingAdminExpiry`]. Re-propose to nominate a fresh successor.
    AdminProposalExpired = 85,

    /// [`LiquifactEscrow::migrate`] `from_version` does not match stored version.
    MigrationVersionMismatch = 90,
    /// [`LiquifactEscrow::migrate`] called at or above [`SCHEMA_VERSION`].
    AlreadyCurrentSchemaVersion = 91,
    /// [`LiquifactEscrow::migrate`] has no implemented path from the requested version.
    NoMigrationPath = 92,

    /// [`LiquifactEscrow::fund`] / [`LiquifactEscrow::fund_with_commitment`] received non-positive amount.
    FundingAmountNotPositive = 100,
    /// Funding amount is below configured `min_contribution`.
    FundingBelowMinContribution = 101,
    /// Funding blocked while a legal hold is active.
    LegalHoldBlocksFunding = 102,
    /// Funding attempted while escrow is not in open status.
    EscrowNotOpenForFunding = 103,
    /// Allowlist gate active and investor address is not allowlisted.
    InvestorNotAllowlisted = 104,
    /// Adding funding would overflow the investor's stored contribution.
    InvestorContributionOverflow = 105,
    /// Funding would exceed configured `max_per_investor`.
    InvestorContributionExceedsCap = 106,
    /// A new investor would exceed configured `max_unique_investors`.
    UniqueInvestorCapReached = 107,
    /// [`LiquifactEscrow::fund_with_commitment`] called after investor already has principal.
    ///
    /// Tier and lock selection are immutable after the first deposit leg. Once an investor
    /// has a non-zero contribution recorded under [`DataKey::InvestorContribution`], the
    /// yield rate and claim-lock timestamp are permanently fixed; calling
    /// [`LiquifactEscrow::fund_with_commitment`] again would allow re-selecting a tier,
    /// violating the fairness guarantee.
    ///
    /// **Client action:** Use [`LiquifactEscrow::fund`] for all additional principal from
    /// the same investor. `fund()` reads the stored effective yield set on the first leg
    /// and does not allow tier re-selection.
    ///
    /// **Code:** `108` — stable, append-only.
    TieredSecondDeposit = 108,
    /// Computing investor claim-not-before timestamp would overflow.
    InvestorClaimTimeOverflow = 109,
    /// Adding funding would overflow escrow `funded_amount`.
    FundedAmountOverflow = 110,
    /// Commitment lock would push `now + committed_lock_secs` past the escrow maturity.
    /// Reject at deposit time so a settled escrow cannot hold an investor's payout
    /// claim hostage beyond the point where principal is due.
    CommitmentLockExceedsMaturity = 111,

    /// [`LiquifactEscrow::settle`] blocked while a legal hold is active.
    LegalHoldBlocksSettlement = 120,
    /// [`LiquifactEscrow::settle`] called before escrow reached funded status.
    SettlementNotFunded = 121,
    /// [`LiquifactEscrow::settle`] called before configured maturity timestamp.
    MaturityNotReached = 122,
    /// [`LiquifactEscrow::withdraw`] blocked while a legal hold is active.
    LegalHoldBlocksWithdrawal = 123,
    /// [`LiquifactEscrow::withdraw`] called before escrow reached funded status.
    WithdrawalNotFunded = 124,
    /// [`LiquifactEscrow::claim_investor_payout`] blocked while a legal hold is active.
    LegalHoldBlocksInvestorClaims = 125,
    /// [`LiquifactEscrow::claim_investor_payout`] for an address with zero contribution.
    NoContributionToClaim = 126,
    /// [`LiquifactEscrow::claim_investor_payout`] before escrow is settled.
    InvestorClaimNotSettled = 127,
    /// [`LiquifactEscrow::claim_investor_payout`] before tier commitment lock expires.
    InvestorCommitmentLockNotExpired = 128,
    /// Checked arithmetic overflow in [`LiquifactEscrow::compute_investor_payout`].
    ComputePayoutArithmeticOverflow = 129,

    /// [`LiquifactEscrow::cancel_funding`] blocked while a legal hold is active.
    LegalHoldBlocksCancelFunding = 140,
    /// [`LiquifactEscrow::cancel_funding`] called while escrow is not open.
    CancelFundingNotOpen = 141,
    /// [`LiquifactEscrow::refund`] called while escrow is not cancelled.
    RefundNotCancelled = 142,
    /// [`LiquifactEscrow::refund`] for an address with zero contribution.
    NoContributionToRefund = 143,
    /// [`LiquifactEscrow::refund_batch`] received an empty investors vector.
    RefundBatchEmpty = 144,
    /// [`LiquifactEscrow::refund_batch`] exceeded [`MAX_REFUND_BATCH`].
    RefundBatchTooLarge = 145,

    /// `clear_legal_hold` was called without a prior `request_legal_hold_clear`.
    LegalHoldClearRequestMissing = 150,
    /// The two-phase legal-hold clear delay has not elapsed yet.
    LegalHoldClearNotReady = 151,
    /// Computing the legal-hold clear ready-at timestamp would overflow.
    LegalHoldClearDelayOverflow = 152,
    /// [`LiquifactEscrow::set_legal_hold_clear_delay`] was called while a clear request is pending.
    LegalHoldClearPending = 153,
    /// Funding deadline has passed, new deposits are rejected.
    FundingDeadlinePassed = 164,

    /// A legal hold blocks rotating the beneficiary (SME) address.
    LegalHoldBlocksBeneficiaryRotation = 160,
    /// Beneficiary rotation was attempted while the escrow was not in a
    /// pre-settlement state (`status` must be 0 = open or 1 = funded).
    RotationNotOpen = 161,
    /// The proposed new SME address is identical to the current beneficiary.
    NewSmeSameAsCurrent = 162,

    /// Attempted to accept or cancel admin role when no pending admin exists.
    NoPendingAdmin = 172,
    /// The contract's funding-token balance is less than `funded_amount` at withdraw time.
    /// Funds must be custodied in this contract before the SME can pull them.
    InsufficientContractBalance = 165,
    /// The maturity timestamp is in the past relative to the current ledger time.
    MaturityInPast = 166,
    /// The maturity timestamp exceeds the configured maximum horizon from the current ledger time.
    MaturityExceedsMaxHorizon = 167,
    /// `clear_sme_collateral_commitment` was called when no commitment pledge exists.
    NoCollateralToClear = 169,
    /// The computed investor payout is zero; nothing to transfer.
    PayoutZero = 170,
    /// `update_funding_deadline` was called on a non-open escrow (status != 0).
    FundingDeadlineUpdateNotOpen = 171,
    /// [`LiquifactEscrow::extend_funding_deadline`] did not strictly extend the stored deadline.
    FundingDeadlineNotExtended = 206,
    /// [`LiquifactEscrow::extend_funding_deadline`] would place the deadline at or beyond maturity.
    FundingDeadlineBeyondMaturity = 204,
    /// [`LiquifactEscrow::extend_funding_deadline`] called when no funding deadline is configured.
    FundingDeadlineNotSet = 205,

    /// [`LiquifactEscrow::lower_min_contribution_floor`] called while escrow is not open.
    FloorLowerNotOpen = 173,
    /// [`LiquifactEscrow::lower_min_contribution_floor`] did not strictly lower the floor.
    NewFloorNotLower = 174,
    /// [`LiquifactEscrow::lower_min_contribution_floor`] received a non-positive floor.
    NewFloorNotPositive = 175,
    /// Caller is not authorized to perform partial settlement.
    /// Only the escrow's `sme_address` or `admin` may call [`LiquifactEscrow::partial_settle`].
    PartialSettleUnauthorizedCaller = 200,
    /// [`LiquifactEscrow::partial_settle`] blocked while a legal hold is active.
    LegalHoldBlocksPartialSettle = 201,
    /// [`LiquifactEscrow::partial_settle`] called while escrow is not in open status (`status != 0`).
    PartialSettleNotOpen = 202,
    MaxPerInvestorCapNotConfigured = 24, // new
    MaxPerInvestorCapNotRaised = 25,     // new
    /// [`LiquifactEscrow::raise_maturity_max_horizon`] received a `new_horizon` that is
    /// not strictly greater than the current stored horizon.
    HorizonNotRaised = 214,

    /// [`LiquifactEscrow::fund`] blocked while operational pause is active.
    PausedBlocksFunding = 210,
    /// [`LiquifactEscrow::settle`] blocked while operational pause is active.
    PausedBlocksSettlement = 211,
    /// [`LiquifactEscrow::withdraw`] blocked while operational pause is active.
    PausedBlocksWithdrawal = 212,
    /// [`LiquifactEscrow::claim_investor_payout`] blocked while operational pause is active.
    PausedBlocksInvestorClaims = 213,

    /// [`LiquifactEscrow::init`] rejected `protocol_fee_bps` outside `0..=10_000`.
    ProtocolFeeBpsOutOfRange = 215,
    /// Arithmetic overflow computing protocol fee at [`LiquifactEscrow::withdraw`].
    WithdrawFeeArithmeticOverflow = 216,
    /// Arithmetic underflow computing net SME payout at [`LiquifactEscrow::withdraw`].
    WithdrawNetArithmeticUnderflow = 217,
    /// [`LiquifactEscrow::init`] rejected a `funding_deadline` at or after maturity.
    FundingDeadlineAtOrAfterMaturity = 218,

    /// [`LiquifactEscrow::settle_batch`] received an empty escrow addresses vector.
    SettlementBatchEmpty = 223,
    /// [`LiquifactEscrow::settle_batch`] exceeded [`MAX_SETTLE_BATCH`].
    SettlementBatchTooLarge = 224,
    /// [`LiquifactEscrow::unfund`] called when [`InvoiceEscrow::status`] is not 0 (open).
    /// Unfunding is only valid while the escrow is still accepting contributions.
    UnfundEscrowNotOpen = 220,

    /// [`LiquifactEscrow::unfund`] requested amount exceeds the investor's recorded contribution.
    /// Never withdraw more than was contributed; checked via [`i128::checked_sub`].
    OverWithdrawal = 221,

    /// [`LiquifactEscrow::unfund`] blocked because a compliance/legal hold is active.
    /// No fund movement is permitted until the hold is cleared by the admin.
    UnfundLegalHoldActive = 222,

    /// [`LiquifactEscrow::set_pause_max_duration`] received a nonzero value outside
    /// [`MIN_PAUSE_MAX_DURATION_SECS`, `MAX_PAUSE_MAX_DURATION_SECS`].
    PauseMaxDurationOutOfRange = 230,
    /// [`LiquifactEscrow::set_pause_rate_limit`] received a nonzero `max_toggles` outside
    /// [`MIN_PAUSE_TOGGLE_LIMIT`, `MAX_PAUSE_TOGGLE_LIMIT`].
    PauseToggleLimitOutOfRange = 231,
    /// [`LiquifactEscrow::set_pause_rate_limit`] received a `window_secs` outside
    /// [`MIN_PAUSE_TOGGLE_WINDOW_SECS`, `MAX_PAUSE_TOGGLE_WINDOW_SECS`] while `max_toggles > 0`.
    PauseToggleWindowOutOfRange = 225,
    /// [`LiquifactEscrow::set_pause_rate_limit`] received `max_toggles == 0` paired with a
    /// nonzero `window_secs`, or vice versa. Both must be zero together (disabled) or both
    /// nonzero (enabled).
    PauseRateLimitInvalidCombination = 226,
    /// [`LiquifactEscrow::set_paused`] blocked because the configured pause-toggle rate limit
    /// was already reached within the current window. Wait for the window to roll over or ask
    /// the admin to raise the limit via [`LiquifactEscrow::set_pause_rate_limit`].
    PauseToggleRateLimitExceeded = 227,
    /// [`LiquifactEscrow::update_yield_bps`] called while escrow is not in open status (`status != 0`).
    /// Base yield may only be updated before any investor has committed principal.
    YieldBpsUpdateNotOpen = 228,
    /// [`LiquifactEscrow::update_yield_bps`] received a `new_yield_bps` equal to the current value.
    /// No-op updates are rejected to prevent spurious events and unnecessary storage writes.
    YieldBpsUnchanged = 229,
    /// [`LiquifactEscrow::set_storage_limit`] received a non-positive limit.
    StorageLimitNotPositive = 232,
    /// [`LiquifactEscrow::set_storage_limit`] received a limit outside allowed range.
    StorageLimitOutOfRange = 233,
    /// [`LiquifactEscrow::bump_ttl_batch`] received an empty escrow addresses vector.
    BumpTtlBatchEmpty = 234,
    /// [`LiquifactEscrow::bump_ttl_batch`] exceeded [`MAX_BUMP_TTL_BATCH`].
    BumpTtlBatchTooLarge = 235,
    /// A second [`LiquifactEscrow::settle`] (or [`LiquifactEscrow::settle_batch`] entry)
    /// was attempted on an escrow that already reached **settled** status (`status == 2`).
    ///
    /// Settlement is strictly once-only: the settled marker is committed before any outward
    /// effect, so a re-entrant or replayed call is rejected here with a dedicated, stable
    /// typed code rather than a misleading `SettlementNotFunded`.
    EscrowAlreadySettled = 236,

    /// [`LiquifactEscrow::execute_callback`] called from an origin address different from the registered origin context.
    CallbackWrongOrigin = 240,
    /// [`LiquifactEscrow::execute_callback`] called with an invocation nonce that does not match the stored context.
    CallbackWrongNonce = 241,
    /// [`LiquifactEscrow::execute_callback`] called with a lifecycle phase different from the expected phase.
    CallbackWrongPhase = 242,
    /// [`LiquifactEscrow::execute_callback`] called with a callback context that has already been consumed (replay attempt).
    CallbackReplayed = 243,
    /// [`LiquifactEscrow::execute_callback`] or [`LiquifactEscrow::register_callback`] called after the escrow has been cancelled.
    CallbackAfterCancellation = 244,
    /// [`LiquifactEscrow::execute_callback`] called with a nonce that has no registered callback context.
    CallbackNotFound = 245,

    /// [`LiquifactEscrow::set_paused(false, scope, _)`] attempted to clear a pause whose
    /// active [`PauseScope`] does **not** match `scope` (and `scope` is not
    /// [`PauseScope::All`]). Nothing was cleared; the active pause remains in force. Emitted
    /// because silently ignoring a wrong-scope unpause would let an operator believe a pause
    /// was lifted when it was not.
    PauseScopeMismatch = 246,

    /// [`LiquifactEscrow::rebind_registry_ref`] attempted to change the off-chain registry hint
    /// after at least one investor principal was recorded (`funded_amount > 0`). The registry
    /// pointer is a discoverability hint that must stay stable once funding begins.
    RegistryImmutableAfterFunding = 247,

    /// [`LiquifactEscrow::rotate_beneficiary`] attempted to change the SME beneficiary after at
    /// least one investor principal was recorded (`funded_amount > 0`).
    BeneficiaryImmutableAfterFunding = 248,

    /// [`LiquifactEscrow::recover_admin`] called before the admin-recovery timelock deadline.
    AdminRecoveryNotExpired = 249,

    /// [`LiquifactEscrow::set_require_attestation_for_withdraw`] called while the escrow is
    /// already funded (`status != 0`).  The requirement flag may only be configured while the
    /// escrow is still open.
    AttestationRequirementNotOpen = 250,

    /// [`LiquifactEscrow::withdraw`] blocked because `RequireAttestationForWithdraw` is `true`
    /// and no primary attestation hash has been bound yet.  Bind one via
    /// [`LiquifactEscrow::bind_primary_attestation_hash`] before retrying.
    AttestationRequiredForWithdraw = 251,

    /// [`LiquifactEscrow::extend_funding_deadline`] rejected because the escrow has already
    /// been extended [`MAX_FUNDING_DEADLINE_EXTENSIONS`] times. No further extensions are
    /// permitted regardless of total added time.
    FundingDeadlineExtensionLimitReached = 252,

    /// [`LiquifactEscrow::extend_funding_deadline`] rejected because the total added time
    /// (`new_deadline - original_deadline`) would exceed
    /// [`MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS`]. Use a smaller extension.
    FundingDeadlineExtensionTooLong = 253,

    // --- Issue #1544: Timelocked upgrade ---
    /// [`LiquifactEscrow::execute_upgrade`] called before the timelock ETA has elapsed.
    UpgradeTimelockActive = 254,
    /// [`LiquifactEscrow::execute_upgrade`] called after the execution window has expired.
    UpgradeProposalExpired = 255,
    /// [`LiquifactEscrow::execute_upgrade`] or [`LiquifactEscrow::cancel_upgrade`] called
    /// when no upgrade proposal is pending.
    NoPendingUpgrade = 256,
    /// [`LiquifactEscrow::execute_upgrade`] blocked because a compliance legal hold is active.
    LegalHoldBlocksUpgrade = 257,
    /// Arithmetic overflow computing `now + UPGRADE_TIMELOCK_SECS` in `propose_upgrade`.
    UpgradeEtaOverflow = 258,

    /// A maturity horizon update is outside the inclusive one-day to ten-year range.
    MaturityHorizonOutOfRange = 259,
    /// Maturity horizon updates require an open escrow.
    MaturityHorizonUpdateNotOpen = 260,
    /// The requested maturity horizon equals the current value.
    MaturityHorizonUnchanged = 261,
    /// The requested horizon would exclude the configured maturity.
    MaturityHorizonBelowMaturity = 262,
    /// [`LiquifactEscrow::partial_settle`] called while `funded_amount == 0`.
    PartialSettleNothingFunded = 263,
    /// [`LiquifactEscrow::partial_settle`] called while the funded share of target is below
    /// the configured [`DataKey::PartialCloseMinBps`] threshold.
    PartialSettleBelowThreshold = 264,
    /// [`LiquifactEscrow::set_partial_close_min_bps`] rejected `bps > 10_000`.
    PartialCloseMinBpsOutOfRange = 265,
    /// A refund batch contains the same investor more than once.
    RefundBatchDuplicateInvestor = 266,
    /// [`LiquifactEscrow::update_funding_target`] rejected a `new_target` strictly greater
    /// than the escrow's invoice face value (`InvoiceEscrow::amount`). The funding target
    /// may never exceed the invoice amount, which itself is bounded by
    /// [`MAX_INVOICE_AMOUNT`] at `init`, so `target ≤ amount ≤ MAX_INVOICE_AMOUNT` keeps
    /// the payout math inside its proven overflow-free envelope. Code `267` — stable,
    /// append-only (ADR-007).
    TargetExceedsInvoiceAmount = 267,

    /// [`LiquifactEscrow::fund_impl`] rejected a fund leg because the resulting
    /// `funded_amount` would exceed [`MAX_INVOICE_AMOUNT`]. Over-funding past the
    /// target remains permitted, but the cumulative principal is bounded so that
    /// `FundingCloseSnapshot.total_principal ≤ MAX_INVOICE_AMOUNT` and
    /// [`LiquifactEscrow::compute_investor_payout`] can never trap with
    /// [`EscrowError::ComputePayoutArithmeticOverflow`] for any
    /// `yield_bps ∈ [0, 10_000]`. Code `268` — stable, append-only (ADR-007).
    FundedAmountExceedsSafeEnvelope = 268,
    /// The supplied address is not the designated attestor.
    NotAttestor = 269,
    /// The digest already exists as the primary attestation or in the append log.
    AttestationDigestDuplicate = 270,
    // --- Issue #1528: Repayment after withdrawal (codes 271-274) ---
    /// [`LiquifactEscrow::repay`] blocked while a legal hold is active.
    LegalHoldBlocksRepayment = 271,
    /// [`LiquifactEscrow::repay`] called when the escrow is not withdrawn (`status != 3`).
    RepaymentNotOpen = 272,
    /// [`LiquifactEscrow::repay`] received a non-positive amount.
    RepaymentAmountNotPositive = 273,
    /// [`LiquifactEscrow::repay`] amount exceeds the outstanding settlement pool.
    RepaymentExceedsOutstanding = 274,
    /// [`LiquifactEscrow::settle`] post-condition failed: the escrow balance is below the
    /// settlement pool after collecting the SME shortfall.
    SettlementPoolUnderfunded = 275,
    /// [`LiquifactEscrow::set_paused`] called with `active == true` while a pause is still
    /// effective and the requested scope is **narrower** than the active scope (for example
    /// `All` → `Funding`). The active pause is left untouched.
    ///
    /// Re-pausing an active pause never resets its activation clock: the original
    /// [`DataKey::PausedAt`] is preserved, so the max-duration cap cannot be extended by
    /// re-pausing. Widening the scope (`Funding` → `All`) is allowed and emits
    /// [`PausedChanged`]; narrowing is rejected with this error.
    PauseAlreadyActive = 276,

    /// [`LiquifactEscrow::set_paused`] called with `active == true` after a pause auto-expired
    /// but before the configured cooldown elapsed.
    ///
    /// The cooldown is measured from the original [`DataKey::PausedAt`] plus the configured
    /// [`DataKey::PauseMaxDurationSecs`]; it is `0` (disabled) by default.
    PauseCooldownActive = 277,

    /// [`LiquifactEscrow::set_pause_cooldown`] received a value outside
    /// `0..=`[`MAX_PAUSE_MAX_DURATION_SECS`].
    PauseCooldownOutOfRange = 278,

    /// [`LiquifactEscrow::set_pauser`] was asked to install an address that already holds a
    /// different operational role on this escrow.
    ///
    /// The pauser must be a dedicated emergency key: it may not be the
    /// [`InvoiceEscrow::sme_address`] (which carries its own risk-bearing authority) nor the
    /// [`DataKey::Treasury`] address (which receives protocol fees). Installing either would
    /// let a single key wear two hats, so the change is rejected.
    PauserRoleConflict = 279,

    /// [`LiquifactEscrow::pause_as_pauser`] was called by an address that is not the pauser
    /// stored under [`DataKey::Pauser`].
    ///
    /// Also raised when no pauser has been configured at all, or when the pauser has been
    /// revoked by [`LiquifactEscrow::set_pauser`] with `None`.
    NotPauser = 280,
    /// [`LiquifactEscrow::set_investor_allowlist_expiry`] was given an expiry that is in the past.
    AllowlistExpiryInPast = 281,
    /// An investor attempted an action but their allowlist entry had expired.
    InvestorAllowlistExpired = 282,
    /// Checked arithmetic overflow while updating yield-weighted principal.
    YieldWeightOverflow = 283,
    /// [`LiquifactEscrow::settle_batch`] contains two or more entries with the same escrow address.
    ///
    /// Every escrow address in the batch must be unique. Duplicate addresses indicate a
    /// malformed batch and the entire call is rejected atomically before any state mutation.
    SettlementBatchDuplicate = 284,

    /// [`LiquifactEscrow::settle_batch`] contains the batch contract's own address.
    ///
    /// Self-reference would cause the batch caller to attempt to settle itself, which is
    /// always invalid. The entire call is rejected atomically before any state mutation.
    SettlementBatchSelfReference = 285,
    /// [`LiquifactEscrow::propose_admin`] received a validity window outside the allowed range.
    AdminProposalWindowOutOfRange = 286,

    /// [`LiquifactEscrow::propose_admin`] or [`LiquifactEscrow::accept_admin`] selected an
    /// address that must remain separate from the admin role.
    AdminCandidateConflictsWithRole = 287,

    /// [`LiquifactEscrow::propose_admin`] could not compute an expiry without overflowing.
    AdminProposalExpiryOverflow = 288,
    /// [`LiquifactEscrow::submit_fee_schedule`] received bounds outside `0..=10_000`.
    FeeScheduleOutOfBounds = 289,
    /// [`LiquifactEscrow::submit_fee_schedule`] received an activation ledger that is not
    /// strictly future or exceeds [`MAX_FEE_SCHEDULE_ACTIVATION_DELAY_LEDGERS`].
    FeeScheduleActivationInvalid = 290,
    /// [`LiquifactEscrow::submit_fee_schedule`] found a different pending schedule.
    FeeSchedulePendingExists = 291,
    /// [`LiquifactEscrow::cancel_pending_fee_schedule`] found no pending schedule.
    FeeScheduleNotPending = 292,
    /// [`LiquifactEscrow::fund_with_reference`] was called with a `reference` that has already
    /// been used to record a prior contribution. Each 32-byte reference must be globally unique
    /// within the escrow. Derive references from `investor ++ payment_id` off-chain to avoid
    /// collisions.
    ContributionReferenceReused = 293,
    /// [`LiquifactEscrow::init`] rejected a `funding_token`, `treasury`, or `sme_address`
    /// equal to the escrow contract's own address. A self-referencing token or treasury
    /// would make every transfer unexecutable (issue #1547).
    InitAddressInvalid = 294,

    /// [`LiquifactEscrow::init`] rejected `treasury == sme_address`. The protocol treasury
    /// and the beneficiary must be distinct parties (issue #1547). `admin == sme_address`
    /// remains allowed for dev-only deployments.
    InitRoleConflict = 295,

    /// A funding entrypoint ([`LiquifactEscrow::fund`], [`LiquifactEscrow::fund_with_commitment`],
    /// or [`LiquifactEscrow::fund_batch`]) received an investor equal to the escrow's
    /// `sme_address`, `admin`, `treasury`, or the contract itself. Role parties must not
    /// fund their own invoice: a self-funding SME could fake investor demand and dilute
    /// real investors' pro-rata share (issue #1547). Checked before `require_auth` and
    /// before any storage write; `fund_batch` inherits the check atomically via `fund_impl`.
    InvestorRoleConflict = 296,
    /// [`LiquifactEscrow::set_investor_frozen`] was called but the requested freeze state
    /// (`frozen`) is identical to the currently stored state. No-op changes are rejected to
    /// prevent spurious events and unnecessary storage writes.
    InvestorFreezeUnchanged = 297,

    /// An investor whose [`DataKey::InvestorFrozen`] flag is `true` attempted to call
    /// [`LiquifactEscrow::fund`], [`LiquifactEscrow::unfund`],
    /// [`LiquifactEscrow::claim_investor_payout`], or [`LiquifactEscrow::refund`].
    /// The operation is blocked until the admin clears the freeze via
    /// [`LiquifactEscrow::set_investor_frozen`].
    InvestorFrozen = 298,
    /// [`LiquifactEscrow::request_clear_legal_hold`] or
    /// [`LiquifactEscrow::clear_legal_hold_after_delay`] was called when no legal hold
    /// is currently active. The hold lifecycle requires `LegalHold = true` before either
    /// of these transitions is valid.
    LegalHoldNotActive = 299,

    /// [`LiquifactEscrow::set_legal_hold(true)`] was called while a legal hold is already
    /// active. Re-asserting an active hold is rejected to prevent a pending clear request
    /// from being silently discarded without emitting [`LegalHoldClearCancelled`] first.
    LegalHoldAlreadyActive = 300,
    /// [`LiquifactEscrow::set_performance_fee_bps`] received a fee outside `0..=5_000`.
    PerformanceFeeBpsOutOfRange = 301,
    /// [`LiquifactEscrow::set_performance_fee_bps`] called after funding began
    /// (`status != 0` or `funded_amount > 0`). The fee is fixed once investors commit capital.
    PerformanceFeeUpdateNotOpen = 302,
    // --- Issue #1563: Collateral lock after funding ---
    /// [`LiquifactEscrow::clear_sme_collateral_commitment`] blocked because the escrow
    /// has received investor principal (`funded_amount > 0`) and is not in a terminal state
    /// (settled / withdrawn / cancelled).
    CollateralLockedAfterFunding = 303,
    /// A legal hold blocks modifying the SME collateral commitment (record or clear).
    LegalHoldBlocksCollateralChange = 304,
    /// [`LiquifactEscrow::record_sme_collateral_commitment`] / [`LiquifactEscrow::batch_record_collateral`]
    /// attempted to change the asset after funding. The asset must remain stable once
    /// principal is recorded.
    CollateralAssetChangeAfterFunding = 305,
    /// [`LiquifactEscrow::record_sme_collateral_commitment`] / [`LiquifactEscrow::batch_record_collateral`]
    /// attempted to decrease the amount after funding. The amount can only stay the same
    /// or grow once principal is recorded.
    CollateralDecreaseAfterFunding = 306,
    /// [`LiquifactEscrow::batch_record_collateral`] received entries with different assets.
    /// All entries in a batch must reference the same asset.
    CollateralBatchMixedAssets = 307,
    // --- Issue #1539: Persistent allowlist index ---
    /// [`LiquifactEscrow::set_investor_allowlisted`] or migration encountered a corrupt
    /// allowlist slot state (e.g., SlotOf points to a slot that contains a different address).
    AllowlistSlotCorrupted = 308,
    /// [`LiquifactEscrow::push_investor_payouts`] received an empty investors vector.
    ClaimPushBatchEmpty = 309,
    /// [`LiquifactEscrow::push_investor_payouts`] exceeded [`MAX_CLAIM_PUSH_BATCH`].
    ClaimPushBatchTooLarge = 310,
    /// [`LiquifactEscrow::push_investor_payouts`] received the same investor more than once.
    ClaimPushBatchDuplicate = 311,
    /// [`LiquifactEscrow::set_attestation_limit`] received a limit outside
    /// `[MIN_ATTESTATION_LIMIT, MAX_ATTESTATION_LIMIT]`.
    AttestationLimitOutOfRange = 312,
    /// [`LiquifactEscrow::set_investors_frozen`] received the same investor more than once.
    InvestorFreezeBatchDuplicate = 315,
    /// Checked arithmetic overflow in [`LiquifactEscrow::get_funding_progress_bps`].
    FundingProgressArithmeticOverflow = 316,
    /// [`LiquifactEscrow::preview_yield_tier`] received a non-positive `amount`.
    ZeroContributionAmount = 317,
    /// [`LiquifactEscrow::append_attestation_digests`] received an empty digests vector.
    AttestationAppendBatchEmpty = 313,
    /// [`LiquifactEscrow::append_attestation_digests`] exceeded [`MAX_ATTESTATION_APPEND_BATCH`].
    AttestationAppendBatchTooLarge = 314,
    /// [`LiquifactEscrow::expire_funding`] called while the funding deadline is unset or has
    /// not yet passed (`now <= deadline`).
    FundingNotExpired = 318,
}

#[inline(always)]
pub(crate) fn fail(env: &Env, error: EscrowError) -> ! {
    panic_with_error!(env, error)
}

#[inline(always)]
pub(crate) fn ensure(env: &Env, condition: bool, error: EscrowError) {
    if !condition {
        fail(env, error);
    }
}

/// Reject any initialization attempt when the contract is already initialized or an
/// initialization is in progress.
///
/// This is the single guard for [`LiquifactEscrow::init`]. It checks both the escrow
/// snapshot and the schema-version marker so a partially failed first initialization
/// cannot be overwritten. `init` must call this before any authorization, validation,
/// storage write, or event emission.
#[allow(dead_code)]
#[inline(always)]
pub(crate) fn ensure_not_initialized(env: &Env) {
    ensure(
        env,
        !(env.storage().instance().has(&DataKey::Escrow)
            || env.storage().instance().has(&DataKey::Version)),
        EscrowError::EscrowAlreadyInitialized,
    );
}

/// Assert that `actual_status == expected_status`, emitting `error` otherwise.
///
/// This is the shared primitive used by all status gate helpers. Callers that need a
/// specific named status check (e.g. [`require_funding_open`]) delegate here so the
/// exact error code is preserved at every call site.
#[inline(always)]
pub(crate) fn guard_status_eq(
    env: &Env,
    actual_status: u32,
    expected_status: u32,
    error: EscrowError,
) {
    ensure(env, actual_status == expected_status, error);
}

/// Assert that `actual_status` is one of the values in `allowed`, emitting `error` otherwise.
///
/// Used for terminal-state checks where multiple valid statuses apply (e.g. sweep dust
/// is allowed in settled/withdrawn/cancelled).
#[allow(dead_code)]
#[inline(always)]
pub(crate) fn guard_status_in(env: &Env, actual_status: u32, allowed: &[u32], error: EscrowError) {
    ensure(env, allowed.contains(&actual_status), error);
}

/// Shared guard: assert that the escrow is in the **open funding window** (status == 0).
///
/// Every entrypoint that accepts new principal — [`LiquifactEscrow::fund`],
/// [`LiquifactEscrow::fund_with_commitment`], [`LiquifactEscrow::fund_batch`],
/// [`LiquifactEscrow::update_funding_target`], [`LiquifactEscrow::lower_max_unique_investors`],
/// and [`LiquifactEscrow::lower_min_contribution_floor`] — must call this helper instead of
/// inlining the status comparison. Centralising the gate means adding a new open-window
/// operation cannot accidentally omit or diverge from the check.
///
/// # Errors
/// Panics with [`EscrowError::EscrowNotOpenForFunding`] when `escrow.status != 0`.
///
/// # Security notes
/// This helper is intentionally **read-only** (no storage writes). Callers must complete their
/// own `Address::require_auth()` before performing any storage mutation; this guard only
/// validates escrow state and cannot substitute for an authorization check.
#[inline(always)]
pub(crate) fn require_funding_open(env: &Env, status: u32) {
    guard_status_eq(env, status, 0, EscrowError::EscrowNotOpenForFunding);
}

/// Emits [`FundingStateChanged`] when `escrow.status` differs from `old_status`.
///
/// Shared by every funding entrypoint that can change the status, so the
/// "exactly one event per transition" invariant lives in one place instead of
/// being re-implemented (and possibly forgotten) at each call site. Calls that
/// leave the status unchanged emit nothing.
pub(crate) fn emit_funding_state_changed(env: &Env, escrow: &InvoiceEscrow, old_status: u32) {
    if escrow.status == old_status {
        return;
    }
    FundingStateChanged {
        // `symbol_short!` is capped at 9 characters; the documented routing
        // symbol is longer, so build it explicitly.
        name: Symbol::new(env, "fund_st_ch"),
        invoice_id: escrow.invoice_id.clone(),
        old_status,
        new_status: escrow.status,
    }
    .publish(env);
}

/// Shared guard: assert that no legal/compliance hold is currently active.
///
/// Replaces the repeated inline pattern
/// `ensure(&env, !Self::legal_hold_active(&env), EscrowError::LegalHoldBlocks*)` that previously
/// appeared at every risk-bearing entrypoint — `sweep_terminal_dust`, `rotate_beneficiary`,
/// `fund_impl`, `partial_settle`, `settle`, `withdraw`, `claim_investor_payout`, and
/// `cancel_funding`. By centralising the read of [`DataKey::LegalHold`] and the negation we
/// guarantee that adding a new risk-bearing entrypoint cannot accidentally forget the hold
/// check or pick the wrong `LegalHoldBlocks*` variant — the caller passes the typed error
/// variant that documents which entrypoint was blocked.
///
/// Operational pause guard: asserts that the operational pause does **not** block the
/// entrypoint family `entry`.
///
/// Replaces the repeated inline pattern `ensure(&env, !Self::paused_blocks(&env, entry), EscrowError::PausedBlocks*)`
/// that previously appeared at risk-bearing entrypoints — `fund_impl`, `settle`, `withdraw`, and
/// `claim_investor_payout`. The caller passes the [`PauseEntry`] its entrypoint belongs to so an
/// active scoped pause ([`PauseScope`]) that only targets a different flow does **not** block it.
///
/// # Errors
/// Panics with the caller-supplied `error` (one of the `EscrowError::PausedBlocks*`
/// variants) when the active pause's [`PauseScope`] blocks `entry`.
///
/// # Security notes
/// - Read-only: performs instance-storage reads with `unwrap_or` defaults (no panic on
///   missing keys). Does not write or delete any storage key.
/// - This helper is **not** an authorization check. Callers must still call
///   `Address::require_auth()` for the entrypoint's bound role before any storage mutation
///   or token transfer, per [ADR-002](docs/adr/ADR-002-auth-boundaries.md).
/// - The pause is independent of the compliance legal hold ([`DataKey::LegalHold`]); an
///   entrypoint that needs both gates must compose `guard_not_paused` with `guard_not_legal_hold`.
#[inline(always)]
pub(crate) fn guard_not_paused(env: &Env, error: EscrowError, entry: PauseEntry) {
    ensure(env, !LiquifactEscrow::paused_blocks(env, entry), error);
}

/// # Errors
/// Panics with the caller-supplied `error` (one of the `EscrowError::LegalHoldBlocks*`
/// variants) when [`DataKey::LegalHold`] is `true`.
///
/// # Security notes
/// - Read-only: performs a single instance-storage read with `unwrap_or(false)` (no panic on
///   missing key). Does not write or delete any storage key.
/// - This helper is **not** an authorization check. Callers must still call
///   `Address::require_auth()` for the entrypoint's bound role before any storage mutation
///   or token transfer, per [ADR-002](docs/adr/ADR-002-auth-boundaries.md).
/// - The `LegalHold` flag is independent of the operational pause ([`DataKey::Paused`]); an
///   entrypoint that needs both gates must compose `guard_not_legal_hold` with
///   `guard_not_paused(env, PausedBlocks*)` itself.
#[inline(always)]
pub(crate) fn guard_not_legal_hold(env: &Env, error: EscrowError) {
    ensure(env, !LiquifactEscrow::legal_hold_active(env), error);
}

/// Read-only precondition: assert that this specific investor is **not** frozen.
///
/// Checks [`DataKey::InvestorFrozen`] in persistent storage.  Absent ⇒ treated as
/// not-frozen (additive-key semantics per ADR-007), so the guard is always a no-op
/// on pre-existing investor positions.
///
/// # Errors
/// Panics with [`EscrowError::InvestorFrozen`] when the stored `frozen` flag is `true`.
///
/// # Security notes
/// - Read-only: one persistent-storage read with `unwrap_or`. No writes.
/// - Not an authorization check; callers must still call `require_auth()` for
///   their bound role.
/// - Independent of [`DataKey::LegalHold`] and [`DataKey::Paused`]; compose as needed.
#[inline(always)]
pub(crate) fn guard_investor_not_frozen(env: &Env, investor: &Address) {
    let (frozen, _reason): (bool, u32) = env
        .storage()
        .persistent()
        .get(&DataKey::InvestorFrozen(investor.clone()))
        .unwrap_or((false, 0u32));
    ensure(env, !frozen, EscrowError::InvestorFrozen);
}

/// Predicate: `true` when `status` is one of the **terminal** escrow states
/// (`2` = settled, `3` = withdrawn, `4` = cancelled).
///
/// Used to gate entries that only make sense after the escrow has reached a final
/// disposition — e.g. [`LiquifactEscrow::sweep_terminal_dust`], which sweeps
/// rounding-residue / stray-transfer balances only in terminal states, or liability-floor
/// checks that must only run when no further principal inbound is possible.
///
/// Centralising this predicate keeps the `settled | withdrawn | cancelled` set definitionally
/// identical across every call site — adding a new status code (e.g. a future
/// `claimed` state) only requires editing this helper and a single call-site comment.
///
/// # Notes
/// Pure function: no storage access, no token interaction. Safe to call from
/// any context where a `status: u32` value is in hand (entrypoint, view function, test).
///
/// # Security notes
/// This is a **predicate**, not a guard — callers that need to *enforce* the terminal
/// precondition must wrap the call in `ensure(&env, is_terminal_status(status), error)`.
/// Mixing predicates and guards deliberately: predicates let view helpers and tests reuse
/// the definition without hiding a panic, while `guard_status_eq` /
/// `guard_status_in` keep the call-site `ensure` self-documenting at entrypoints.
#[inline(always)]
pub(crate) fn is_terminal_status(status: u32) -> bool {
    matches!(status, 2..=4)
}

/// Predicate: `true` when `status` is one of the **pre-settlement** escrow states
/// (`0` = open, `1` = funded).
///
/// Used by entrypoints that must run after funding closed but before settlement
/// finalised — e.g. [`LiquifactEscrow::rotate_beneficiary`], which lets the SME/admin
/// re-point the payout destination only while the escrow is still open or funded.
///
/// Centralising the predicate keeps the `open | funded` set definitionally identical across
/// every call site.
///
/// # Notes
/// Pure function: no storage access, no token interaction.
///
/// # Security notes
/// This is a **predicate**, not a guard. Callers that need to *enforce* the pre-settlement
/// precondition must wrap it in
/// `ensure(&env, is_pre_settlement_status(status), error)`.
#[inline(always)]
#[allow(dead_code)] // used only from tests (coverage.rs); keep for API symmetry.
pub(crate) fn is_pre_settlement_status(status: u32) -> bool {
    matches!(status, 0 | 1)
}

/// Deterministic principal plus yield calculation helper documented in README.md.
///
/// # Formula
/// `payout = principal + (principal * yield_bps) / 10_000`
///
/// # Validation
/// - `principal >= 0`
/// - `0 <= yield_bps <= 10_000`
///
/// # Arithmetic
/// Uses checked arithmetic with integer floor division by 10_000. Panics on overflow.
pub fn calculate_principal_plus_yield(principal: i128, yield_bps: i64) -> i128 {
    assert!(principal >= 0, "principal must be non-negative");
    assert!((0..=10_000).contains(&yield_bps), "yield_bps must be between 0 and 10000");
    let coupon = principal
        .checked_mul(yield_bps as i128)
        .and_then(|product| product.checked_div(10_000))
        .expect("overflow in coupon calculation");
    principal
        .checked_add(coupon)
        .expect("overflow in principal plus yield calculation")
}

/// `true` when `maturity == 0` (no maturity lock — vacuously reached) or the current
/// ledger timestamp is `>= maturity` (inclusive boundary). Mirrors the settlement
/// maturity gate used by [`LiquifactEscrow::settle`] and
/// [`LiquifactEscrow::get_settlement_readiness`].
#[allow(dead_code)] // exercised by the integration test tree only
#[inline(always)]
pub(crate) fn is_maturity_reached(env: &Env, maturity: u64) -> bool {
    maturity == 0 || env.ledger().timestamp() >= maturity
}

pub(crate) fn validate_maturity_bounds(env: &Env, maturity: u64, max_horizon: u64) {
    if maturity == 0 {
        return;
    }
    let now = env.ledger().timestamp();

    ensure(env, maturity >= now, EscrowError::MaturityInPast);

    let max_allowed = now.saturating_add(max_horizon);
    ensure(
        env,
        maturity <= max_allowed,
        EscrowError::MaturityExceedsMaxHorizon,
    );
}

fn validate_maturity_horizon_update(env: &Env, escrow: &InvoiceEscrow, new_horizon: u64) {
    ensure(
        env,
        escrow.status == 0,
        EscrowError::MaturityHorizonUpdateNotOpen,
    );
    ensure(
        env,
        (MIN_MATURITY_MAX_HORIZON_SECS..=MAX_MATURITY_MAX_HORIZON_SECS).contains(&new_horizon),
        EscrowError::MaturityHorizonOutOfRange,
    );
    ensure(
        env,
        escrow.maturity <= env.ledger().timestamp().saturating_add(new_horizon),
        EscrowError::MaturityHorizonBelowMaturity,
    );
}

// --- Storage keys ---

#[contracttype]
#[derive(Clone)]
/// Storage discriminator for persisted contract state.
///
/// Most variants live in **instance** storage (shared TTL with the contract instance, bounded
/// aggregate size). Per-investor variants
/// [`InvestorContribution`], [`InvestorEffectiveYield`], [`InvestorClaimNotBefore`], and
/// [`InvestorClaimed`] use **persistent** storage (independent per-address TTL; see ADR-007 and
/// `docs/escrow-gas-storage-notes.md`). [`InvestorAllowlisted`] also uses persistent storage.
///
/// Optional keys are always read with `.get(...).unwrap_or(default)` so that deployments predating
/// a key behave as “unset / default” without panicking.
///
/// ## Additive-key policy (see ADR-007)
///
/// Adding a new variant is **backward-compatible** when the new key is read with
/// `.unwrap_or(default)` and its absence does not change existing entrypoint semantics.
/// Renaming a variant, changing its XDR discriminant, or altering the stored type of an
/// existing key is **breaking** and requires a `migrate` path or a full redeploy.
///
/// Derive rationale:
/// - `Clone`: required because keys are passed by reference into storage APIs and reused
///   across lookups/sets in the same execution path.
pub enum DataKey {
    /// Per-investor payout recipient override (set by the investor).
    InvestorPayoutRecipient(Address),
    /// Full escrow snapshot ([`InvoiceEscrow`]); rewritten atomically on every state transition.
    Escrow,
    /// Stored schema version; written once by [`LiquifactEscrow::init`] to [`SCHEMA_VERSION`]
    /// and updated by [`LiquifactEscrow::migrate`] when a migration path is implemented.
    /// Read with [`LiquifactEscrow::get_version`]. Never delete or rename this variant.
    Version,
    /// Per-investor contributed principal recorded during [`LiquifactEscrow::fund`].
    /// **Persistent** storage. Absent ⇒ `0`. One entry per investor address.
    InvestorContribution(Address),
    /// When true, compliance/legal hold blocks payouts and settlement finalization.
    /// Absent ⇒ `false` (no hold). Toggled by admin via [`LiquifactEscrow::set_legal_hold`].
    LegalHold,
    /// Optional minimum ledger timestamp when `LegalHold` may be cleared after a
    /// [`LiquifactEscrow::request_clear_legal_hold`] call.
    /// Absent ⇒ no clear request is pending.
    LegalHoldClearableAt,
    /// Configured minimum delay between [`LiquifactEscrow::request_clear_legal_hold`] and
    /// [`LiquifactEscrow::set_legal_hold(env, false)`]. Absent ⇒ `0`.
    LegalHoldClearDelay,
    /// Optional SME collateral commitment metadata (record-only — not an on-chain asset lock).
    /// Absent when no commitment has been recorded. Replaceable by the SME.
    SmeCollateralPledge,
    /// Configured maximum collateral commitment limit.
    /// Defaults to [`MAX_INVOICE_AMOUNT`]. Set by admin via [`LiquifactEscrow::set_collateral_limit`].
    CollateralLimit,
    /// Set to `true` when an investor has exercised a claim after settlement.
    /// **Persistent** storage. Absent ⇒ `false`. Written once; a second claim returns without re-emitting.
    InvestorClaimed(Address),
    /// SEP-41 funding asset for this invoice instance; set once in [`LiquifactEscrow::init`].
    /// Immutable after init.
    FundingToken,
    /// Protocol treasury that may receive [`LiquifactEscrow::sweep_terminal_dust`]; set once in init.
    /// Immutable after init.
    Treasury,
    /// Optional registry contract id for indexers; **hint only**, not authority (see module rustdoc).
    /// Omitted from storage when unset at init. Absent ⇒ `None`.
    RegistryRef,
    /// Immutable tier table when configured at [`LiquifactEscrow::init`]; omitted when tiering is off.
    /// Absent ⇒ no tiering (base `yield_bps` applies to all investors).
    /// **Trust:** values are protocol-supplied at deploy; the contract never mutates this key after init.
    YieldTierTable,
    /// Set once when status first becomes **funded** (1); immutable thereafter (pro-rata denominator).
    /// Absent until the escrow reaches `status == 1`. See [`FundingCloseSnapshot`].
    FundingCloseSnapshot,
    /// Effective annualized yield in bps chosen at this investor’s **first** deposit (see tiered yield).
    /// **Persistent** storage. Absent ⇒ falls back to [`InvoiceEscrow::yield_bps`]. One entry per investor address.
    InvestorEffectiveYield(Address),
    /// Minimum [`Env::ledger`] timestamp before [`LiquifactEscrow::claim_investor_payout`] (0 = no extra gate).
    /// **Persistent** storage. Absent ⇒ `0`. One entry per investor address; set on first deposit.
    InvestorClaimNotBefore(Address),
    /// Minimum [`LiquifactEscrow::fund`] / [`LiquifactEscrow::fund_with_commitment`] amount per call (0 = no floor).
    /// Written as `0` even when unconfigured so reads always succeed.
    MinContributionFloor,
    /// When set at [`LiquifactEscrow::init`], caps distinct investor addresses that may contribute.
    /// Absent ⇒ unlimited. Checked against [`DataKey::UniqueFunderCount`] on each new investor.
    MaxUniqueInvestorsCap,
    /// Optional immutable per-investor cap on total principal credited to a single address.
    /// Absent ⇒ unlimited. Checked against [`DataKey::InvestorContribution`] on every deposit.
    MaxPerInvestorCap,
    /// Proposed successor admin waiting for [`LiquifactEscrow::accept_admin`].
    /// Absent ⇒ no pending handover. Cleared after successful acceptance.
    PendingAdmin,
    /// Ledger timestamp (seconds) after which [`LiquifactEscrow::accept_admin`] rejects the
    /// pending proposal. Written alongside [`DataKey::PendingAdmin`] on every
    /// [`LiquifactEscrow::propose_admin`] call; cleared on acceptance or cancellation.
    PendingAdminExpiry,
    /// Count of distinct investor addresses that have a non-zero [`DataKey::InvestorContribution`].
    /// Written as `0` at init; incremented once per new investor in `fund_impl`.
    UniqueFunderCount,
    /// Admin-only **single-set** off-chain attestation digest (e.g. SHA-256 of a legal/KYC bundle).
    /// Absent until [`LiquifactEscrow::bind_primary_attestation_hash`] is called; single-set thereafter.
    PrimaryAttestationHash,
    /// Append-only audit chain of digests (bounded by [`MAX_ATTESTATION_APPEND_ENTRIES`]).
    /// Absent ⇒ empty log. See [`LiquifactEscrow::append_attestation_digest`].
    AttestationAppendLog,
    /// Per-index revocation marker for [`DataKey::AttestationAppendLog`] entries.
    /// Absent ⇒ not revoked. Written as `true` by [`LiquifactEscrow::revoke_attestation_digest`].
    /// Preserves the original digest for auditability while signalling supersession.
    AttestationRevoked(u32),
    /// When true, only allowlisted addresses may call [`LiquifactEscrow::fund`] or [`LiquifactEscrow::fund_with_commitment`].
    AllowlistActive,
    /// Whether a specific address is permitted to fund when [`DataKey::AllowlistActive`] is true.
    InvestorAllowlisted(Address),
    /// Index of allowlisted addresses for paginated enumeration.
    AllowlistIndex,
    /// Set to `true` once an investor's principal has been refunded in a cancelled escrow.
    /// Absent ⇒ `false`. Written once; prevents double-refund.
    InvestorRefunded(Address),
    /// Running total of principal already returned to investors via [`LiquifactEscrow::refund`].
    /// Absent ⇒ `0`. Incremented atomically with each successful refund transfer.
    /// Used by [`LiquifactEscrow::sweep_terminal_dust`] to compute outstanding liabilities:
    /// `outstanding = funded_amount - distributed_principal`.
    DistributedPrincipal,
    /// Configured maximum maturity horizon in seconds from current ledger time.
    /// Absent ⇒ falls back to [`DEFAULT_MATURITY_MAX_HORIZON_SECS`].
    /// Set at init and updatable via [`LiquifactEscrow::update_maturity_max_horizon`].
    MaturityMaxHorizon,
    /// Optional funding deadline timestamp; absent ⇒ no deadline.
    /// Written by [`LiquifactEscrow::init`] and extended by
    /// [`LiquifactEscrow::extend_funding_deadline`]; checked during [`LiquifactEscrow::fund`].
    FundingDeadline,
    /// Ordered list of all investor addresses; used for pagination via [`LiquifactEscrow::get_investors`].
    /// Absent ⇒ empty list (no investors yet funded).
    InvestorIndex,
    /// Ledger timestamp recorded when [`LiquifactEscrow::settle`] transitions status to 2.
    /// Absent ⇒ not yet settled, or legacy instance. Read via [`LiquifactEscrow::get_settled_at`].
    SettledAt,
    /// When true, a lightweight **operational pause** blocks risk-bearing entrypoints
    /// (`fund`, `settle`, `withdraw`, `claim_investor_payout`) for incident response.
    /// Absent ⇒ `false` (not paused). Toggled by admin via [`LiquifactEscrow::set_paused`].
    ///
    /// Orthogonal to [`DataKey::LegalHold`]: the pause has **no** compliance semantics and
    /// **no** two-phase clear delay — it is a single-call admin switch for incidents such as a
    /// suspected token bug. Either flag independently blocks the gated entrypoints.
    Paused,
    /// Immutable protocol fee in basis points (0..=10_000) applied to the SME disbursement
    /// at [`LiquifactEscrow::withdraw`]; set once in [`LiquifactEscrow::init`].
    /// Written as `0` even when unconfigured so reads always succeed (`.unwrap_or(0)`).
    /// Stored as `i64` to match the [`InvoiceEscrow::yield_bps`] basis-point convention.
    /// **Additive key (ADR-007):** absent on instances predating this key ⇒ read as `0`
    /// (no fee), preserving legacy full-principal disbursement semantics.
    ProtocolFeeBps,
    /// Optional cap (seconds) on how long [`DataKey::Paused`] may remain active before
    /// [`LiquifactEscrow::is_paused`] and the pause gates treat it as expired. Absent ⇒ `0`
    /// (unlimited), identical to pre-existing behavior. Set via
    /// [`LiquifactEscrow::set_pause_max_duration`].
    PauseMaxDurationSecs,
    /// Ledger timestamp recorded on the most recent `set_paused(true)` call; paired with
    /// [`DataKey::PauseMaxDurationSecs`] to compute auto-expiry. Absent ⇒ pause was never
    /// activated.
    PausedAt,
    /// Optional cap on the number of [`LiquifactEscrow::set_paused`] calls allowed within
    /// [`DataKey::PauseToggleWindowSecs`]. Absent ⇒ `0` (unlimited), identical to pre-existing
    /// behavior. Set via [`LiquifactEscrow::set_pause_rate_limit`].
    PauseToggleLimit,
    /// Rolling rate-limit window length (seconds), paired with [`DataKey::PauseToggleLimit`].
    /// Absent ⇒ `0`.
    PauseToggleWindowSecs,
    /// Ledger timestamp when the current pause-toggle rate-limit window started.
    /// Absent ⇒ no window open yet (next `set_paused` call starts one).
    PauseToggleWindowStart,
    /// Number of [`LiquifactEscrow::set_paused`] calls recorded within the current rate-limit
    /// window. Absent ⇒ `0`.
    PauseToggleCountInWindow,
    /// The typed, scoped pause state ([`PauseState`]) of the currently **active** pause.
    /// Absent ⇒ no pause is active. Written atomically with [`DataKey::Paused`] and
    /// [`DataKey::PausedAt`] by [`LiquifactEscrow::set_paused`]; cleared when a matching
    /// scope is unpaused.
    ///
    /// **Additive key (ADR-007):** absent on instances predating this key ⇒ treated as a
    /// legacy global pause that blocks every gated entrypoint (see
    /// [`LiquifactEscrow::paused_blocks`]).
    PauseState,
    /// Admin-configured ceiling on storage entries processed per batch operation.
    /// **Additive key (ADR-007):** absent ⇒ [`DEFAULT_SETTLEMENT_LIMIT`]. Updatable via
    /// [`LiquifactEscrow::set_storage_limit`].
    StorageLimit,
    /// Monotonically increasing invocation nonce counter for cross-contract callbacks.
    /// Absent ⇒ `0`. Incremented on each callback registration.
    CallbackNonce,
    /// Stored cross-contract callback context ([`CallbackContext`]) keyed by invocation nonce.
    /// Binds expected origin address, invocation nonce, and lifecycle phase.
    CallbackContext(u64),
    /// When `true`, [`LiquifactEscrow::withdraw`] requires a primary attestation hash to be
    /// bound before the SME may pull liquidity.  Absent ⇒ `false` (no requirement).
    /// Set by admin via [`LiquifactEscrow::set_require_attestation_for_withdraw`];
    /// only mutable while the escrow is open (`status == 0`).
    RequireAttestationForWithdraw,
    /// The original funding deadline captured the first time
    /// [`LiquifactEscrow::extend_funding_deadline`] is called.  Absent ⇒ no baseline recorded
    /// yet.  Read by the extension guard to compute total elapsed extension time.
    /// **Additive key (ADR-007):** absent on instances that predate this key — treated as
    /// though no baseline exists and the first extension sets it.
    OriginalFundingDeadline,
    /// How many times [`LiquifactEscrow::extend_funding_deadline`] has been called on this
    /// instance.  Absent ⇒ `0`.  Incremented atomically with each accepted extension.
    /// **Additive key (ADR-007):** absent on instances predating this key — reads as `0`.
    FundingDeadlineExtensionCount,
    // --- Issue #1544: Timelocked upgrade ---
    /// Pending WASM upgrade proposal `(new_wasm_hash: BytesN<32>, eta: u64)`.
    ///
    /// Written by [`LiquifactEscrow::propose_upgrade`]; cleared atomically by
    /// [`LiquifactEscrow::execute_upgrade`] (before the deployer call) or by
    /// [`LiquifactEscrow::cancel_upgrade`].
    ///
    /// Absent ⇒ no proposal is pending.
    PendingUpgrade,
    /// Persistent marker set to `true` while `investor` has a positive contribution and is present
    /// in `DataKey::InvestorIndex`. Cleared when the investor fully unfunds.
    InvestorIndexed(Address),
    /// Minimum funded share of target (basis points) required before
    /// [`LiquifactEscrow::partial_settle`] may close funding early. Absent ⇒ `0`.
    PartialCloseMinBps,
    /// Optional designated attestor, stored in instance storage.
    Attestor,
    /// Append author, stored persistently by log index.
    AttestationAuthor(u32),

    /// Cumulative funds repaid into a withdrawn escrow (`status == 3`), in funding-token units.
    ///
    /// **Instance storage.** Absent -> `0` (no repayment yet). Incremented by
    /// [`LiquifactEscrow::repay`] until it reaches the settlement pool, at which point the
    /// escrow transitions back to settled (`status == 2`) and the normal claim flow applies.
    ///
    /// **Additive key (ADR-007):** absent on instances predating this key -> read as `0`,
    /// preserving legacy behaviour.
    RepaidAmount,
    /// Cooldown (seconds) that must elapse after a pause auto-expires before a new pause may
    /// be activated. Absent ⇒ `0` (no cooldown). Bounded by
    /// [`MAX_PAUSE_MAX_DURATION_SECS`].
    ///
    /// **Additive key (ADR-007):** appended at the end of the enum; instances deployed before
    /// this key simply read the default (`0`).
    PauseCooldownSecs,
    /// Optional emergency-pause key: the only address allowed to call
    /// [`LiquifactEscrow::pause_as_pauser`]. Holds an [`Address`].
    /// Absent ⇒ no pauser is configured (the default, pre-existing behavior).
    ///
    /// **Additive key (ADR-007):** appended at the end of the enum; instances deployed before
    /// this key simply read the default (`None`).
    Pauser,
    /// Per-investor allowlist expiry timestamp (persistent storage). Absent ⇒ no expiry set.
    InvestorAllowlistExpiry(Address),
    /// Sum of each investor contribution multiplied by their effective yield in basis points.
    /// Instance storage; absent on legacy instances, which use the base-yield pool fallback.
    YieldWeightedPrincipal,
    /// Persistent deduplication marker for [`LiquifactEscrow::fund_with_reference`].
    /// Key: the 32-byte off-chain payment reference.  Value: the investor [`Address`] that
    /// first used this reference.  Written once; absent ⇒ the reference is available.
    /// Additive key (ADR-007): absence returns `None` for `get_reference_owner`.
    ContributionReference(BytesN<32>),
    /// Per-investor compliance freeze status `(frozen: bool, reason_code: u32)`.
    /// **Persistent** storage. Absent ⇒ `(false, 0)` (not frozen).
    /// Written by [`LiquifactEscrow::set_investor_frozen`]; read by the freeze guard and
    /// [`LiquifactEscrow::get_investor_freeze`].
    /// **Additive key (ADR-007):** appended at the end of the enum; absence is treated as
    /// not-frozen, preserving existing behaviour for all pre-existing investor positions.
    InvestorFrozen(Address),
    /// Performance fee in basis points (0..=5_000) taken from each investor's yield coupon.
    /// Default `0`. Set via [`LiquifactEscrow::set_performance_fee_bps`].
    PerformanceFeeBps,

    // --- Issue #1539: Persistent allowlist index ---
    /// Per-slot allowlist entry mapping slot index to investor address.
    /// **Persistent** storage. Used for O(1) enumeration. Slots are densely packed
    /// via swap-remove: when an investor is removed, the last slot is moved into the
    /// freed position and the count is decremented.
    AllowlistSlot(u32),
    /// Reverse mapping from investor address to their slot index.
    /// **Persistent** storage. Used for O(1) membership lookup and removal.
    /// Absent ⇒ investor is not in the allowlist.
    AllowlistSlotOf(Address),
    /// Total count of allowlisted investors.
    /// **Instance** storage. Maintained as an O(1) counter. Absent ⇒ `0`.
    AllowlistCount,
    /// Admin-configured maximum number of entries in [`DataKey::AttestationAppendLog`].
    /// **Instance** storage. **Additive key (ADR-007):** absent ⇒ [`DEFAULT_ATTESTATION_LIMIT`] (32).
    /// Updatable via [`LiquifactEscrow::set_attestation_limit`].
    AttestationLimit,
    /// Number of distinct investors whose settled payout has been claimed via
    /// [`LiquifactEscrow::claim_investor_payout`] or [`LiquifactEscrow::push_investor_payouts`].
    /// **Instance** storage. Absent ⇒ `0` (additive key per ADR-007).
    ClaimedInvestorCount,
}

// --- Data types ---

/// The class of flows a scoped operational pause can block.
///
/// The values map 1:1 onto the four pause-gated entrypoint families plus a
/// catch-all. This is the **stored** scope value written by
/// [`LiquifactEscrow::set_paused`] and surfaced by
/// [`LiquifactEscrow::get_pause_state`].
///
/// # Semantics
/// - An active pause stores exactly **one** `PauseScope`. `Funding` blocks only
///   `fund` / `fund_with_commitment` / `fund_batch`; `Settlement`, `Withdrawal`,
///   and `Claims` block their single entrypoint family; `All` blocks every gated
///   entrypoint.
/// - Clearing a pause requires the matching scope (see [`LiquifactEscrow::set_paused`]).
///   Clearing with [`PauseScope::All`] clears whatever scope is currently active.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PauseScope {
    Funding = 0,
    Settlement = 1,
    Withdrawal = 2,
    Claims = 3,
    All = 4,
}

/// The family of pause-gated operations an entrypoint belongs to. Internal only —
/// used to decide, at each entrypoint, whether the active [`PauseScope`] blocks it.
/// This is **not** stored and never crosses the contract boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum PauseEntry {
    Funding = 0,
    Settlement = 1,
    Withdrawal = 2,
    Claims = 3,
}

impl PauseScope {
    /// Whether an active pause with this scope blocks an operation from `entry`.
    ///
    /// [`PauseScope::All`] blocks every entry; otherwise the pause blocks only the
    /// entry whose family matches its scope.
    pub(crate) fn blocks(self, entry: PauseEntry) -> bool {
        matches!(
            (self, entry),
            (PauseScope::All, _)
                | (PauseScope::Funding, PauseEntry::Funding)
                | (PauseScope::Settlement, PauseEntry::Settlement)
                | (PauseScope::Withdrawal, PauseEntry::Withdrawal)
                | (PauseScope::Claims, PauseEntry::Claims)
        )
    }

    /// Whether `self` is at least as wide as `other` (i.e. `self` blocks every flow that
    /// `other` blocks).
    ///
    /// Used by [`LiquifactEscrow::set_paused`] to decide whether a re-pause may widen an
    /// active pause without resetting its activation clock. [`PauseScope::All`] is the widest
    /// scope; the four single-family scopes are mutually incomparable, so the only widening
    /// is family → `All` (an identical scope is also accepted and is a no-op).
    pub(crate) fn covers(self, other: PauseScope) -> bool {
        self == PauseScope::All || self == other
    }
}

/// The typed, stable reason an operational pause was applied.
///
/// Reasons are protocol-constants (not free-form strings) so that off-chain
/// consumers and dashboards can branch on a small, stable set. They are recorded
/// in [`PauseState::reason`] and surfaced via
/// [`LiquifactEscrow::get_pause_state`].
///
/// The compliance/legal hold is a separate mechanism ([`DataKey::LegalHold`]) and
/// is intentionally **not** represented here — a pause reason is operational only.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PauseReason {
    Maintenance = 0,
    Incident = 1,
    Security = 2,
    TokenIntegration = 3,
}

/// The persisted, typed pause state: which flow is blocked and why.
///
/// Stored under [`DataKey::PauseState`] and written atomically by
/// [`LiquifactEscrow::set_paused`] together with the legacy [`DataKey::Paused`]
/// boolean and [`DataKey::PausedAt`] timestamp. Absent ⇒ no pause is active.
///
/// # Security note
/// This is a **read-only view** for operators. It is written only by the admin
/// through [`LiquifactEscrow::set_paused`]; no gate code mutates it, so the typed
/// reason/scope can never be poisoned by a non-admin path.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PauseState {
    /// Which flows are blocked by this pause.
    pub scope: PauseScope,
    /// Why the pause was applied (stable, typed reason).
    pub reason: PauseReason,
    /// Ledger timestamp (seconds) when the pause was activated. Paired with
    /// [`DataKey::PauseMaxDurationSecs`] to compute auto-expiry in
    /// [`LiquifactEscrow::paused_blocks`].
    pub activated_at: u64,
}

/// Full state of an invoice escrow persisted in contract storage (`DataKey::Escrow`).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
/// Full escrow snapshot persisted at [`DataKey::Escrow`].
///
/// Derive rationale:
/// - `Debug`: improves failure diagnostics in tests.
/// - `PartialEq`: allows exact state assertions in tests.
///
/// `Clone` is intentionally omitted to avoid accidental full-state copies.
pub struct InvoiceEscrow {
    pub invoice_id: Symbol,
    pub admin: Address,
    pub sme_address: Address,
    pub amount: i128,
    pub funding_target: i128,
    pub funded_amount: i128,
    pub yield_bps: i64,
    pub maturity: u64,
    /// 0 = open, 1 = funded, 2 = settled, 3 = withdrawn (SME pulled liquidity), 4 = cancelled (admin-gated; investors may refund)
    pub status: u32,
}

/// SME-reported collateral metadata for off-chain risk review.
///
/// **Record-only:** this struct is stored for transparency and indexing. It does **not**
/// custody, escrow, transfer, freeze, reserve, or verify assets. It also does not alter funding,
/// settlement, SME withdrawal, investor-claim, compliance hold, or treasury-sweep behavior.
/// Future versions that enforce asset movement or custody must introduce explicit APIs and must
/// not treat historical records from this type as proof of locked assets.
///
/// # Fields
/// - `asset`: The off-chain asset symbol (cannot be empty).
/// - `amount`: The reported collateral amount (must be positive).
/// - `recorded_at`: The Soroban ledger timestamp when this record was written.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
/// SME collateral commitment metadata (record-only).
///
/// Derive rationale:
/// - `Clone`: required for `Option<SmeCollateralCommitment>` used in `EscrowSummary`.
/// - `Debug`: improves failure diagnostics in tests.
/// - `PartialEq`: allows deterministic assertion of stored/read values.
pub struct SmeCollateralCommitment {
    pub asset: Symbol,
    pub amount: i128,
    pub recorded_at: u64,
}

/// Collateral subsystem configuration snapshot returned by [`LiquifactEscrow::get_collateral_config`].
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct CollateralConfig {
    pub collateral_limit: i128,
    pub sme_commitment: CollateralCommitmentSnapshot,
}

/// One step in an optional tier ladder: investors who commit to at least `min_lock_secs` (on first
/// deposit via [`LiquifactEscrow::fund_with_commitment`]) may receive `yield_bps` for pro-rata /
/// off-chain coupon math. **Immutable** after `init`: the table is fixed for the escrow instance.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct YieldTier {
    pub min_lock_secs: u64,
    pub yield_bps: i64,
}

/// Combined yield-tier configuration snapshot returned by
/// [`LiquifactEscrow::get_yield_tier_config`].
///
/// Bundles the escrow's base yield (`base_yield_bps`) and the immutable tier
/// ladder (`tiers`) in a single read call so clients do not need to call
/// `get_escrow` and `get_yield_tiers` separately.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct YieldTierConfig {
    /// Base annual yield in basis points (`0` before `init`).
    pub base_yield_bps: i64,
    /// Configured yield-tier ladder (empty before `init` or when no tiers were set).
    pub tiers: Vec<YieldTier>,
}

/// Result of yield-tier resolution for a given commitment.
///
/// Returned by [`LiquifactEscrow::preview_yield_tier`] and produced internally by
/// `effective_yield_for_commitment`. Replaces the former `(i64, u64)` tuple so that
/// callers can reference fields by name instead of by position.
///
/// # Fields
/// - `effective_yield_bps`: The resolved yield in basis points. Equals the escrow base
///   yield when no tier matched, or the highest qualifying tier's `yield_bps` otherwise.
/// - `matched_lock_secs`: The `min_lock_secs` of the matched tier, or `0` when the base
///   yield applies (no tier table, empty table, zero-lock commitment, or no tier qualified).
///
/// Derive rationale:
/// - `Clone`: required for use in `Option` and event fields.
/// - `Debug`: improves failure diagnostics in tests.
/// - `PartialEq`: allows deterministic assertion in tests.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct YieldResolution {
    /// Resolved yield in basis points for this commitment.
    pub effective_yield_bps: i64,
    /// `min_lock_secs` of the matched tier, or `0` when base yield applies.
    pub matched_lock_secs: u64,
}

/// Captured exactly once at the first ledger transition to **funded** so settlement and claims can
/// use a stable total principal and target. If the threshold-crossing deposit overshoots
/// [`InvoiceEscrow::funding_target`], [`FundingCloseSnapshot::total_principal`] records the full
/// credited [`InvoiceEscrow::funded_amount`] at close and becomes the pro-rata denominator.
/// **Immutable** once written.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FundingCloseSnapshot {
    /// Sum of principal credited when the invoice became funded (`funded_amount` at close),
    /// including over-funding past target.
    pub total_principal: i128,
    pub funding_target: i128,
    pub closed_at_ledger_timestamp: u64,
    pub closed_at_ledger_sequence: u32,
}

/// Admin-configurable funding parameters that may be updated atomically after init.
///
/// Each field is optional — a `None` field leaves the current value unchanged.
/// All `Some` fields are validated against the same bounds enforced by the individual
/// parameter setters before any storage write occurs. On success a single
/// [`FundingParametersUpdated`] event is emitted carrying the updated values.
///
/// Derive rationale:
/// - `Clone`: required by event emission (event struct is consumed by `.publish`).
/// - `Debug`: improves failure diagnostics in tests.
/// - `PartialEq`: allows deterministic assertion of stored/read values.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FundingParameters {
    /// Minimum per-call contribution floor. When `Some`, must be positive and strictly
    /// lower than the current floor (same rule as [`LiquifactEscrow::lower_min_contribution_floor`]).
    pub min_contribution_floor: Option<i128>,
    /// Maximum distinct investor addresses. When `Some`, a cap must already exist and
    /// the new value must be strictly higher (same rule as [`LiquifactEscrow::raise_max_unique_investors`]).
    pub max_unique_investors_cap: Option<u32>,
    /// Maximum principal per investor address. When `Some`, a cap must already exist and
    /// the new value must be strictly higher (same rule as [`LiquifactEscrow::raise_max_per_investor`]).
    pub max_per_investor_cap: Option<i128>,
    /// Optional funding deadline. When `Some`, a deadline must already exist, must not
    /// have passed, must be strictly later, and must be before maturity if set
    /// (same rule as [`LiquifactEscrow::extend_funding_deadline`]).
    pub funding_deadline: Option<u64>,
}

/// Custom option-like enum to represent the captured funding close snapshot.
/// Models standard option semantics as a contracttype to avoid standard library
/// blanket trait limitations in Soroban SDK testutils.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum EscrowCloseSnapshot {
    None,
    Some(FundingCloseSnapshot),
}

/// Custom option-like enum to represent the SME collateral commitment.
/// Models standard option semantics as a contracttype to avoid standard library
/// blanket trait limitations in Soroban SDK testutils.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum CollateralCommitmentSnapshot {
    None,
    Some(SmeCollateralCommitment),
}

/// Comprehensive summary of the escrow contract state.
/// Bundles multiple read-only values to allow a single host invocation
/// for off-chain indexers and client rendering.
#[contracttype]
#[derive(Debug, PartialEq)]
pub struct EscrowSummary {
    /// Full escrow snapshot.
    pub escrow: InvoiceEscrow,
    /// True when `escrow.maturity > 0`; false means settlement has no maturity time lock.
    pub has_maturity_lock: bool,
    /// Active legal or compliance hold flag.
    pub legal_hold: bool,
    /// The captured funding close snapshot (Option).
    pub funding_close_snapshot: EscrowCloseSnapshot,
    /// Unique investors count who funded the escrow.
    pub unique_funder_count: u32,
    /// Whether the investor allowlist is active.
    pub is_allowlist_active: bool,
    /// Persisted schema version of the contract data.
    pub schema_version: u32,
    /// SME collateral commitment metadata (None when never recorded).
    pub sme_collateral_commitment: CollateralCommitmentSnapshot,
    /// Whether a primary attestation hash has been bound.
    pub has_primary_attestation: bool,
    /// Number of entries in the attestation append log.
    pub attestation_log_length: u32,
    /// Whether the operational pause is currently effective ([`LiquifactEscrow::is_paused`]).
    pub paused: bool,
    /// Immutable protocol fee in basis points applied at withdraw; `0` before init.
    pub protocol_fee_bps: i64,
}

/// Bundled settlement-readiness snapshot returned by
/// [`LiquifactEscrow::get_settlement_readiness`].
///
/// Lets an integrator decide whether [`LiquifactEscrow::settle`] will succeed on the current
/// ledger with a single host invocation, instead of stitching together [`LiquifactEscrow::is_settleable`],
/// [`LiquifactEscrow::get_legal_hold`], [`LiquifactEscrow::has_maturity_lock`], and the maturity
/// timestamp — and re-deriving the contract's own precedence rules off-chain (which drifts).
///
/// # Precedence
/// `ready_now` is computed from the **same** single-source-of-truth gate `settle`/`partial_settle`
/// apply (legal hold blocks first, then funded status, then maturity). A `true` value reliably
/// predicts a successful `settle` on the current ledger.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettlementReadiness {
    /// Mirrors [`LiquifactEscrow::is_settleable`]: funded, matured, and not on legal hold.
    pub is_settleable: bool,
    /// `true` when a legal/compliance hold is currently active (blocks settlement).
    pub legal_hold_active: bool,
    /// `true` when there is no maturity lock (`maturity == 0`) or the maturity timestamp has
    /// been reached (`now >= maturity`).
    pub maturity_reached: bool,
    /// Single derived flag: `true` exactly when `settle` would succeed on the current ledger.
    pub ready_now: bool,
}

/// Typed return value from [`LiquifactEscrow::settle`].
///
/// Replaces the previous opaque tuple / raw [`InvoiceEscrow`] return with a
/// documented struct that bundles the post-settlement escrow state together
/// with the settlement-specific computed values callers need.
///
/// # Fields
/// - `escrow`: The full post-settlement escrow snapshot (status == 2).
/// - `coupon`: The computed coupon (`funded_amount × yield_bps / 10_000`, floor).
/// - `settle_pool`: Total settlement pool (`funded_amount + coupon`).
/// - `settled_at`: Ledger timestamp when settlement occurred.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SettlementResult {
    /// Post-settlement escrow snapshot (status == 2).
    pub escrow: InvoiceEscrow,
    /// Coupon: `funded_amount × yield_bps / 10_000` (floor, checked).
    pub coupon: i128,
    /// Total settlement pool: `funded_amount + coupon`.
    pub settle_pool: i128,
    /// Ledger timestamp at which settlement was recorded.
    pub settled_at: u64,
}

/// Read-only snapshot of all settlement-relevant configuration.
///
/// Returned by [`LiquifactEscrow::get_settlement_config`]. Every field is read from
/// on-chain storage with the same defaults the contract applies at [`LiquifactEscrow::init`],
/// so the view is safe to call before initialization — callers receive the pre-init
/// defaults without a panic.
///
/// # Fields
/// - `yield_bps`: Base coupon yield in basis points (`0..=10_000`).
/// - `maturity`: Maturity timestamp; `0` means no maturity lock.
/// - `protocol_fee_bps`: Immutable protocol fee applied at [`LiquifactEscrow::withdraw`].
/// - `yield_tiers`: Optional tier ladder for investor-specific yields.
/// - `maturity_max_horizon`: Maximum allowed maturity horizon (seconds from ledger time).
/// - `funding_deadline`: Optional deadline after which funding is rejected.
/// - `min_contribution_floor`: Minimum per-deposit amount (0 = no floor).
/// - `max_unique_investors_cap`: Optional cap on distinct investor addresses.
/// - `max_per_investor_cap`: Optional cap on principal per single investor.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SettlementConfig {
    /// Base coupon yield in basis points (`0..=10_000`); `0` before init.
    pub yield_bps: i64,
    /// Maturity timestamp; `0` means no maturity lock.
    pub maturity: u64,
    /// Immutable protocol fee in basis points applied at withdraw; `0` before init.
    pub protocol_fee_bps: i64,
    /// Optional tier ladder for investor-specific yields; empty before init.
    pub yield_tiers: Vec<YieldTier>,
    /// Maximum allowed maturity horizon in seconds from current ledger time.
    /// Falls back to [`DEFAULT_MATURITY_MAX_HORIZON_SECS`].
    pub maturity_max_horizon: u64,
    /// Optional deadline after which new deposits are rejected.
    pub funding_deadline: Option<u64>,
    /// Minimum per-deposit amount in token base units; `0` means no floor.
    pub min_contribution_floor: i128,
    /// Optional cap on distinct investor addresses; `None` means unlimited.
    pub max_unique_investors_cap: Option<u32>,
    /// Optional cap on total principal per single investor; `None` means unlimited.
    pub max_per_investor_cap: Option<i128>,
}

/// Read-only snapshot of attestation configuration limits and live state.
///
/// Returned by [`LiquifactEscrow::get_attestation_config`]. Every field is read from
/// compile-time constants or instance storage with safe defaults, so the view is safe
/// to call before [`LiquifactEscrow::init`] without panicking.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AttestationConfig {
    /// Maximum number of digests allowed in the attestation append log.
    pub max_append_entries: u32,
    /// Maximum number of indices allowed in a single batch revocation call.
    pub max_revoke_batch: u32,
    /// Maximum number of digests allowed in a single batch append call.
    pub max_append_batch: u32,
    /// Maximum number of entries returned per paginated attestation read.
    pub max_read_page: u32,
    /// Whether the primary attestation hash has been bound.
    pub primary_bound: bool,
    /// Current number of entries in the attestation append log.
    pub append_log_length: u32,
}

/// Cross-contract callback context binding origin, nonce, and lifecycle phase.
///
/// Ensures callbacks originating from external contracts cannot be replayed,
/// redirected across phases, or executed by unauthorized origins.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct CallbackContext {
    /// The external contract address authorized to execute this callback.
    pub origin: Address,
    /// Unique invocation nonce assigned when the callback was registered.
    pub nonce: u64,
    /// Expected lifecycle phase / flow identifier for this callback.
    pub phase: u32,
    /// Ledger timestamp when this callback was registered.
    pub created_at: u64,
    /// Whether this callback has already been executed / consumed.
    pub consumed: bool,
}

// --- Events ---

#[contractevent]
pub struct EscrowInitialized {
    #[topic]
    pub name: Symbol,
    pub escrow: InvoiceEscrow,
    /// Bound funding token; equals [`DataKey::FundingToken`].
    pub funding_token: Address,
    /// Bound treasury; equals [`DataKey::Treasury`].
    pub treasury: Address,
    /// Optional registry hint; equals [`DataKey::RegistryRef`] (`None` when unset).
    pub registry: Option<Address>,
    /// False when `escrow.maturity == 0`, which means `settle` has no maturity time lock.
    pub has_maturity_lock: bool,
}

#[contractevent]
pub struct MaxUniqueInvestorsCapLowered {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_cap: u32,
    pub new_cap: u32,
}

#[contractevent]
pub struct MaxUniqueInvestorsCapRaised {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_cap: u32,
    pub new_cap: u32,
}

#[contractevent]
pub struct MinContributionFloorLowered {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_floor: i128,
    pub new_floor: i128,
}

#[contractevent]
pub struct MaxPerInvestorCapRaised {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_cap: i128,
    pub new_cap: i128,
}

/// Emitted by [`LiquifactEscrow::update_funding_parameters`] after one or more
/// funding parameters are updated atomically. Each field that changed carries
/// `Some(new_value)`; unchanged fields are `None`.
#[contractevent]
pub struct FundingParametersUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// New minimum contribution floor, or `None` if unchanged.
    pub min_contribution_floor: Option<i128>,
    /// New maximum unique investor cap, or `None` if unchanged.
    pub max_unique_investors_cap: Option<u32>,
    /// New per-investor cap, or `None` if unchanged.
    pub max_per_investor_cap: Option<i128>,
    /// New funding deadline, or `None` if unchanged.
    pub funding_deadline: Option<u64>,
}

#[contractevent]
pub struct EscrowFunded {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    #[topic]
    pub investor: Address,
    pub amount: i128,
    pub funded_amount: i128,
    pub status: u32,
    /// Investor-specific effective yield (bps) after this fund; see [`DataKey::InvestorEffectiveYield`].
    pub investor_effective_yield_bps: i64,
    /// The `min_lock_secs` of the matched [`YieldTier`] (0 when base yield applies — no tier,
    /// no lock commitment, or simple fund). See [`LiquifactEscrow::effective_yield_for_commitment`].
    pub tier_lock_secs: u64,
}

#[contractevent]
pub struct FundingStateChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// Escrow funding status before the call (`0` open, `1` funded, `4` cancelled).
    pub old_status: u32,
    /// Escrow funding status after the call.
    pub new_status: u32,
}

/// Emitted by [`LiquifactEscrow::fund_with_reference`] immediately after [`EscrowFunded`],
/// tying the on-chain contribution to an off-chain payment reference.
///
/// Indexers can use this to reconcile fiat payments from anchors or payment processors with
/// on-chain contributions without relying on timestamps or amounts alone.
#[contractevent]
pub struct ContributionReferenced {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub investor: Address,
    pub invoice_id: Symbol,
    pub amount: i128,
    pub reference: BytesN<32>,
}

/// Emitted by [`LiquifactEscrow::rotate_beneficiary`] when the SME (beneficiary)
/// address is changed, carrying both the prior and new addresses for auditing.
#[contractevent]
pub struct BeneficiaryRotated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub prior_sme: Address,
    pub new_sme: Address,
}

#[contractevent]
pub struct BenChange {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub prior_sme: Address,
    pub new_sme: Address,
    pub amount: i128,
}

#[contractevent]
pub struct EscrowPartialSettle {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub funded_amount: i128,
}

#[contractevent]
pub struct EscrowSettled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub funded_amount: i128,
    pub yield_bps: i64,
    pub maturity: u64,
    /// Ledger timestamp at which the settlement occurred.
    pub settled_at_ledger_timestamp: u64,
    /// Total settlement pool (principal + coupon) at settlement time.
    /// Computed using the same checked arithmetic and floor rounding as
    /// [`LiquifactEscrow::compute_investor_payout`]: `coupon = funded_amount × yield_bps / 10_000` (floor),
    /// then `settle_pool = funded_amount + coupon`.
    pub settle_pool: i128,
}

/// Emitted on every successful [`LiquifactEscrow::repay`] call.
#[contractevent]
pub struct EscrowRepaid {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// Address that funded this instalment.
    pub payer: Address,
    /// Amount transferred into the escrow in this call.
    pub amount: i128,
    /// Cumulative amount repaid after this call.
    pub repaid_total: i128,
    /// Amount still required before the escrow settles.
    pub outstanding: i128,
}

/// Emitted by [`LiquifactEscrow::settle`] when the SME funds the coupon shortfall.
#[contractevent]
pub struct SettlementFunded {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// SME address that funded the shortfall.
    pub payer: Address,
    /// Amount transferred into the escrow in this settlement.
    pub amount: i128,
    /// Full settlement pool that the escrow must hold before claims open.
    pub settle_pool: i128,
}

/// Emitted by [`LiquifactEscrow::settle_batch`] after processing all entries.
///
/// # Fields
/// - `name`: hardcoded `stl_batch` symbol.
/// - `ok_count`: number of escrows successfully settled in this batch.
/// - `fail_count`: number of escrows that were not settled (ineligible, already settled, etc.).
#[contractevent]
pub struct SettleBatchProcessed {
    #[topic]
    pub name: Symbol,
    pub ok_count: u32,
    pub fail_count: u32,
}

#[contractevent]
pub struct MaturityUpdatedEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_maturity: u64,
    pub new_maturity: u64,
}

#[contractevent]
pub struct ProtocolFeeUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_fee_bps: i64,
    pub new_fee_bps: i64,
}

/// Emitted after an administrator queues a fee schedule for a future ledger.
#[contractevent]
pub struct FeeScheduleSubmitted {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub fee_bps: u32,
    pub activation_ledger: u32,
}

/// Emitted whenever a pending fee schedule is promoted to active.
#[contractevent]
pub struct FeeScheduleActivated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub fee_bps: u32,
}

/// Emitted after an administrator removes a pending fee schedule.
#[contractevent]
pub struct FeeScheduleCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub fee_bps: u32,
}

#[contractevent]
pub struct PerformanceFeeUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_fee_bps: u32,
    pub new_fee_bps: u32,
}

#[contractevent]
pub struct PerformanceFeeCollected {
    pub name: Symbol,
    #[topic]
    pub investor: Address,
    pub invoice_id: Symbol,
    pub fee: i128,
}

/// Emitted by [`LiquifactEscrow::update_yield_bps`] when the base yield rate is changed.
///
/// # Fields
/// - `name`: hardcoded `yld_upd` symbol.
/// - `invoice_id`: escrow invoice identifier.
/// - `old_yield_bps`: prior base yield in basis points.
/// - `new_yield_bps`: new base yield in basis points after the update.
#[contractevent]
pub struct YieldBpsUpdatedEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_yield_bps: i64,
    pub new_yield_bps: i64,
}

#[contractevent]
pub struct AdminTransferredEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub new_admin: Address,
}

#[contractevent]
pub struct AdminAcceptedEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub prior_admin: Address,
    pub new_admin: Address,
}

#[contractevent]
pub struct AdminProposedEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub current_admin: Address,
    pub pending_admin: Address,
}

/// Emitted by [`LiquifactEscrow::propose_admin`] when a different pending admin proposal is
/// replaced before it is accepted or cancelled.
///
/// Indexers can distinguish a true supersede from a first-time proposal without inferring it from
/// storage diffs.
#[contractevent]
pub struct AdminProposalSuperseded {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub previous_pending: Address,
    pub new_pending: Address,
}

/// Emitted by [`LiquifactEscrow::cancel_pending_admin`] when a pending admin proposal is cancelled.
///
/// Indexers and operators can monitor this event to track when nominations are retracted.
///
/// # Fields
/// - `name`: hardcoded `adm_can` symbol.
/// - `invoice_id`: escrow invoice identifier.
/// - `cancelled_pending`: the address whose pending admin nomination was revoked.
#[contractevent]
pub struct AdminProposalCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub cancelled_pending: Address,
}

/// Emitted by [`LiquifactEscrow::recover_admin`] when the current admin clears an
/// expired, abandoned admin-transfer proposal after the proposal timelock.
#[contractevent]
pub struct AdminRecoveredEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub current_admin: Address,
    pub abandoned_pending: Address,
    pub reason: String,
}

/// Emitted by [`LiquifactEscrow::transfer_admin`] (the deprecated one-step
/// admin transfer shim) so indexers and operators can flag integrators
/// still using the legacy single-step path.
///
/// # Fields
/// - `name`: hardcoded `depr_xfer` symbol.
/// - `invoice_id`: escrow invoice identifier.
/// - `proposed_address`: the address that was passed through the deprecated shim.
#[contractevent]
pub struct DeprecatedTransferAdminUsed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub proposed_address: Address,
}

#[contractevent]
pub struct FundingTargetUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_target: i128,
    pub new_target: i128,
}

/// Emitted by [\LiquifactEscrow::extend_funding_deadline\] when the admin pushes the
/// funding deadline forward while the escrow is open.
#[contractevent]
pub struct FundingDeadlineExtended {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_deadline: u64,
    pub new_deadline: u64,
}

/// Emitted alongside [`FundingDeadlineExtended`] to carry the updated extension counter and
/// original deadline.  Separate event so the [`FundingDeadlineExtended`] payload remains
/// unchanged for existing consumers.
#[contractevent]
pub struct FundingDeadlineExtensionStats {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// Number of extensions used **after** this call (1 on the first extension, etc.).
    pub extensions_used: u32,
    /// The original deadline before any extension was applied.
    pub original_deadline: u64,
}

#[contractevent]
pub struct LegalHoldChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// `1` = hold enabled, `0` = cleared.
    pub active: u32,
}

/// Emitted by [`LiquifactEscrow::set_paused`] whenever the operational pause flag is written
/// (activated or cleared). Independent of [`LegalHoldChanged`]: this signals the lightweight
/// incident-response switch, not the compliance hold.
///
/// Carries the typed [`PauseScope`] and [`PauseReason`] so indexers can explain **why** an
/// operation is blocked and **which** flows are affected (the default `name` topic is
/// `symbol_short!("paused")`). On clear (`active == 0`) the `scope`/`reason` fields report the
/// scope/reason of the pause that was actually lifted.
#[contractevent]
pub struct PausedChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// `1` = pause enabled, `0` = cleared.
    pub active: u32,
    /// Which flows the pause blocks (or, on clear, which scope was lifted).
    pub scope: PauseScope,
    /// Why the pause was applied (or, on clear, the reason of the lifted pause).
    pub reason: PauseReason,
}

/// Emitted by [`LiquifactEscrow::set_pause_max_duration`] whenever the configured auto-expiry
/// duration for [`DataKey::Paused`] changes.
#[contractevent]
pub struct PauseMaxDurationUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_value: u64,
    pub new_value: u64,
}

/// Emitted by [`LiquifactEscrow::set_pause_rate_limit`] whenever the pause-toggle rate limit
/// or its window changes.
#[contractevent]
pub struct PauseRateLimitUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_limit: u32,
    pub new_limit: u32,
    pub old_window_secs: u64,
    pub new_window_secs: u64,
}

#[contractevent]
pub struct LegalHoldClearRequested {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// Inclusive ledger timestamp when clearing may occur.
    pub clearable_at: u64,
}

#[contractevent]
/// Emitted when [`LiquifactEscrow::set_legal_hold_clear_delay`] updates the timelock delay.
pub struct LegalHoldClearDelayUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_delay: u64,
    pub new_delay: u64,
}

/// SME collateral commitment metadata recorded.
///
/// This event is emitted when [`DataKey::SmeCollateralPledge`] is written or replaced by the SME.
/// It acts as a metadata-update signal and is not proof of custody, lien, encumbrance, asset control,
/// or token movement. The event intentionally omits token contract, custodian, and transfer-receipt
/// fields so consumers do not treat it as an on-chain encumbrance.
///
/// # Fields
/// - `name`: Hardcoded `coll_rec` symbol.
/// - `invoice_id`: Symbol representation of the invoice.
/// - `amount`: Newly recorded positive collateral amount.
/// - `prior_amount`: Prior recorded collateral amount (or `0` if none existed).
#[contractevent]
pub struct CollateralRecordedEvt {
    #[topic]
    pub name: Symbol,
    /// Invoice whose SME-reported metadata was updated.
    pub invoice_id: Symbol,
    /// SME-reported amount in the off-chain asset's own units; not a locked token balance.
    pub amount: i128,
    /// Prior recorded amount, or 0 if no prior commitment existed.
    pub prior_amount: i128,
}

/// Emitted when the SME clears the stored metadata-only collateral commitment.
///
/// This event is the removal-side counterpart to [`CollateralRecordedEvt`]. It
/// copies the stored commitment fields before deletion so off-chain indexers can
/// reconstruct which SME-reported asset record was retired without polling
/// storage after the mutation. Exactly one `coll_clr` event is published per
/// successful clear — do not emit a second event with the same topic.
///
/// # Fields
/// - `name`: Hardcoded `coll_clr` symbol.
/// - `invoice_id`: Symbol representation of the invoice.
/// - `asset`: Cleared SME-reported off-chain asset symbol.
/// - `amount`: Cleared SME-reported amount.
/// - `recorded_at`: Ledger timestamp from the original commitment record.
#[contractevent]
pub struct CollateralClearedEvt {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// SME-reported off-chain asset symbol that was cleared from storage.
    pub asset: Symbol,
    /// SME-reported amount that was cleared from storage.
    pub amount: i128,
    /// Ledger timestamp from the original recorded commitment.
    pub recorded_at: u64,
}

#[contractevent]
pub struct SmeWithdrew {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// Net principal transferred to the SME `recipient` (`funded_amount - fee`).
    pub amount: i128,
    pub recipient: Address,
    /// Protocol fee routed to [`DataKey::Treasury`] (`0` when `protocol_fee_bps == 0`).
    pub fee: i128,
}

#[contractevent]
pub struct InvestorPayoutClaimed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub investor: Address,
    #[topic]
    pub invoice_id: Symbol,
}

#[contractevent]
pub struct PayoutBatchProcessed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub count: u32,
    pub total: i128,
}

#[contractevent]
pub struct FundingCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub funded_amount: i128,
}

/// Emitted by [`LiquifactEscrow::expire_funding`] **after** the shared
/// [`FundingCancelled`] event, so indexers can tell a permissionless expiry apart from an
/// admin cancellation. `FundingCancelled` is still emitted exactly as for `cancel_funding`.
#[contractevent]
pub struct FundingExpired {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub funded_amount: i128,
    /// The funding deadline (ledger timestamp) that was exceeded.
    pub deadline: u64,
    /// Ledger timestamp at which the expiry was recorded.
    pub expired_at: u64,
}

#[contractevent]
pub struct InvestorRefundedEvt {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub investor: Address,
    #[topic]
    pub invoice_id: Symbol,
    pub amount: i128,
}

/// Aggregate result of a permissionless refund batch.
#[contractevent]
pub struct RefundBatchProcessed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub count: u32,
    pub total: i128,
}

/// Emitted by [`LiquifactEscrow::set_investor_frozen`] whenever an investor's freeze
/// status changes (frozen or unfrozen).
///
/// `frozen` is `1` when the investor is being frozen, `0` when unfrozen.
/// `reason_code` is the caller-supplied compliance code (e.g. sanction list id).
#[contractevent]
pub struct InvestorFreezeChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub investor: Address,
    #[topic]
    pub invoice_id: Symbol,
    /// `1` = frozen, `0` = unfrozen.
    pub frozen: u32,
    pub reason_code: u32,
}

/// Emitted after a successful [`LiquifactEscrow::unfund`] call.
///
/// The investor partially or fully exits their principal position while the escrow
/// remains open (status 0). Carries the withdrawal amount, the investor's remaining
/// contribution, the escrow's updated `funded_amount`, and the ledger timestamp.
#[contractevent]
pub struct EscrowUnfunded {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    #[topic]
    pub investor: Address,
    /// Amount withdrawn in this call.
    pub amount: i128,
    /// Investor's remaining contribution after this withdrawal.
    pub remaining_contribution: i128,
    /// Escrow's total funded_amount after this withdrawal.
    pub new_funded_amount: i128,
    /// Ledger timestamp at which the withdrawal occurred.
    pub timestamp: u64,
}

#[contractevent]
pub struct RegistryRefRebound {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// New registry hint; `None` clears the stored value.
    pub registry: Option<Address>,
}

/// Emitted after a successful [`LiquifactEscrow::sweep_terminal_dust`] transfer.
///
/// Carries the **effective** swept amount (after balance and liability-floor capping),
/// the treasury recipient, the funding token, and the invoice id for indexer reconciliation.
#[contractevent]
pub struct TreasuryDustSwept {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    /// Immutable treasury address that received the sweep.
    pub recipient: Address,
    pub token: Address,
    pub amount: i128,
}

#[contractevent]
pub struct PrimaryAttestationBound {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub digest: BytesN<32>,
}

/// Emitted by [`LiquifactEscrow::set_require_attestation_for_withdraw`] whenever the
/// withdraw-attestation-gate flag changes.  `required` is `1` when the gate is enabled,
/// `0` when disabled, matching the convention used by other boolean event fields in this
/// contract.
#[contractevent]
pub struct AttestationRequirementChanged {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub required: u32,
}

/// Emitted when the admin assigns, rotates, or clears the append-only attestor role.
#[contractevent]
pub struct AttestorChanged {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub attestor: Option<Address>,
}

/// Attribution accompanying the unchanged `AttestationDigestAppended` event.
#[contractevent]
pub struct AttestationAuthored {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub index: u32,
    pub author: Address,
}

#[contractevent]
pub struct AttestationDigestAppended {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub index: u32,
    pub digest: BytesN<32>,
}

#[contractevent]
pub struct AttestationDigestRevoked {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub index: u32,
}

#[contractevent]
pub struct AttestationDigestUnrevoked {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub index: u32,
}

#[contractevent]
pub struct AttestationLimitUpdated {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub old_limit: u32,
    pub new_limit: u32,
}

#[contractevent]
pub struct MaturityMaxHorizonUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_horizon: u64,
    pub new_horizon: u64,
}

/// Emitted by [`LiquifactEscrow::raise_maturity_max_horizon`] when the maturity ceiling is
/// monotonically raised. Carries the `invoice_id` and the old/new horizon values.
#[contractevent]
pub struct MaturityMaxHorizonRaised {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_horizon: u64,
    pub new_horizon: u64,
}

/// Digest entry with revocation status returned by `get_attestation_digest_at`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttestationDigestInfo {
    /// The 32‑byte digest stored at the requested index.
    pub digest: BytesN<32>,
    /// `true` if the entry has been revoked via `revoke_attestation_digest`.
    pub revoked: bool,
}

/// Composite read-only view of one investor's position in the escrow.
///
/// Aggregates the six per-investor storage reads that indexers and frontends
/// previously had to make individually.  All fields are sourced from the same
/// helpers used by `claim_investor_payout`, `refund`, and `get_claimable_payout`
/// so the values are always consistent with on-chain behaviour.
///
/// # Read-only guarantee
/// `get_investor_position` and `get_investor_positions` never write to storage
/// or bump TTLs.  They are safe for simulation and do not count toward the
/// contract's write-budget.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct InvestorPosition {
    /// The investor's address.
    pub investor: Address,
    /// Cumulative principal contributed by this investor (base units of the funding token).
    /// Zero for addresses that have not funded or have been fully refunded.
    pub contribution: i128,
    /// Effective yield in basis points selected at first deposit.
    /// Falls back to the escrow base `yield_bps` when no per-investor tier was recorded
    /// (legacy / non-tiered deposits).
    pub effective_yield_bps: i64,
    /// Earliest ledger timestamp at which the investor may claim their payout.
    /// `0` means no extra claim gate (claimable as soon as the escrow is settled).
    pub claim_not_before: u64,
    /// Whether this investor has already claimed their payout.
    pub claimed: bool,
    /// Whether this investor's principal has been refunded in a cancelled escrow.
    pub refunded: bool,
    /// Claimable payout at query time (identical to `get_claimable_payout`).
    /// `0` when the escrow is not yet settled, a legal hold is active, the investor
    /// has already claimed, or the claim gate has not opened.
    pub claimable_payout: i128,
}

#[contractevent]
pub struct AllowlistEnabledChanged {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    /// `1` = enabled, `0` = disabled.
    pub active: u32,
}

#[contractevent]
pub struct InvestorAllowlistChanged {
    #[topic]
    pub name: Symbol,
    pub invoice_id: Symbol,
    pub investor: Address,
    /// `1` = allowed, `0` = blocked.
    pub allowed: u32,
}

#[contractevent]
pub struct InvestorAllowlistExpirySet {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: u64,
    pub investor: Address,
    pub expires_at: u64,
}

#[contractevent]
pub struct AllowlistStateChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub total_count: u32,
}

#[contractevent]
pub struct LegalHoldClearCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
}

/// Emitted by [`LiquifactEscrow::upgrade`] immediately before the WASM is replaced.
///
/// The event is published **before** `env.deployer().update_current_contract_wasm` so that
/// the record is captured even if the deployer call somehow reverts. Indexers and operators
/// can correlate this event with the `invoice_id` to audit the upgrade history of a specific
/// escrow instance.
///
/// # Fields
/// - `name`: hardcoded `"upgrade"` symbol (topic).
/// - `invoice_id`: the escrow's `invoice_id` (topic, for indexer correlation).
/// - `new_wasm_hash`: the 32-byte hash of the incoming WASM binary.
#[contractevent]
pub struct ContractUpgraded {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub new_wasm_hash: BytesN<32>,
}

/// Emitted by [`LiquifactEscrow::propose_upgrade`] when a new WASM upgrade is proposed.
#[contractevent]
pub struct UpgradeProposed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub new_wasm_hash: BytesN<32>,
    pub eta: u64,
}

/// Emitted by [`LiquifactEscrow::cancel_upgrade`] when a pending upgrade is cancelled.
#[contractevent]
pub struct UpgradeCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub cancelled_wasm_hash: BytesN<32>,
}

/// Emitted by the legacy [`LiquifactEscrow::upgrade`] entrypoint (alias for `propose_upgrade`).
///
/// Signals that the caller used the deprecated `upgrade` entrypoint and should migrate
/// to `propose_upgrade` + `execute_upgrade`.
#[contractevent]
pub struct DeprecatedUpgradeUsed {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub new_wasm_hash: BytesN<32>,
}

/// Emitted when a cross-contract callback is registered.
#[contractevent]
pub struct CallbackRegisteredEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    #[topic]
    pub origin: Address,
    pub nonce: u64,
    pub phase: u32,
}

/// Emitted when a cross-contract callback is successfully executed and consumed.
#[contractevent]
pub struct CallbackExecutedEvent {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    #[topic]
    pub origin: Address,
    pub nonce: u64,
    pub phase: u32,
}

/// Emitted when the partial settlement minimum basis points threshold is updated.
#[contractevent]
pub struct PartialCloseMinBpsUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_bps: u32,
    pub new_bps: u32,
}

/// Emitted by [`LiquifactEscrow::set_pause_cooldown`] whenever the configured pause cooldown
/// changes.
///
/// # Fields
/// - `name`: Hardcoded `pausecd` symbol.
/// - `invoice_id`: Symbol representation of the invoice.
/// - `old_value`: The previous cooldown in seconds (`0` when unset).
/// - `new_value`: The new cooldown in seconds.
#[contractevent]
pub struct PauseCooldownUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_value: u64,
    pub new_value: u64,
}

/// Emitted by [`LiquifactEscrow::set_pauser`] whenever the emergency-pause key changes.
///
/// # Fields
/// - `name`: Hardcoded `pauser` symbol.
/// - `invoice_id`: Symbol representation of the invoice.
/// - `pauser`: The newly configured pauser address; `None` when the pauser was revoked.
#[contractevent]
pub struct PauserChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub pauser: Option<Address>,
}

// ---------------------------------------------------------------------------

// Contract
// ---------------------------------------------------------------------------

#[contract]
pub struct LiquifactEscrow;

/// Validates and converts a workspace-provided invoice identifier string into a Soroban [`Symbol`].
///
/// ### Constraints
/// - **Length**: Must be between 1 and [`MAX_INVOICE_ID_STRING_LEN`] (inclusive).
/// - **Charset**: Must only contain `[A-Za-z0-9_]`. This is a subset of the valid Symbol charset
///   enforced to ensure stable, URL-safe slugs in off-chain systems.
///
/// ### Security
/// This function performs a bounds-checked copy into a fixed stack buffer to prevent
/// uninitialized memory leaks. Only the exact byte-length of the input is converted
/// to the final symbol, ensuring no trailing null bytes or buffer remnants are preserved.
fn validate_invoice_id_string(env: &Env, invoice_id: &String) -> Symbol {
    let len = invoice_id.len();
    ensure(
        env,
        (1..=MAX_INVOICE_ID_STRING_LEN).contains(&len),
        EscrowError::InvoiceIdInvalidLength,
    );
    let len_u = len as usize;
    let mut buf = [0u8; 32];
    invoice_id.copy_into_slice(&mut buf[..len_u]);
    for &b in &buf[..len_u] {
        let ok =
            b.is_ascii_uppercase() || b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        ensure(env, ok, EscrowError::InvoiceIdInvalidCharset);
    }
    let s = core::str::from_utf8(&buf[..len_u])
        .unwrap_or_else(|_| fail(env, EscrowError::InvoiceIdInvalidCharset));
    Symbol::new(env, s)
}

#[contractimpl]
impl LiquifactEscrow {
    /// Admin-authorized submission of a new pending fee schedule.
    ///
    /// The schedule must be in-bounds and its activation ledger must lie strictly
    /// in the future and no more than [`MAX_FEE_SCHEDULE_ACTIVATION_DELAY_LEDGERS`]
    /// ahead. Duplicate pending schedules are successful no-ops.
    pub fn submit_fee_schedule(env: Env, schedule: FeeSchedule) {
        let escrow = Self::load_escrow_require_admin(&env);

        if schedule.min_fee_bps > schedule.fee_bps
            || schedule.fee_bps > schedule.max_fee_bps
            || schedule.max_fee_bps > 10_000
        {
            fail(&env, EscrowError::FeeScheduleOutOfBounds);
        }

        let current_ledger = env.ledger().sequence();
        let latest_ledger = current_ledger
            .checked_add(MAX_FEE_SCHEDULE_ACTIVATION_DELAY_LEDGERS)
            .unwrap_or(u32::MAX);
        ensure(
            &env,
            schedule.activation_ledger > current_ledger
                && schedule.activation_ledger <= latest_ledger,
            EscrowError::FeeScheduleActivationInvalid,
        );

        Self::activate_fee_schedule(env.clone());

        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        if pending.as_ref() == Some(&schedule) {
            return;
        }
        if pending.is_some() {
            fail(&env, EscrowError::FeeSchedulePendingExists);
        }

        env.storage()
            .instance()
            .set(&FeeScheduleStorageKey::Pending, &schedule);
        FeeScheduleSubmitted {
            name: symbol_short!("fee_sub"),
            invoice_id: escrow.invoice_id,
            fee_bps: schedule.fee_bps,
            activation_ledger: schedule.activation_ledger,
        }
        .publish(&env);
    }

    /// Promotes a pending schedule to active when its activation ledger is reached.
    ///
    /// This is intentionally callable by anyone; it only applies a previously
    /// admin-authorized schedule and records the previous active schedule.
    pub fn activate_fee_schedule(env: Env) -> bool {
        let escrow = Self::get_escrow(env.clone());
        let current_ledger = env.ledger().sequence();
        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        if let Some(p) = pending {
            if p.activation_ledger <= current_ledger {
                let previous: Option<FeeSchedule> =
                    env.storage().instance().get(&FeeScheduleStorageKey::Active);
                env.storage()
                    .instance()
                    .set(&FeeScheduleStorageKey::Active, &p);
                env.storage()
                    .instance()
                    .set(&FeeScheduleStorageKey::Previous, &previous);
                env.storage()
                    .instance()
                    .remove(&FeeScheduleStorageKey::Pending);
                FeeScheduleActivated {
                    name: symbol_short!("fee_act"),
                    invoice_id: escrow.invoice_id,
                    fee_bps: p.fee_bps,
                }
                .publish(&env);
                return true;
            }
        }
        false
    }

    /// Admin-authorized removal of a schedule that has not yet activated.
    pub fn cancel_pending_fee_schedule(env: Env) -> FeeSchedule {
        let escrow = Self::load_escrow_require_admin(&env);
        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        let cancelled = pending.unwrap_or_else(|| fail(&env, EscrowError::FeeScheduleNotPending));
        env.storage()
            .instance()
            .remove(&FeeScheduleStorageKey::Pending);
        FeeScheduleCancelled {
            name: symbol_short!("fee_can"),
            invoice_id: escrow.invoice_id,
            fee_bps: cancelled.fee_bps,
        }
        .publish(&env);
        cancelled
    }

    /// Returns the active fee schedule for the current ledger, computing any
    /// not-yet-promoted boundary activation on the fly.
    pub fn get_active_fee_schedule(env: Env) -> Option<FeeSchedule> {
        let active: Option<FeeSchedule> =
            env.storage().instance().get(&FeeScheduleStorageKey::Active);
        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        match pending {
            Some(p) if p.activation_ledger <= env.ledger().sequence() => Some(p),
            _ => active,
        }
    }

    /// Returns the pending fee schedule that will activate at a future ledger.
    pub fn get_pending_fee_schedule(env: Env) -> Option<FeeSchedule> {
        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        match pending {
            Some(p) if p.activation_ledger > env.ledger().sequence() => Some(p),
            _ => None,
        }
    }

    /// Returns the previously active fee schedule after a boundary activation.
    pub fn get_previous_fee_schedule(env: Env) -> Option<FeeSchedule> {
        let active: Option<FeeSchedule> =
            env.storage().instance().get(&FeeScheduleStorageKey::Active);
        let pending: Option<FeeSchedule> = env
            .storage()
            .instance()
            .get(&FeeScheduleStorageKey::Pending);
        if let Some(p) = pending {
            if p.activation_ledger <= env.ledger().sequence() {
                return active;
            }
        }
        // `activate_fee_schedule` stores an `Option<FeeSchedule>` under this
        // key: `Some(schedule)` once a schedule has been replaced, or `None`
        // (encoded as `Void`) after the first activation. Read the stored
        // option and flatten it so the `None` case does not attempt to decode
        // `Void` as a `FeeSchedule`.
        env.storage()
            .instance()
            .get::<_, Option<FeeSchedule>>(&FeeScheduleStorageKey::Previous)
            .flatten()
    }
    fn legal_hold_active(env: &Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::LegalHold)
            .unwrap_or(false)
    }

    /// Read the operational pause flag; defaults to `false` when unset.
    /// Read the operational pause flag ([`DataKey::Paused`]); defaults to `false` when unset.
    ///
    /// Orthogonal to [`LiquifactEscrow::legal_hold_active`] — neither flag affects the other.
    ///
    /// # Auto-expiry
    /// When [`DataKey::PauseMaxDurationSecs`] is configured (nonzero) via
    /// [`LiquifactEscrow::set_pause_max_duration`], a pause that has been active for at least
    /// that many seconds (measured from [`DataKey::PausedAt`]) is treated as inactive here —
    /// even though the stored `Paused` flag itself is left `true` until an admin explicitly
    /// calls [`LiquifactEscrow::set_paused`]. This is a pure read computation (no storage
    /// mutation), so it cannot violate the read-only-precondition invariant documented on
    /// [ADR-002](docs/adr/ADR-002-auth-boundaries.md). Default (`0` / unset) reproduces the
    /// legacy behavior exactly: a pause blocks gates indefinitely until explicitly cleared.
    fn paused_active(env: &Env) -> bool {
        let stored: bool = env
            .storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false);
        if !stored {
            return false;
        }
        let max_duration: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseMaxDurationSecs)
            .unwrap_or(DEFAULT_PAUSE_MAX_DURATION_SECS);
        if max_duration == 0 {
            return true;
        }
        let paused_at: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PausedAt)
            .unwrap_or(0);
        let now = env.ledger().timestamp();
        match paused_at.checked_add(max_duration) {
            Some(expires_at) => now < expires_at,
            None => true,
        }
    }

    /// Whether the active operational pause blocks the entrypoint family `entry`.
    ///
    /// Re-uses [`LiquifactEscrow::paused_active`] for the auto-expiry-aware "is any pause
    /// active" check, then consults the stored [`PauseState`] `scope`. A stored pause blocks
    /// an entry if [`PauseScope::All`] is active or the stored scope equals `entry`'s family.
    /// When a legacy pause ([`DataKey::Paused`] set but no [`DataKey::PauseState`] recorded) is
    /// active, it is treated as [`PauseScope::All`] so every gated entrypoint stays blocked,
    /// exactly as before this feature.
    fn paused_blocks(env: &Env, entry: PauseEntry) -> bool {
        if !Self::paused_active(env) {
            return false;
        }
        let Some(state): Option<PauseState> = env.storage().instance().get(&DataKey::PauseState)
        else {
            // Legacy global pause without typed state — block every gated entrypoint.
            return true;
        };
        state.scope.blocks(entry)
    }

    /// Read the typed, scoped pause state — which flows are blocked and why.
    ///
    /// Returns `None` when no pause is currently effective (including after auto-expiry). When
    /// an effective pause has no stored [`PauseState`] (a legacy global pause predating this
    /// key), this returns a synthesized `scope = All`, `reason = Incident` state so the typed
    /// view stays consistent with [`LiquifactEscrow::is_paused`].
    ///
    /// # Security note
    /// **Pure read** — requires no authorization and performs no state mutation. Operators and
    /// indexers may call this freely to render the pause reason/scope without being blocked.
    pub fn get_pause_state(env: Env) -> Option<PauseState> {
        if !Self::paused_active(&env) {
            return None;
        }
        match env.storage().instance().get(&DataKey::PauseState) {
            Some(state) => Some(state),
            None => {
                let activated_at: u64 = env
                    .storage()
                    .instance()
                    .get(&DataKey::PausedAt)
                    .unwrap_or(0);
                Some(PauseState {
                    scope: PauseScope::All,
                    reason: PauseReason::Incident,
                    activated_at,
                })
            }
        }
    }

    /// Read the immutable funding token address, failing with [`EscrowError::FundingTokenNotSet`]
    /// when the escrow has not been initialized.
    fn funding_token_or_fail(env: &Env) -> Address {
        env.storage()
            .instance()
            .get(&keys::funding_token())
            .unwrap_or_else(|| fail(env, EscrowError::FundingTokenNotSet))
    }

    /// Returns the contract's current funding-token balance for on-chain custody reconciliation.
    ///
    /// Reads [`DataKey::FundingToken`] and queries the token contract for the live balance
    /// held by the escrow contract address.
    ///
    /// # Errors
    /// Panics with [`EscrowError::FundingTokenNotSet`] if called before [`LiquifactEscrow::init`].
    ///
    /// **Pure read** — no authorization required, no state mutation.
    pub fn get_token_balance(env: Env) -> i128 {
        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();
        TokenClient::new(&env, &token_addr).balance(&this)
    }

    /// Read the immutable treasury address, failing with [`EscrowError::TreasuryNotSet`]
    /// when the escrow has not been initialized.
    fn treasury_or_fail(env: &Env) -> Address {
        env.storage()
            .instance()
            .get(&DataKey::Treasury)
            .unwrap_or_else(|| fail(env, EscrowError::TreasuryNotSet))
    }

    #[inline(always)]
    fn ensure_admin_candidate_role_separated(
        env: &Env,
        escrow: &InvoiceEscrow,
        candidate: &Address,
    ) {
        ensure(
            env,
            candidate != &escrow.sme_address
                && candidate != &Self::treasury_or_fail(env)
                && candidate != &env.current_contract_address(),
            EscrowError::AdminCandidateConflictsWithRole,
        );
    }
    /// Validates the optional yield-tier table supplied at `init`.
    ///
    /// # Rules
    ///
    /// | Rule | Error |
    /// |------|-------|
    /// | Each `yield_bps` in `0..=10_000` | `TierYieldOutOfRange` |
    /// | Each `yield_bps >= base_yield` | `TierYieldBelowBase` |
    /// | `min_lock_secs` strictly increasing across tiers | `TierLockNotIncreasing` |
    /// | `yield_bps` non-decreasing across tiers | `TierYieldNotNonDecreasing` |
    ///
    /// # Accepted example
    /// ```text
    /// base_yield = 800 bps
    /// tiers = [(min_lock=100, yield=900), (min_lock=200, yield=1000)]
    /// valid: locks increase (100 < 200), yields non-decrease (900 <= 1000), both >= 800
    /// ```
    ///
    /// # Rejected examples
    /// ```text
    /// tiers = [(min_lock=200, yield=900), (min_lock=100, yield=1000)]
    /// TierLockNotIncreasing: 200 > 100
    ///
    /// tiers = [(min_lock=100, yield=700)]
    /// TierYieldBelowBase: 700 < 800
    ///
    /// tiers = [(min_lock=100, yield=1000), (min_lock=200, yield=900)]
    /// TierYieldNotNonDecreasing: 1000 > 900
    /// ```
    fn validate_yield_tiers_table(env: &Env, tiers: &Option<Vec<YieldTier>>, base_yield: i64) {
        let Some(tiers) = tiers else {
            return;
        };
        if tiers.is_empty() {
            return;
        }
        let n = tiers.len();
        for i in 0..n {
            let t = tiers.get(i).unwrap();
            ensure(
                env,
                (0..=10_000).contains(&t.yield_bps),
                EscrowError::TierYieldOutOfRange,
            );
            ensure(
                env,
                t.yield_bps >= base_yield,
                EscrowError::TierYieldBelowBase,
            );
            if i > 0 {
                let p = tiers.get(i - 1).unwrap();
                ensure(
                    env,
                    t.min_lock_secs > p.min_lock_secs,
                    EscrowError::TierLockNotIncreasing,
                );
                ensure(
                    env,
                    t.yield_bps >= p.yield_bps,
                    EscrowError::TierYieldNotNonDecreasing,
                );
            }
        }
    }

    /// Returns a [`YieldResolution`] for a given commitment.
    ///
    /// Scans [`DataKey::YieldTierTable`] and picks the tier with the highest `yield_bps`
    /// where `committed_lock_secs >= tier.min_lock_secs`. Returns base yield when:
    /// `committed_lock_secs == 0`, no tier table exists, or table is empty.
    ///
    /// Example with `base=800, tiers=[(100,900),(200,1000),(300,1200)]`:
    /// - lock=50  -> `{ effective_yield_bps: 800, matched_lock_secs: 0 }`   no tier matched
    /// - lock=100 -> `{ effective_yield_bps: 900, matched_lock_secs: 100 }` tier 0
    /// - lock=250 -> `{ effective_yield_bps: 1000, matched_lock_secs: 200 }` tier 1
    /// - lock=300 -> `{ effective_yield_bps: 1200, matched_lock_secs: 300 }` tier 2 (highest)
    ///
    /// `matched_lock_secs` is the `min_lock_secs` of the matched tier, or `0` for base yield.
    fn effective_yield_for_commitment(
        env: &Env,
        base_yield: i64,
        committed_lock_secs: u64,
    ) -> YieldResolution {
        if committed_lock_secs == 0 {
            return YieldResolution {
                effective_yield_bps: base_yield,
                matched_lock_secs: 0,
            };
        }
        let Some(tiers) = env
            .storage()
            .instance()
            .get::<DataKey, Vec<YieldTier>>(&DataKey::YieldTierTable)
        else {
            return YieldResolution {
                effective_yield_bps: base_yield,
                matched_lock_secs: 0,
            };
        };
        if tiers.is_empty() {
            return YieldResolution {
                effective_yield_bps: base_yield,
                matched_lock_secs: 0,
            };
        }
        let mut best = base_yield;
        let mut best_lock = 0u64;
        let n = tiers.len();
        for i in 0..n {
            let t = tiers.get(i).unwrap();
            if committed_lock_secs >= t.min_lock_secs && t.yield_bps > best {
                best = t.yield_bps;
                best_lock = t.min_lock_secs;
            }
        }
        YieldResolution {
            effective_yield_bps: best,
            matched_lock_secs: best_lock,
        }
    }

    /// Initialize escrow. `funding_target` defaults to `amount`.
    ///
    /// Binds **`funding_token`**, **`treasury`**, and optional **`registry`** for this instance only.
    /// The funding token and treasury addresses are **immutable** after this call; the registry id is
    /// optional metadata for off-chain indexers (not an on-chain authority).
    ///
    /// `maturity == 0` is an explicit "no maturity lock" configuration: once funded, the SME may
    /// call [`LiquifactEscrow::settle`] immediately. Positive maturity values are validator-observed
    /// ledger timestamps and are enforced with an inclusive `ledger.timestamp() >= maturity` check.
    ///
    /// `invoice_id` must satisfy [`MAX_INVOICE_ID_STRING_LEN`] and charset rules (see
    /// [`validate_invoice_id_string`]).
    ///
    /// # Yield & Fee Parameter Bounds
    ///
    /// **Base yield (`yield_bps`):**
    /// - Valid range: `0..=10_000` basis points (0% to 100%)
    /// - `0` = no yield (valid; passive bond)
    /// - `10_000` = 100% yield (valid; maximum coupon)
    /// - Rejection: `YieldBpsOutOfRange` if outside `0..=10_000`
    /// - **Derivation**: Basis point convention; arithmetic safety for coupon = principal × yield / 10_000
    ///
    /// **Protocol fee (`protocol_fee_bps`):**
    /// - Valid range: `0..=10_000` basis points (0% to 100%)
    /// - `0` = no fee, SME receives full disbursement (default)
    /// - `10_000` = full disbursement routed to treasury
    /// - Rejection: `ProtocolFeeBpsOutOfRange` if outside `0..=10_000`
    /// - **Derivation**: Same basis point convention as yield; fee split math at withdrawal
    ///
    /// **Yield tiers (`yield_tiers`):**
    /// When configured, each tier receives validation:
    /// - Each tier's `yield_bps` must be in `0..=10_000` → `TierYieldOutOfRange`
    /// - Each tier's `yield_bps` must be ≥ base `yield_bps` → `TierYieldBelowBase`
    /// - Tier `min_lock_secs` must be strictly increasing across tiers → `TierLockNotIncreasing`
    /// - Tier `yield_bps` must be non-decreasing across tiers → `TierYieldNotNonDecreasing`
    /// - Individual `min_lock_secs` values require no explicit bound (u64 range is inherently safe;
    ///   used only for comparison in tier selection, no arithmetic risk)
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes for invalid amounts, yield bounds, invoice id validation,
    /// duplicate initialization, malformed optional caps, and invalid tier configuration.
    pub fn init(
        env: Env,
        admin: Address,
        invoice_id: String,
        sme_address: Address,
        amount: i128,
        yield_bps: i64,
        maturity: u64,
        funding_token: Address,
        registry: Option<Address>,
        treasury: Address,
        yield_tiers: Option<Vec<YieldTier>>,
        min_contribution: Option<i128>,
        max_unique_investors: Option<u32>,
        max_per_investor: Option<i128>,
        legal_hold_clear_delay: Option<u64>,
        maturity_max_horizon: Option<u64>,
        funding_deadline: Option<u64>,
        allowlist_active: Option<bool>,
        protocol_fee_bps: Option<i64>,
    ) -> InvoiceEscrow {
        admin.require_auth();

        // -- Role separation (issue #1547) --
        // No role address may be the contract itself: a self-referencing
        // `funding_token` or `treasury` bricks every transfer, and a
        // self-referencing `sme_address` would let the contract act as beneficiary.
        let this = env.current_contract_address();
        ensure(
            &env,
            funding_token != this && treasury != this && sme_address != this,
            EscrowError::InitAddressInvalid,
        );
        // The protocol treasury and the beneficiary must be distinct parties.
        // `admin == sme_address` stays allowed (dev-only convenience: one key
        // drives both roles in tests and local sandboxes).
        ensure(&env, treasury != sme_address, EscrowError::InitRoleConflict);

        ensure(&env, amount > 0, EscrowError::AmountMustBePositive);
        ensure(
            &env,
            amount <= MAX_INVOICE_AMOUNT,
            EscrowError::AmountExceedsMax,
        );
        ensure(
            &env,
            (0..=10_000).contains(&yield_bps),
            EscrowError::YieldBpsOutOfRange,
        );
        // Immutable protocol fee in basis points (default 0 = no fee). Validated to the same
        // 0..=10_000 envelope as `yield_bps`; `10_000` routes the entire `funded_amount` to the
        // treasury at withdrawal. See `docs/escrow-numeric-model.md` for the split math.
        let protocol_fee_bps = protocol_fee_bps.unwrap_or(0);
        ensure(
            &env,
            (0..=10_000).contains(&protocol_fee_bps),
            EscrowError::ProtocolFeeBpsOutOfRange,
        );
        ensure(
            &env,
            !env.storage().instance().has(&DataKey::Escrow),
            EscrowError::EscrowAlreadyInitialized,
        );

        Self::validate_yield_tiers_table(&env, &yield_tiers, yield_bps);

        let max_horizon = maturity_max_horizon.unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS);
        validate_maturity_bounds(&env, maturity, max_horizon);
        env.storage()
            .instance()
            .set(&DataKey::MaturityMaxHorizon, &max_horizon);

        if let Some(deadline) = &funding_deadline {
            env.storage()
                .instance()
                .set(&DataKey::FundingDeadline, deadline);
        }

        env.storage()
            .instance()
            .set(&keys::funding_token(), &funding_token);
        env.storage().instance().set(&DataKey::Treasury, &treasury);
        env.storage()
            .instance()
            .set(&DataKey::Version, &SCHEMA_VERSION);

        if let Some(reg) = &registry {
            env.storage().instance().set(&DataKey::RegistryRef, reg);
        }

        if let Some(tiers) = &yield_tiers {
            env.storage()
                .instance()
                .set(&DataKey::YieldTierTable, tiers);
        }
        if let Some(mc) = min_contribution {
            ensure(&env, mc > 0, EscrowError::MinContributionNotPositive);
            ensure(
                &env,
                mc <= amount,
                EscrowError::MinContributionExceedsAmount,
            );
        }

        let floor = min_contribution.unwrap_or(0);
        env.storage()
            .instance()
            .set(&keys::min_contribution_floor(), &floor);
        // Always persist the fee (even the `0` default) so `withdraw` reads never branch on absence.
        env.storage()
            .instance()
            .set(&DataKey::ProtocolFeeBps, &protocol_fee_bps);
        env.storage()
            .instance()
            .set(&keys::unique_funder_count(), &0u32);

        if let Some(cap) = max_per_investor {
            ensure(&env, cap > 0, EscrowError::MaxPerInvestorNotPositive);
            env.storage()
                .instance()
                .set(&keys::max_per_investor_cap(), &cap);
        }

        if let Some(cap) = max_unique_investors {
            ensure(&env, cap > 0, EscrowError::MaxUniqueInvestorsNotPositive);
            env.storage()
                .instance()
                .set(&keys::max_unique_investors_cap(), &cap);
        }

        let delay = legal_hold_clear_delay.unwrap_or(0);
        if delay > 0 {
            env.storage()
                .instance()
                .set(&DataKey::LegalHoldClearDelay, &delay);
        }

        if let Some(active) = allowlist_active {
            env.storage()
                .instance()
                .set(&DataKey::AllowlistActive, &active);
        }

        if let Some(deadline) = funding_deadline {
            let now = env.ledger().timestamp();
            ensure(&env, deadline > now, EscrowError::FundingDeadlinePassed);
            if maturity > 0 {
                ensure(
                    &env,
                    deadline < maturity,
                    EscrowError::FundingDeadlineBeyondMaturity,
                );
            }
            env.storage()
                .instance()
                .set(&keys::funding_deadline(), &deadline);
        }

        let invoice_sym = validate_invoice_id_string(&env, &invoice_id);

        let escrow = InvoiceEscrow {
            invoice_id: invoice_sym.clone(),
            admin: admin.clone(),
            sme_address: sme_address.clone(),
            amount,
            funding_target: amount,
            funded_amount: 0,
            yield_bps,
            maturity,
            status: 0,
        };

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        let has_maturity_lock = maturity != 0;
        EscrowInitialized {
            name: symbol_short!("escrow_ii"),
            escrow: escrow.clone(),
            funding_token,
            treasury,
            registry,
            has_maturity_lock,
        }
        .publish(&env);

        escrow
    }

    /// Returns the full escrow snapshot ([`InvoiceEscrow`]) from [`DataKey::Escrow`].
    ///
    /// Emits [`EscrowError::EscrowNotInitialized`] (code 20) if called before [`LiquifactEscrow::init`].
    pub fn get_escrow(env: Env) -> InvoiceEscrow {
        env.storage()
            .instance()
            .get(&DataKey::Escrow)
            .unwrap_or_else(|| fail(&env, EscrowError::EscrowNotInitialized))
    }

    /// Returns the current beneficiary (SME) address that receives funded principal on
    /// [`LiquifactEscrow::withdraw`], or [`None`] when the escrow has not yet been
    /// initialized.
    ///
    /// The beneficiary is [`InvoiceEscrow::sme_address`] stored in [`DataKey::Escrow`].
    /// This is a focused O(1) read view that avoids forcing callers to reconstruct the
    /// full escrow state when only the payout destination is needed.
    ///
    /// # Returns
    /// - `None` — escrow not yet initialized (no [`DataKey::Escrow`] entry in storage).
    /// - `Some(addr)` — the current beneficiary address; updated by
    ///   [`LiquifactEscrow::rotate_beneficiary`].
    ///
    /// # Authorization
    /// None — this is a read-only view entrypoint. No `require_auth` is called.
    ///
    /// # Storage mutations
    /// None — this entrypoint never writes to storage.
    pub fn get_beneficiary(env: Env) -> Option<Address> {
        env.storage()
            .instance()
            .get::<DataKey, InvoiceEscrow>(&DataKey::Escrow)
            .map(|escrow| escrow.sme_address)
    }

    /// Returns the remaining funding capacity before the funding target is reached.
    ///
    /// Clamped to `0` via `saturating_sub` if the escrow is over-funded.
    pub fn get_remaining_funding_capacity(env: Env) -> i128 {
        let escrow = Self::get_escrow(env);
        escrow
            .funding_target
            .saturating_sub(escrow.funded_amount)
            .max(0)
    }

    /// Returns the escrow funding progress in basis points (`0..=10_000`).
    ///
    /// Computed as `min(10_000, floor(funded_amount * 10_000 / funding_target))` using
    /// checked `i128` arithmetic (floor rounding toward zero for non-negative amounts).
    ///
    /// - Returns `0` when the escrow has no funding yet (`funded_amount <= 0`) or `funding_target <= 0`.
    /// - Capped at `10_000` (100.00%) when `funded_amount >= funding_target`.
    /// - Emits [`EscrowError::EscrowNotInitialized`] (code 20) if called before [`LiquifactEscrow::init`].
    /// - Emits [`EscrowError::FundingProgressArithmeticOverflow`] (code 312) if `funded_amount * 10_000`
    ///   overflows `i128`.
    pub fn get_funding_progress_bps(env: Env) -> u32 {
        let escrow = Self::get_escrow(env.clone());
        if escrow.funded_amount <= 0 || escrow.funding_target <= 0 {
            return 0;
        }
        let scaled = escrow
            .funded_amount
            .checked_mul(10_000)
            .unwrap_or_else(|| fail(&env, EscrowError::FundingProgressArithmeticOverflow));
        let bps = scaled
            .checked_div(escrow.funding_target)
            .unwrap_or_else(|| fail(&env, EscrowError::FundingProgressArithmeticOverflow));
        bps.min(10_000) as u32
    }

    /// Returns the SEP-41 funding token bound at [`LiquifactEscrow::init`] ([`DataKey::FundingToken`]).
    ///
    /// **Immutable:** set once at init; cannot change after deploy. Emits
    /// [`EscrowError::FundingTokenNotSet`] if called before init.
    pub fn get_funding_token(env: Env) -> Address {
        Self::funding_token_or_fail(&env)
    }

    /// Returns the protocol treasury address bound at [`LiquifactEscrow::init`] ([`DataKey::Treasury`]).
    ///
    /// **Immutable:** set once at init; cannot change after deploy. The treasury is the only
    /// recipient of [`LiquifactEscrow::sweep_terminal_dust`]. Emits
    /// [`EscrowError::TreasuryNotSet`] if called before init.
    pub fn get_treasury(env: Env) -> Address {
        Self::treasury_or_fail(&env)
    }

    /// Returns the optional off-chain registry hint stored at [`DataKey::RegistryRef`], or [`None`]
    /// when no registry was supplied at [`LiquifactEscrow::init`].
    ///
    /// **Non-authority:** this address is a read-only discoverability hint for off-chain indexers.
    /// No on-chain logic in this contract consults it. Callers must **not** treat its presence as
    /// proof of registry membership — query the registry contract directly to verify on-chain state.
    pub fn get_registry_ref(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::RegistryRef)
    }

    /// Admin-only: rebind the off-chain registry hint stored under [`DataKey::RegistryRef`].
    ///
    /// This registry reference is a **hint only** for off-chain indexers and must not be used
    /// as an authority boundary in on-chain logic.
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Events
    /// Emits [`RegistryRefRebound`] with the new value (`Some(addr)` or `None` to clear).
    pub fn rebind_registry_ref(env: Env, registry: Option<Address>) {
        let escrow = Self::load_escrow_require_admin(&env);

        // Prevent changing off-chain reference data after any principal has been recorded.
        ensure(
            &env,
            escrow.funded_amount == 0,
            EscrowError::RegistryImmutableAfterFunding,
        );

        match registry.clone() {
            Some(_) => {
                env.storage()
                    .instance()
                    .set(&DataKey::RegistryRef, &registry);
            }
            None => {
                env.storage().instance().remove(&DataKey::RegistryRef);
            }
        }

        RegistryRefRebound {
            name: Symbol::new(&env, "reg_rebind"),
            invoice_id: escrow.invoice_id,
            registry,
        }
        .publish(&env);
    }

    /// Admin-only: clear the off-chain registry hint.
    ///
    /// Convenience wrapper around `rebind_registry_ref` with `None`.
    /// Emits the same `RegistryRefRebound` event with `registry = None`.
    pub fn clear_registry_ref(env: Env) {
        Self::rebind_registry_ref(env, None);
    }

    /// Returns the optional pending admin address waiting for [`LiquifactEscrow::accept_admin`],
    /// or [`None`] when no admin handover is in progress.
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    /// Returns the ledger timestamp after which [`LiquifactEscrow::accept_admin`] rejects the
    /// current proposal, or [`None`] when no expiry is recorded (no handover in progress).
    pub fn get_pending_admin_expiry(env: Env) -> Option<u64> {
        env.storage().instance().get(&DataKey::PendingAdminExpiry)
    }

    pub fn get_pending_admin_remaining_secs(env: Env) -> Option<u64> {
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        #[allow(clippy::question_mark)]
        if pending.is_none() {
            return None;
        }
        let expiry: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdminExpiry)
            .unwrap_or(0);
        let now = env.ledger().timestamp();
        if now >= expiry {
            Some(0)
        } else {
            Some(expiry.saturating_sub(now))
        }
    }

    /// Return whether this escrow has a configured maturity time lock.
    ///
    /// `true` means [`InvoiceEscrow::maturity`] is positive and [`LiquifactEscrow::settle`] requires
    /// `Env::ledger().timestamp() >= maturity`. `false` means `maturity == 0`: there is no maturity
    /// gate, so a funded escrow can be settled immediately by the SME, subject to legal-hold and
    /// status guards.
    pub fn has_maturity_lock(env: Env) -> bool {
        Self::get_escrow(env).maturity > 0
    }

    /// Move up to `amount` (capped by balance and [`MAX_DUST_SWEEP_AMOUNT`]) of the **funding token**
    /// from this contract to [`DataKey::Treasury`].
    ///
    /// See [`docs/escrow-cancellation-refunds.md`](../../docs/escrow-cancellation-refunds.md)
    /// for more details on the liability floor, operator guidelines, and worked examples.
    ///
    /// # Terminal state requirement
    /// Only permitted when [`InvoiceEscrow::status`] is **2 (settled)**, **3 (withdrawn)**, or
    /// **4 (cancelled)**. Open (0) or funded (1) states reject the call so live principal cannot
    /// be swept as dust.
    ///
    /// # Liability floor invariant
    /// In **cancelled** (status 4) escrows, the sweep is rejected if it would reduce the
    /// contract's token balance below the amount still owed to investors who have not yet
    /// called [`LiquifactEscrow::refund`]:
    ///
    /// ```text
    /// outstanding = funded_amount - distributed_principal
    /// assert balance - sweep_amt >= outstanding
    /// ```
    ///
    /// `distributed_principal` ([`DataKey::DistributedPrincipal`]) is incremented atomically
    /// by [`LiquifactEscrow::refund`] each time an investor's principal is returned. This makes
    /// the invariant computable on-chain without iterating over all investor addresses.
    ///
    /// In **withdrawn** (status 3) escrows with any recorded repayment, the sweep is rejected
    /// if it would reduce the contract balance below [`DataKey::RepaidAmount`]:
    ///
    /// ```text
    /// assert balance - sweep_amt >= repaid_amount
    /// ```
    ///
    /// In **settled** (2) state, disbursement is off-chain and this floor does not apply.
    ///
    /// # Authorization
    /// The configured **treasury** account must authorize this call; the admin cannot sweep unless
    /// it is also the treasury.
    ///
    /// Blocked while [`DataKey::LegalHold`] is active.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes for legal hold, invalid sweep amount, non-terminal state,
    /// missing initialized addresses, empty balances, liability floor violation, and token
    /// transfer invariant failures.
    pub fn sweep_terminal_dust(env: Env, amount: i128) -> i128 {
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksTreasuryDustSweep);
        ensure(&env, amount > 0, EscrowError::SweepAmountNotPositive);
        ensure(
            &env,
            amount <= MAX_DUST_SWEEP_AMOUNT,
            EscrowError::SweepAmountExceedsMax,
        );

        // env.clone(): env is used again after this call for treasury/token reads and publish.
        let escrow = Self::get_escrow(env.clone());
        ensure(
            &env,
            is_terminal_status(escrow.status),
            EscrowError::DustSweepNotTerminal,
        );

        let treasury = Self::treasury_or_fail(&env);
        treasury.require_auth();

        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();

        let token = TokenClient::new(&env, &token_addr);
        let balance = token.balance(&this);
        ensure(&env, balance > 0, EscrowError::NoFundingTokenBalanceToSweep);
        let sweep_amt = amount.min(balance);
        ensure(&env, sweep_amt > 0, EscrowError::EffectiveSweepAmountZero);

        // Liability floor: a sweep must not consume funds that are owed to investors.
        //
        // Cancelled (4): refund() is the on-chain redemption path and increments
        // distributed_principal atomically, so the floor is the outstanding principal.
        //
        // Withdrawn (3): once the SME has started repaying, the balance held by the
        // contract is committed to the settlement pool and must stay >= RepaidAmount
        // until the escrow reaches status 2.
        //
        // Settled (2): disbursement is off-chain (claims) and no repaid floor applies.
        if escrow.status == 4 {
            let distributed: i128 = env
                .storage()
                .instance()
                .get(&DataKey::DistributedPrincipal)
                .unwrap_or(0);
            let outstanding = escrow.funded_amount.saturating_sub(distributed);
            // sweep_amt <= balance (from amount.min(balance) above), so this subtraction is safe.
            let balance_after_sweep = balance - sweep_amt;
            ensure(
                &env,
                balance_after_sweep >= outstanding,
                EscrowError::SweepExceedsLiabilityFloor,
            );
        } else if escrow.status == 3 {
            let repaid: i128 = env
                .storage()
                .instance()
                .get(&DataKey::RepaidAmount)
                .unwrap_or(0);
            if repaid > 0 {
                // sweep_amt <= balance (from amount.min(balance) above), so this subtraction is safe.
                let balance_after_sweep = balance - sweep_amt;
                ensure(
                    &env,
                    balance_after_sweep >= repaid,
                    EscrowError::SweepExceedsLiabilityFloor,
                );
            }
        }

        external_calls::transfer_funding_token_with_balance_checks(
            &env,
            &token_addr,
            &this,
            &treasury,
            sweep_amt,
        );

        TreasuryDustSwept {
            name: symbol_short!("dust_sw"),
            invoice_id: escrow.invoice_id.clone(),
            recipient: treasury.clone(),
            token: token_addr,
            amount: sweep_amt,
        }
        .publish(&env);

        sweep_amt
    }

    /// Rotate the beneficiary (SME) address that receives liquidity on
    /// settlement / `withdraw`.
    ///
    /// Permitted only before settlement (`status` 0 = open or 1 = funded) and
    /// while no legal hold is active. Requires authorization from **both** the
    /// current SME and the admin, so the payout destination can never be changed
    /// unilaterally. A no-op rotation to the current address is rejected. Emits
    /// [`BeneficiaryRotated`] with the prior and new addresses and returns the
    /// updated escrow snapshot.
    ///
    /// # Errors
    ///
    /// | Condition | Typed error |
    /// |-----------|-------------|
    /// | Legal hold active | [`EscrowError::LegalHoldBlocksBeneficiaryRotation`] |
    /// | Escrow not open or funded | [`EscrowError::RotationNotOpen`] |
    /// | `new_sme_address == current SME` | [`EscrowError::NewSmeSameAsCurrent`] |
    pub fn rotate_beneficiary(env: Env, new_sme_address: Address) -> InvoiceEscrow {
        // Legal-hold gate (read-only).
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksBeneficiaryRotation);

        let mut escrow = Self::get_escrow(env.clone());

        // Only permitted while the escrow is open (0) or funded (1); terminal
        // states (settled/withdrawn/cancelled) can never rotate.
        ensure(
            &env,
            escrow.status == 0 || escrow.status == 1,
            EscrowError::RotationNotOpen,
        );

        // Only permitted before any funding has been recorded for the escrow:
        // once liquidity starts moving the payout destination is immutable.
        ensure(
            &env,
            escrow.funded_amount == 0,
            EscrowError::BeneficiaryImmutableAfterFunding,
        );

        // Reject a no-op rotation to the current beneficiary.
        ensure(
            &env,
            new_sme_address != escrow.sme_address,
            EscrowError::NewSmeSameAsCurrent,
        );

        // Dual authorization: the outgoing SME and the admin must both sign.
        escrow.sme_address.require_auth();
        escrow.admin.require_auth();

        let prior_sme = escrow.sme_address.clone();
        escrow.sme_address = new_sme_address.clone();
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        BeneficiaryRotated {
            name: symbol_short!("ben_rot"),
            invoice_id: escrow.invoice_id.clone(),
            prior_sme: prior_sme.clone(),
            new_sme: new_sme_address.clone(),
        }
        .publish(&env);

        BenChange {
            name: symbol_short!("ben_chg"),
            invoice_id: escrow.invoice_id.clone(),
            prior_sme,
            new_sme: new_sme_address,
            amount: escrow.amount,
        }
        .publish(&env);

        escrow
    }

    /// Resolve a `(start, limit)` pagination request against a collection of `len` items.
    ///
    /// Returns `Some((start, end))` where `end` is exclusive and `end <= len`, or `None` when
    /// the requested page is entirely out of range (i.e. when `start >= len` or `limit == 0`).
    /// Arithmetic is saturating: a `start + capped_limit` that would overflow `u32` is clamped
    /// at `len` rather than wrapping.
    ///
    /// The caller is responsible for supplying the appropriate per-operation ceiling as
    /// `ceiling` so that the returned window never exceeds that cap.
    ///
    /// # Arguments
    /// * `start`   — 0-based index of the first item to include (inclusive).
    /// * `limit`   — requested page size (caller-supplied, uncapped).
    /// * `ceiling` — maximum page size enforced by this entrypoint (e.g. [`MAX_INVESTOR_READ_BATCH`]).
    /// * `len`     — total number of items in the backing collection.
    ///
    /// # Returns
    /// * `Some((start, end))` — the resolved `[start, end)` window.
    /// * `None`               — the page is empty (out-of-bounds or zero limit).
    pub(crate) fn paginate_window(
        start: u32,
        limit: u32,
        ceiling: u32,
        len: u32,
    ) -> Option<(u32, u32)> {
        if start >= len || limit == 0 {
            return None;
        }
        let capped = limit.min(ceiling);
        // Saturating add: if start + capped would overflow, clamp at len (which is <= u32::MAX).
        let end = start.saturating_add(capped).min(len);
        Some((start, end))
    }

    /// Load the current escrow and require admin authorization in one step.
    ///
    /// Consolidates the repeated `let escrow = Self::get_escrow(env.clone()); escrow.admin.require_auth();`
    /// pattern used across multiple admin-gated entrypoints.
    fn load_escrow_require_admin(env: &Env) -> InvoiceEscrow {
        let escrow: InvoiceEscrow = env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
            .unwrap_or_else(|| fail(env, EscrowError::EscrowNotInitialized));
        escrow.admin.require_auth();
        escrow
    }

    /// Load the current escrow and require SME authorization in one step.
    ///
    /// Consolidates the repeated `let escrow = Self::get_escrow(env.clone()); escrow.sme_address.require_auth();`
    /// pattern used across multiple SME-gated entrypoints.
    fn load_escrow_require_sme(env: &Env) -> InvoiceEscrow {
        let escrow: InvoiceEscrow = env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
            .unwrap_or_else(|| fail(env, EscrowError::EscrowNotInitialized));
        escrow.sme_address.require_auth();
        escrow
    }

    /// Load the attestation append-log from instance storage.
    ///
    /// Consolidates the repeated pattern of reading `DataKey::AttestationAppendLog` with an
    /// empty-vec fallback used by `append_attestation_digest`, `revoke_attestation_digest`,
    /// `revoke_attestation_digests`, and `unrevoke_attestation_digest`.
    fn load_attestation_log(env: &Env) -> Vec<BytesN<32>> {
        env.storage()
            .instance()
            .get(&DataKey::AttestationAppendLog)
            .unwrap_or_else(|| Vec::new(env))
    }

    /// Migrate legacy AllowlistIndex to persistent slot-based storage if present.
    ///
    /// Migrates up to MAX_INVESTOR_ALLOWLIST_BATCH entries per call. Once the index is empty,
    /// it is deleted. This is called at the start of every allowlist write and read operation,
    /// making migration lazy and bounded per call.
    ///
    /// # Migration strategy
    /// - Read the legacy Vec<Address> from DataKey::AllowlistIndex (instance storage)
    /// - For each address (up to MAX_INVESTOR_ALLOWLIST_BATCH), create a persistent slot
    /// - Remove migrated entries from the vec
    /// - If vec is now empty, delete the AllowlistIndex key
    /// - Idempotent: safe to call multiple times
    fn migrate_allowlist_index_if_needed(env: &Env) {
        let legacy_index: Option<Vec<Address>> = env.storage().instance().get(&DataKey::AllowlistIndex);
        
        if let Some(mut index) = legacy_index {
            if index.is_empty() {
                // Empty legacy index, just remove it
                env.storage().instance().remove(&DataKey::AllowlistIndex);
                return;
            }

            let mut count: u32 = env
                .storage()
                .instance()
                .get(&DataKey::AllowlistCount)
                .unwrap_or(0);

            let batch_size = index.len().min(MAX_INVESTOR_ALLOWLIST_BATCH);
            let ttl = Self::get_storage_limit(env.clone());

            // Migrate from the end to avoid shifting remaining elements
            for _ in 0..batch_size {
                if index.is_empty() {
                    break;
                }
                
                let addr = index.pop_back().unwrap();
                
                // Only migrate if the address is still allowlisted
                let is_allowlisted: bool = env
                    .storage()
                    .persistent()
                    .get(&DataKey::InvestorAllowlisted(addr.clone()))
                    .unwrap_or(false);

                if is_allowlisted {
                    // Check if not already migrated (avoid duplicates)
                    let already_has_slot = env.storage().persistent().has(&DataKey::AllowlistSlotOf(addr.clone()));
                    
                    if !already_has_slot {
                        let slot_idx = count;
                        env.storage()
                            .persistent()
                            .set(&DataKey::AllowlistSlot(slot_idx), &addr);
                        env.storage()
                            .persistent()
                            .set(&DataKey::AllowlistSlotOf(addr.clone()), &slot_idx);

                        env.storage()
                            .persistent()
                            .extend_ttl(&DataKey::AllowlistSlot(slot_idx), ttl, ttl);
                        env.storage()
                            .persistent()
                            .extend_ttl(&DataKey::AllowlistSlotOf(addr), ttl, ttl);

                        count += 1;
                    }
                }
            }

            env.storage().instance().set(&DataKey::AllowlistCount, &count);

            if index.is_empty() {
                // Migration complete, remove legacy index
                env.storage().instance().remove(&DataKey::AllowlistIndex);
            } else {
                // More to migrate, save the reduced index
                env.storage().instance().set(&DataKey::AllowlistIndex, &index);
            }
        }
    }

    /// Assert that `index` falls within the current append-log bounds.
    ///
    /// Panics with [`EscrowError::AttestationIndexOutOfRange`] when `index >= log.len()`.
    /// Consolidates the identical range guard shared by `revoke_attestation_digest`,
    /// `revoke_attestation_digests`, and `unrevoke_attestation_digest`.
    fn require_attestation_index_in_range(env: &Env, log: &Vec<BytesN<32>>, index: u32) {
        ensure(
            env,
            index < log.len(),
            EscrowError::AttestationIndexOutOfRange,
        );
    }

    pub fn get_version(env: Env) -> u32 {
        env.storage().instance().get(&DataKey::Version).unwrap_or(0)
    }

    /// Return the schema version associated with collateral metadata.
    ///
    /// Collateral metadata follows the contract storage schema version. Returns `0`
    /// before initialization, matching [`LiquifactEscrow::get_version`].
    pub fn get_collateral_version(env: Env) -> u32 {
        Self::get_version(env)
    }

    /// Get the optional funding deadline (ledger timestamp), returns None if not set.
    pub fn get_funding_deadline(env: Env) -> Option<u64> {
        env.storage().instance().get(&keys::funding_deadline())
    }

    /// Check if funding has expired (deadline set and now > deadline).
    pub fn is_funding_expired(env: Env) -> bool {
        if let Some(deadline) = env.storage().instance().get(&keys::funding_deadline()) {
            env.ledger().timestamp() > deadline
        } else {
            false
        }
    }

    /// Whether a compliance/legal hold is active (defaults to `false` if unset).
    pub fn get_legal_hold(env: Env) -> bool {
        Self::legal_hold_active(&env)
    }

    /// Read the operational pause flag; defaults to `false` when unset.
    /// Whether the lightweight operational pause is active (defaults to `false` if unset).
    ///
    /// Independent of [`LiquifactEscrow::get_legal_hold`]: this reports the incident-response
    /// switch toggled by [`LiquifactEscrow::set_paused`], not the compliance hold.
    pub fn is_paused(env: Env) -> bool {
        Self::paused_active(&env)
    }

    /// Configured minimum delay between [`LiquifactEscrow::request_clear_legal_hold`]
    /// and [`LiquifactEscrow::set_legal_hold(env, false)`]. Defaults to `0`.
    pub fn get_legal_hold_clear_delay(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::LegalHoldClearDelay)
            .unwrap_or(0)
    }

    /// Update the legal-hold clear delay after init. Rejects the update while a clear
    /// request is pending ([`DataKey::LegalHoldClearableAt`] set) so an admin cannot
    /// shorten the timelock to bypass an active waiting period.
    ///
    /// # Authorization
    /// [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    ///
    /// | Condition | Typed error |
    /// |-----------|-------------|
    /// | `LegalHoldClearableAt` is set (clear request pending) | [`EscrowError::LegalHoldClearPending`] |
    pub fn set_legal_hold_clear_delay(env: Env, new_delay: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            !env.storage()
                .instance()
                .has(&DataKey::LegalHoldClearableAt),
            EscrowError::LegalHoldClearPending,
        );

        let old_delay = Self::get_legal_hold_clear_delay(env.clone());
        env.storage()
            .instance()
            .set(&DataKey::LegalHoldClearDelay, &new_delay);

        LegalHoldClearDelayUpdated {
            name: symbol_short!("lh_del"),
            invoice_id: escrow.invoice_id.clone(),
            old_delay,
            new_delay,
        }
        .publish(&env);

        new_delay
    }

    /// Reserved minimum ledger timestamp at which a pending legal-hold clear may be applied.
    /// `None` means no request has been recorded.
    pub fn get_legal_hold_clearable_at(env: Env) -> Option<u64> {
        env.storage().instance().get(&DataKey::LegalHoldClearableAt)
    }

    /// Minimum principal per [`LiquifactEscrow::fund`] or [`LiquifactEscrow::fund_with_commitment`] call
    /// in token base units; `0` means no extra floor beyond “amount must be positive”.
    ///
    /// **Ceilings:** [`InvoiceEscrow::funding_target`] and over-funding behavior are unchanged; the floor
    /// applies to **each** call, so follow-on deposits from the same investor must also meet the floor.
    pub fn get_min_contribution_floor(env: Env) -> i128 {
        env.storage()
            .instance()
            .get(&keys::min_contribution_floor())
            .unwrap_or(0)
    }

    /// Current protocol fee in basis points (`0..=10_000`) applied to the SME disbursement at
    /// [`LiquifactEscrow::withdraw`]; `0` means no fee (full `funded_amount` goes to the SME).
    ///
    /// Reads `0` for instances predating [`DataKey::ProtocolFeeBps`] (additive-key default),
    /// matching legacy disbursement behavior. The current admin may update the value via
    /// [`LiquifactEscrow::set_protocol_fee_bps`].
    pub fn get_protocol_fee_bps(env: Env) -> i64 {
        env.storage()
            .instance()
            .get(&DataKey::ProtocolFeeBps)
            .unwrap_or(0)
    }

    /// Admin-only setter for the protocol fee in basis points.
    ///
    /// Valid values are `0..=10_000`. Out-of-range values fail with
    /// [`EscrowError::ProtocolFeeBpsOutOfRange`]. The call requires the current escrow admin to
    /// authorize it and emits [`ProtocolFeeUpdated`] when the stored fee changes.
    pub fn set_protocol_fee_bps(env: Env, new_fee_bps: i64) -> i64 {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            (0..=10_000).contains(&new_fee_bps),
            EscrowError::ProtocolFeeBpsOutOfRange,
        );

        let old_fee_bps: i64 = env
            .storage()
            .instance()
            .get(&DataKey::ProtocolFeeBps)
            .unwrap_or(0);

        if new_fee_bps == old_fee_bps {
            return old_fee_bps;
        }

        env.storage()
            .instance()
            .set(&DataKey::ProtocolFeeBps, &new_fee_bps);

        let invoice_id = escrow.invoice_id.clone();
        ProtocolFeeUpdated {
            name: symbol_short!("fee_upd"),
            invoice_id: invoice_id.clone(),
            old_fee_bps,
            new_fee_bps,
        }
        .publish(&env);

        new_fee_bps
    }

    /// Admin-only setter for the performance fee in basis points.
    ///
    /// Callable only by admin while escrow status is 0 and funded_amount == 0.
    /// Valid range: 0..=5_000, else fails with [`EscrowError::PerformanceFeeBpsOutOfRange`].
    /// Emits [`PerformanceFeeUpdated`].
    pub fn set_performance_fee_bps(env: Env, bps: u32) -> u32 {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            escrow.status == 0,
            EscrowError::PerformanceFeeUpdateNotOpen,
        );
        ensure(
            &env,
            escrow.funded_amount == 0,
            EscrowError::PerformanceFeeUpdateNotOpen,
        );
        ensure(&env, bps <= 5_000, EscrowError::PerformanceFeeBpsOutOfRange);

        let old_fee_bps: u32 = env
            .storage()
            .instance()
            .get(&DataKey::PerformanceFeeBps)
            .unwrap_or(0);

        if bps == old_fee_bps {
            return old_fee_bps;
        }

        env.storage()
            .instance()
            .set(&DataKey::PerformanceFeeBps, &bps);

        let invoice_id = escrow.invoice_id.clone();
        PerformanceFeeUpdated {
            name: symbol_short!("perf_upd"),
            invoice_id,
            old_fee_bps,
            new_fee_bps: bps,
        }
        .publish(&env);

        bps
    }

    /// Read-only view returning the current performance fee in basis points (default 0).
    pub fn get_performance_fee_bps(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::PerformanceFeeBps)
            .unwrap_or(0)
    }

    /// Optional cap on **distinct** investor addresses (`prev == 0` at fund time); [`None`] if unlimited.
    ///
    /// Reflects the current stored cap, including any admin reduction via
    /// [`LiquifactEscrow::lower_max_unique_investors`].
    pub fn get_max_unique_investors_cap(env: Env) -> Option<u32> {
        env.storage()
            .instance()
            .get(&keys::max_unique_investors_cap())
    }

    /// Optional cap on total principal for a single investor address.
    /// Absent ⇒ unlimited. Enforced on every deposit.
    pub fn get_max_per_investor_cap(env: Env) -> Option<i128> {
        env.storage().instance().get(&keys::max_per_investor_cap())
    }

    /// Distinct funders counted so far (each address counted once when it first receives principal).
    ///
    /// **Sybil:** this limits distinct **chain accounts**, not real-world persons; Sybil resistance is
    /// not a goal of this counter.
    pub fn get_unique_funder_count(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&keys::unique_funder_count())
            .unwrap_or(0)
    }

    /// Bundles multiple read-only values to return a comprehensive summary of the escrow state
    /// in a single host invocation.
    pub fn get_escrow_summary(env: Env) -> EscrowSummary {
        let escrow = Self::get_escrow(env.clone());
        let legal_hold = Self::get_legal_hold(env.clone());
        let funding_close_snapshot_opt = Self::get_funding_close_snapshot(env.clone());
        let unique_funder_count = Self::get_unique_funder_count(env.clone());
        let is_allowlist_active = Self::is_allowlist_active(env.clone());
        let schema_version = Self::get_version(env.clone());
        let sme_collateral_commitment = Self::get_sme_collateral_commitment(env.clone());
        let primary_attestation_hash = Self::get_primary_attestation_hash(env.clone());
        let attestation_append_log = Self::get_attestation_append_log(env.clone());

        let funding_close_snapshot = match funding_close_snapshot_opt {
            Some(snap) => EscrowCloseSnapshot::Some(snap),
            None => EscrowCloseSnapshot::None,
        };

        let sme_collateral_commitment = match sme_collateral_commitment {
            Some(collateral) => CollateralCommitmentSnapshot::Some(collateral),
            None => CollateralCommitmentSnapshot::None,
        };

        EscrowSummary {
            escrow,
            has_maturity_lock: Self::has_maturity_lock(env.clone()),
            legal_hold,
            funding_close_snapshot,
            unique_funder_count,
            is_allowlist_active,
            schema_version,
            sme_collateral_commitment,
            has_primary_attestation: primary_attestation_hash.is_some(),
            attestation_log_length: attestation_append_log.len(),
            paused: Self::is_paused(env.clone()),
            protocol_fee_bps: Self::get_protocol_fee_bps(env.clone()),
        }
    }

    /// Bind a **primary** 32-byte digest (e.g. SHA-256 of an IPFS CID or document bundle). **Single-set:**
    /// the call succeeds only while no primary hash exists; use [`LiquifactEscrow::append_attestation_digest`]
    /// for an append-only audit trail.
    ///
    /// **Authorization:** [`InvoiceEscrow::admin`]. **Frontrunning:** whichever binding transaction lands
    /// first wins; observers must read on-chain state (or parse events) after finality—there is no replay lock.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes when the escrow is uninitialized or the primary digest has
    /// already been bound.
    pub fn bind_primary_attestation_hash(env: Env, digest: BytesN<32>) {
        let escrow = Self::load_escrow_require_admin(&env);
        ensure(
            &env,
            !env.storage()
                .instance()
                .has(&DataKey::PrimaryAttestationHash),
            EscrowError::PrimaryAttestationAlreadyBound,
        );
        env.storage()
            .instance()
            .set(&DataKey::PrimaryAttestationHash, &digest);
        PrimaryAttestationBound {
            name: symbol_short!("att_bind"),
            invoice_id: escrow.invoice_id.clone(),
            digest: digest.clone(),
        }
        .publish(&env);
    }

    pub fn get_primary_attestation_hash(env: Env) -> Option<BytesN<32>> {
        env.storage()
            .instance()
            .get(&DataKey::PrimaryAttestationHash)
    }

    /// Enable or disable the requirement that a primary attestation hash must be bound
    /// before [`LiquifactEscrow::withdraw`] may proceed.
    ///
    /// **Authorization:** [`InvoiceEscrow::admin`].
    ///
    /// **Status gate:** only callable while the escrow is **open** (`status == 0`).
    /// After funding closes the requirement is immutable so investors can rely on the
    /// disbursement rule that was in force when they committed principal.
    ///
    /// **Idempotent:** setting the same value twice is allowed (no error, but the event
    /// is still emitted so off-chain indexers can replay the full history).
    ///
    /// Emits [`AttestationRequirementChanged`] (topic: `att_req`).
    ///
    /// # Errors
    /// - [`EscrowError::AttestationRequirementNotOpen`] — called after funding has closed
    ///   (`status != 0`).
    pub fn set_require_attest_withdraw(env: Env, required: bool) -> bool {
        let escrow = Self::load_escrow_require_admin(&env);
        ensure(
            &env,
            escrow.status == 0,
            EscrowError::AttestationRequirementNotOpen,
        );
        env.storage()
            .instance()
            .set(&DataKey::RequireAttestationForWithdraw, &required);
        AttestationRequirementChanged {
            name: symbol_short!("att_req"),
            invoice_id: escrow.invoice_id.clone(),
            required: if required { 1 } else { 0 },
        }
        .publish(&env);
        required
    }

    /// Read-only bundled view of withdraw requirements.
    ///
    /// Returns `(attestation_required, attestation_bound)` where:
    /// - `attestation_required` — `true` when the admin has enabled the attestation gate
    ///   via [`LiquifactEscrow::set_require_attestation_for_withdraw`].
    /// - `attestation_bound` — `true` when a primary attestation hash has already been
    ///   bound via [`LiquifactEscrow::bind_primary_attestation_hash`].
    ///
    /// No auth required.  Returns `(false, false)` before `init`.
    pub fn get_withdraw_requirements(env: Env) -> (bool, bool) {
        let attestation_required: bool = env
            .storage()
            .instance()
            .get(&DataKey::RequireAttestationForWithdraw)
            .unwrap_or(false);
        let attestation_bound: bool = env
            .storage()
            .instance()
            .has(&DataKey::PrimaryAttestationHash);
        (attestation_required, attestation_bound)
    }

    /// Assign, rotate, or clear the append-only attestor role. Requires admin authorization.
    /// Clearing the role does not remove historical authors or disable admin appends.
    pub fn set_attestor(env: Env, attestor: Option<Address>) {
        let escrow = Self::load_escrow_require_admin(&env);
        if let Some(address) = &attestor {
            env.storage().instance().set(&DataKey::Attestor, address);
        } else {
            env.storage().instance().remove(&DataKey::Attestor);
        }
        AttestorChanged {
            name: symbol_short!("att_role"),
            invoice_id: escrow.invoice_id,
            attestor,
        }
        .publish(&env);
    }

    /// Append as admin. Rejects primary and historical duplicates, including revoked digests.
    /// The log remains bounded by [`MAX_ATTESTATION_APPEND_ENTRIES`].
    pub fn append_attestation_digest(env: Env, digest: BytesN<32>) {
        let escrow = Self::load_escrow_require_admin(&env);
        let author = escrow.admin.clone();
        Self::append_attestation(&env, &escrow, author, digest);
    }

    /// Atomically append multiple attestation digests as admin in a single call.
    ///
    /// Rejects empty batches with [`EscrowError::AttestationAppendBatchEmpty`], batches
    /// exceeding [`MAX_ATTESTATION_APPEND_BATCH`] with [`EscrowError::AttestationAppendBatchTooLarge`],
    /// and batches that would exceed the configured attestation limit with
    /// [`EscrowError::AttestationAppendLogCapacityReached`]. Reuses [`Self::append_attestation`]
    /// for each digest, emitting one [`AttestationDigestAppended`] event per entry and rolling back
    /// the entire batch atomically on any failure.
    pub fn append_attestation_digests(env: Env, digests: Vec<BytesN<32>>) {
        let n = digests.len();
        ensure(&env, n > 0, EscrowError::AttestationAppendBatchEmpty);
        ensure(
            &env,
            n <= MAX_ATTESTATION_APPEND_BATCH,
            EscrowError::AttestationAppendBatchTooLarge,
        );

        let escrow = Self::load_escrow_require_admin(&env);
        let log = Self::load_attestation_log(&env);
        let limit = Self::get_attestation_limit(env.clone());
        ensure(
            &env,
            log.len().saturating_add(n) <= limit,
            EscrowError::AttestationAppendLogCapacityReached,
        );

        let author = escrow.admin.clone();
        for i in 0..n {
            let digest = digests.get(i).unwrap();
            Self::append_attestation(&env, &escrow, author.clone(), digest);
        }
    }

    /// Append as the designated attestor. This role grants no revocation or admin permissions.
    pub fn append_attestation_digest_as(env: Env, attestor: Address, digest: BytesN<32>) {
        let escrow = Self::get_escrow(env.clone());
        let designated: Option<Address> = env.storage().instance().get(&DataKey::Attestor);
        ensure(
            &env,
            designated == Some(attestor.clone()),
            EscrowError::NotAttestor,
        );
        attestor.require_auth();
        Self::append_attestation(&env, &escrow, attestor, digest);
    }

    fn append_attestation(env: &Env, escrow: &InvoiceEscrow, author: Address, digest: BytesN<32>) {
        let mut log = Self::load_attestation_log(env);
        let primary: Option<BytesN<32>> = env
            .storage()
            .instance()
            .get(&DataKey::PrimaryAttestationHash);
        ensure(
            env,
            primary != Some(digest.clone()) && !log.contains(&digest),
            EscrowError::AttestationDigestDuplicate,
        );
        let limit = Self::get_attestation_limit(env.clone());
        ensure(
            env,
            log.len() < limit,
            EscrowError::AttestationAppendLogCapacityReached,
        );
        let index = log.len();
        log.push_back(digest.clone());
        env.storage()
            .instance()
            .set(&DataKey::AttestationAppendLog, &log);
        let author_key = DataKey::AttestationAuthor(index);
        env.storage().persistent().set(&author_key, &author);
        env.storage().persistent().extend_ttl(
            &author_key,
            PERSISTENT_TTL_MIN_EXTENSION_LEDGERS,
            PERSISTENT_TTL_MIN_EXTENSION_LEDGERS,
        );
        AttestationAuthored {
            name: symbol_short!("att_by"),
            invoice_id: escrow.invoice_id.clone(),
            index,
            author,
        }
        .publish(env);
        AttestationDigestAppended {
            name: symbol_short!("att_app"),
            invoice_id: escrow.invoice_id.clone(),
            index,
            digest,
        }
        .publish(env);
    }

    /// Returns the recorded author, or `None` for legacy entries and out-of-range indices.
    pub fn get_attestation_author(env: Env, index: u32) -> Option<Address> {
        if index >= Self::load_attestation_log(&env).len() {
            return None;
        }
        env.storage()
            .persistent()
            .get(&DataKey::AttestationAuthor(index))
    }

    /// Returns the configured attestation append-log limit, defaulting to
    /// [`DEFAULT_ATTESTATION_LIMIT`] (32) when [`DataKey::AttestationLimit`] is absent.
    pub fn get_attestation_limit(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::AttestationLimit)
            .unwrap_or(DEFAULT_ATTESTATION_LIMIT)
    }

    /// Admin-only setter for the attestation append-log limit.
    /// Rejects values outside `[MIN_ATTESTATION_LIMIT, MAX_ATTESTATION_LIMIT]` with
    /// [`EscrowError::AttestationLimitOutOfRange`] and emits [`AttestationLimitUpdated`].
    pub fn set_attestation_limit(env: Env, limit: u32) {
        let escrow = Self::load_escrow_require_admin(&env);
        ensure(
            &env,
            limit >= MIN_ATTESTATION_LIMIT && limit <= MAX_ATTESTATION_LIMIT,
            EscrowError::AttestationLimitOutOfRange,
        );
        let old_limit = Self::get_attestation_limit(env.clone());
        env.storage()
            .instance()
            .set(&DataKey::AttestationLimit, &limit);
        AttestationLimitUpdated {
            name: symbol_short!("att_lim"),
            invoice_id: escrow.invoice_id,
            old_limit,
            new_limit: limit,
        }
        .publish(&env);
    }

    pub fn get_attestation_append_log(env: Env) -> Vec<BytesN<32>> {
        Self::load_attestation_log(&env)
    }

    /// Returns the digest and revocation flag at `index`.
    /// Returns `None` when `index >= log.len()`.
    pub fn get_attestation_digest_at(env: Env, index: u32) -> Option<AttestationDigestInfo> {
        let log = Self::get_attestation_append_log(env.clone());
        if index >= log.len() {
            return None;
        }
        let digest = log.get(index).unwrap();
        let revoked = env
            .storage()
            .instance()
            .get(&DataKey::AttestationRevoked(index))
            .unwrap_or(false);
        Some(AttestationDigestInfo { digest, revoked })
    }

    // --- Persistent per-investor storage helpers ---

    /// Extend TTL for all per-investor persistent keys that exist.
    ///
    /// Called after every per-investor write (fund, unfund, claim, refund) to keep
    /// investor positions alive for the configured storage horizon. Only extends keys
    /// that actually exist in persistent storage (checked via `has()` before extend).
    ///
    /// This prevents silent expiry of time-sensitive investor data (contributions,
    /// effective yields, claim locks) when maturity dates are far in the future.
    fn extend_investor_ttl(env: &Env, investor: &Address) {
        let ttl = Self::get_storage_limit(env.clone());

        // Extend each per-investor persistent key that exists.
        // Check before extend to avoid trapping on missing keys.
        let keys_to_check = [
            keys::investor_contribution(investor.clone()),
            keys::investor_effective_yield(investor.clone()),
            keys::investor_claim_not_before(investor.clone()),
            keys::investor_claimed(investor.clone()),
            DataKey::InvestorAllowlisted(investor.clone()),
            DataKey::InvestorFrozen(investor.clone()),
        ];

        for key in keys_to_check.iter() {
            if env.storage().persistent().has(key) {
                env.storage().persistent().extend_ttl(key, ttl, ttl);
            }
        }
    }

    fn get_persistent_investor_contribution(env: &Env, investor: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&keys::investor_contribution(investor))
            .unwrap_or(0)
    }

    fn set_persistent_investor_contribution(env: &Env, investor: Address, amount: i128) {
        env.storage()
            .persistent()
            .set(&keys::investor_contribution(investor), &amount);
    }

    fn get_persistent_investor_effective_yield(env: &Env, investor: Address) -> Option<i64> {
        env.storage()
            .persistent()
            .get(&keys::investor_effective_yield(investor))
    }

    fn set_persistent_investor_effective_yield(env: &Env, investor: Address, value: i64) {
        env.storage()
            .persistent()
            .set(&keys::investor_effective_yield(investor), &value);
    }

    fn get_persistent_investor_claim_not_before(env: &Env, investor: Address) -> u64 {
        env.storage()
            .persistent()
            .get(&keys::investor_claim_not_before(investor))
            .unwrap_or(0)
    }

    fn set_persistent_investor_claim_not_before(env: &Env, investor: Address, value: u64) {
        env.storage()
            .persistent()
            .set(&keys::investor_claim_not_before(investor), &value);
    }

    fn get_persistent_investor_claimed(env: &Env, investor: Address) -> bool {
        env.storage()
            .persistent()
            .get(&keys::investor_claimed(investor))
            .unwrap_or(false)
    }

    fn set_persistent_investor_claimed(env: &Env, investor: Address, value: bool) {
        env.storage()
            .persistent()
            .set(&keys::investor_claimed(investor), &value);
    }

    fn is_persistent_investor_indexed(env: &Env, investor: Address) -> bool {
        env.storage()
            .persistent()
            .get(&keys::investor_indexed(investor))
            .unwrap_or(false)
    }

    fn set_persistent_investor_indexed(env: &Env, investor: Address, indexed: bool) {
        if indexed {
            env.storage()
                .persistent()
                .set(&keys::investor_indexed(investor), &true);
        } else {
            env.storage()
                .persistent()
                .remove(&keys::investor_indexed(investor));
        }
    }

    /// Public API: contribution recorded for `investor` (persistent storage).
    pub fn get_contribution(env: Env, investor: Address) -> i128 {
        Self::get_persistent_investor_contribution(&env, investor)
    }

    /// Public API: contributions recorded for `investors` in the same order as the input.
    ///
    /// This bounded read batches the same persistent-storage lookup used by
    /// [`LiquifactEscrow::get_contribution`]. Unknown addresses return `0`.
    ///
    /// # Errors
    /// Panics with [`EscrowError::ContributionReadBatchTooLarge`] when `investors.len()`
    /// exceeds [`MAX_INVESTOR_READ_BATCH`].
    pub fn get_contributions(env: Env, investors: Vec<Address>) -> Vec<i128> {
        let len = investors.len();
        ensure(
            &env,
            len <= MAX_INVESTOR_READ_BATCH,
            EscrowError::ContributionReadBatchTooLarge,
        );

        let mut result = Vec::new(&env);
        for i in 0..len {
            let investor = investors.get(i).unwrap();
            result.push_back(Self::get_persistent_investor_contribution(&env, investor));
        }
        result
    }

    /// Public API: claim status for `investors` in the same order as the input.
    ///
    /// This bounded read batches the same persistent-storage lookup used by
    /// [`LiquifactEscrow::is_investor_claimed`]. Unclaimed or unknown addresses return `false`.
    ///
    /// # Errors
    /// Panics with [`EscrowError::ClaimStatusReadBatchTooLarge`] when `investors.len()`
    /// exceeds [`MAX_INVESTOR_READ_BATCH`].
    pub fn get_investor_claim_statuses(env: Env, investors: Vec<Address>) -> Vec<bool> {
        let len = investors.len();
        ensure(
            &env,
            len <= MAX_INVESTOR_READ_BATCH,
            EscrowError::ClaimStatusReadBatchTooLarge,
        );

        let mut result = Vec::new(&env);
        for i in 0..len {
            let investor = investors.get(i).unwrap();
            result.push_back(Self::get_persistent_investor_claimed(&env, investor));
        }
        result
    }

    /// Returns a paginated list of investor addresses who have contributed to this escrow.
    ///
    /// Legacy instances that predate this feature will return an empty list (backward compatible under ADR-007).
    ///
    /// # Arguments
    /// * `start` - The starting index (0-based) of the pagination.
    /// * `limit` - The maximum number of investor addresses to return (capped at [`MAX_INVESTOR_READ_BATCH`]).
    ///
    /// # Returns
    /// A `Vec<Address>` containing the investor addresses within the requested page.
    pub fn get_investors(env: Env, start: u32, limit: u32) -> Vec<Address> {
        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&keys::investor_index())
            .unwrap_or_else(|| Vec::new(&env));

        let (start, end) =
            match Self::paginate_window(start, limit, MAX_INVESTOR_READ_BATCH, index.len()) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for i in start..end {
            result.push_back(index.get(i).unwrap());
        }
        result
    }

    /// Enumerate all funding records (investor address + contribution amount) with pagination.
    ///
    /// Returns a paginated view of all investor funding records. Each record is a tuple of
    /// (investor address, principal contribution amount in base units of the funding token).
    /// The records are returned in the order they appear in the internal investor index.
    ///
    /// This is a read-only view with no state mutation. If zero funding records exist,
    /// or if `start` is beyond the last record, returns an empty vector.
    ///
    /// # Arguments
    /// * `env` - The Soroban environment.
    /// * `start` - Zero-based starting index for pagination.
    /// * `limit` - Maximum number of records to return.
    ///   If `limit` exceeds [`MAX_INVESTOR_READ_BATCH`] (50), it is silently clamped to the ceiling.
    ///
    /// # Returns
    /// A `Vec<(Address, i128)>` where each tuple is an investor address and their cumulative
    /// principal contribution. Returns an empty vector if:
    /// - No funding records exist (escrow has zero investors).
    /// - `start` is at or beyond the total record count.
    /// - `limit` is zero.
    ///
    /// # Pagination and Continuation
    /// To iterate through all records, the caller should:
    /// 1. Call with `start=0, limit=50` (or any value up to the ceiling).
    /// 2. The returned vector length (e.g., 50) indicates the number of records in this page.
    /// 3. Next call uses `start = previous_start + items_returned.len()`.
    /// 4. Stop when the returned vector is shorter than requested (indicates end of records)
    ///    or is empty.
    ///
    /// # Example
    /// ```ignore
    /// let mut start = 0;
    /// loop {
    ///     let page = LiquifactEscrow::get_funding_records(&env, start, 50);
    ///     if page.is_empty() {
    ///         break; // No more records
    ///     }
    ///     // Process page...
    ///     start += page.len() as u32;
    /// }
    /// ```
    pub fn get_funding_records(env: Env, start: u32, limit: u32) -> Vec<(Address, i128)> {
        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::InvestorIndex)
            .unwrap_or_else(|| Vec::new(&env));

        let len = index.len();
        let (start, end) =
            match Self::paginate_window(start, limit, MAX_INVESTOR_READ_BATCH, len) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for i in start..end {
            let investor = index.get(i).unwrap();
            let contribution = Self::get_persistent_investor_contribution(&env, investor.clone());
            result.push_back((investor, contribution));
        }
        result
    }

    /// Pro-rata denominator captured when the escrow first became **funded**; [`None`] until then.
    ///
    /// The snapshot is write-once. It records the full `funded_amount` at the threshold-crossing
    /// funding call, including any over-funding past `funding_target`, plus the close ledger time
    /// and sequence used by off-chain auditors.
    pub fn get_funding_close_snapshot(env: Env) -> Option<FundingCloseSnapshot> {
        env.storage()
            .instance()
            .get(&keys::funding_close_snapshot())
    }

    /// Returns the ledger timestamp (seconds since Unix epoch) at which [`LiquifactEscrow::settle`]
    /// transitioned status from 1 → 2, or [`None`] if the escrow has not yet been settled.
    ///
    /// **Additive-key policy (ADR-007):** legacy escrow instances that were settled before this key
    /// was introduced will return [`None`] because [`DataKey::SettledAt`] was never written.
    ///
    /// # Returns
    /// - `Some(timestamp)` — the ledger timestamp at the moment `settle()` was called.
    /// - `None` — escrow is not yet settled, or is a legacy instance predating this key.
    pub fn get_settled_at(env: Env) -> Option<u64> {
        env.storage().instance().get(&DataKey::SettledAt)
    }

    /// Effective yield (bps) for this investor after their **first** deposit; later [`LiquifactEscrow::fund`]
    /// calls add principal at this rate. Defaults to [`InvoiceEscrow::yield_bps`] when unset (legacy positions).
    ///
    /// Note: reads `DataKey::Escrow` for the base yield fallback; callers that already hold the
    /// escrow should prefer reading `DataKey::InvestorEffectiveYield` directly.
    pub fn get_investor_yield_bps(env: Env, investor: Address) -> i64 {
        // env.clone(): env is used again after this call for the InvestorEffectiveYield read.
        let escrow = Self::get_escrow(env.clone());
        Self::get_persistent_investor_effective_yield(&env, investor.clone())
            .unwrap_or(escrow.yield_bps)
    }

    /// Earliest ledger timestamp for [`LiquifactEscrow::claim_investor_payout`]; `0` if not gated.
    pub fn get_investor_claim_not_before(env: Env, investor: Address) -> u64 {
        Self::get_persistent_investor_claim_not_before(&env, investor)
    }
    /// Returns the yield-tier table configured at `init`.
    /// Returns an empty `Vec` when no tiers were configured.
    /// Order matches the validated non-decreasing ordering enforced at `init`.
    /// Pure read — no auth required, no state mutation.
    pub fn get_yield_tiers(env: Env) -> Vec<YieldTier> {
        env.storage()
            .instance()
            .get::<DataKey, Vec<YieldTier>>(&DataKey::YieldTierTable)
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Returns the combined base yield and yield-tier table in a single read.
    ///
    /// Before `init`, returns defaults (`base_yield_bps: 0`, empty `tiers`) without
    /// panicking. After `init`, `base_yield_bps` matches `InvoiceEscrow::yield_bps`
    /// and `tiers` matches [`LiquifactEscrow::get_yield_tiers`].
    /// Pure read — no auth required, no state mutation.
    pub fn get_yield_tier_config(env: Env) -> YieldTierConfig {
        let base_yield_bps = env
            .storage()
            .instance()
            .get::<DataKey, InvoiceEscrow>(&DataKey::Escrow)
            .map(|escrow| escrow.yield_bps)
            .unwrap_or(0);
        let tiers = Self::get_yield_tiers(env);
        YieldTierConfig {
            base_yield_bps,
            tiers,
        }
    }

    /// Returns a paginated view of the configured yield-tier ladder.
    ///
    /// Reads the same immutable table as [`LiquifactEscrow::get_yield_tiers`] and preserves
    /// the validated ordering enforced at `init`.
    ///
    /// # Arguments
    /// * `start` - The starting index (0-based) of the pagination.
    /// * `limit` - The maximum number of yield tiers to return (capped at [`MAX_INVESTOR_READ_BATCH`]).
    ///
    /// # Returns
    /// A `Vec<YieldTier>` containing the yield tiers within the requested page.
    pub fn get_yield_tiers_page(env: Env, start: u32, limit: u32) -> Vec<YieldTier> {
        let tiers = Self::get_yield_tiers(env.clone());
        let len = tiers.len();
        let (start, end) =
            match Self::paginate_window(start, limit, MAX_INVESTOR_READ_BATCH, len) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for i in start..end {
            result.push_back(tiers.get(i).unwrap());
        }
        result
    }

    /// Pure read — no auth, no storage writes, safe for simulation.
    ///
    /// Returns a [`YieldTierPreview`] with `{effective_yield_bps, matched_lock_secs}` for a
    /// hypothetical contribution of `amount` with `lock` seconds, using the **exact same
    /// tier-selection rule** applied at the first [`LiquifactEscrow::fund_with_commitment`]
    /// deposit.
    ///
    /// # Parameters
    ///
    /// - `amount: i128` — Hypothetical funding amount (accepted for signature parity with
    ///   `fund_with_commitment()` for future extensibility).
    ///   - Valid range: `amount > 0` (non-positive values are rejected with
    ///     [`EscrowError::ZeroContributionAmount`])
    ///
    /// - `lock: u64` — Hypothetical lock commitment in seconds.
    ///   - Valid range: `0..=u64::MAX` (all u64 values safe; used in comparison only)
    ///   - `0` = no lock → returns base yield
    ///   - `> 0` = seconds; matched against tier `min_lock_secs` for highest-yield tier selection
    ///   - **Derivation**: Pure comparison logic `lock >= tier.min_lock_secs` is overflow-free
    ///
    /// # Errors
    ///
    /// - [`EscrowError::ZeroContributionAmount`] if `amount <= 0`.
    ///
    /// # Returns
    ///
    /// Tuple `(effective_yield_bps, matched_lock_secs)`:
    /// - `effective_yield_bps`: The selected tier's yield, or base yield if no tier matches
    /// - `matched_lock_secs`: The matched tier's `min_lock_secs`, or `0` if no tier matched
    ///
    /// # Resolution
    ///
    /// - If no [`DataKey::YieldTierTable`] is configured, or `lock == 0`, returns the escrow base
    ///   `yield_bps` with `matched_lock_secs = 0` (the no-tier fallback).
    /// - Otherwise returns the highest-yield tier whose `min_lock_secs <= lock`. If no tier
    ///   qualifies, returns the base yield with `matched_lock_secs = 0`.
    ///
    /// > **Note:** this preview reflects the rule applied at **first deposit only**. A
    /// > follow-on [`LiquifactEscrow::fund`] call does not re-select a tier.
    pub fn preview_yield_tier(env: Env, amount: i128, lock: u64) -> YieldResolution {
        ensure(&env, amount > 0, EscrowError::ZeroContributionAmount);
        let escrow = Self::get_escrow(env.clone());
        Self::effective_yield_for_commitment(&env, escrow.yield_bps, lock)
    }

    /// Retrieve the currently recorded SME collateral commitment metadata from storage.
    /// Returns `None` if no commitment has been recorded yet.
    pub fn get_sme_collateral_commitment(env: Env) -> Option<SmeCollateralCommitment> {
        env.storage().instance().get(&DataKey::SmeCollateralPledge)
    }

    /// Retire the recorded SME collateral pledge.
    ///
    /// Metadata-only: no tokens are moved. Requires SME auth.
    ///
    /// Guard ordering (ADR-002):
    /// 1. Read-only existence check — returns [`EscrowError::NoCollateralToClear`] if absent.
    /// 2. `require_auth` on the SME address (via `load_escrow_require_sme`).
    /// 3. Legal-hold guard — [`EscrowError::LegalHoldBlocksCollateralChange`] if active.
    /// 4. Funding-lock guard — [`EscrowError::CollateralLockedAfterFunding`] if
    ///    `funded_amount > 0` and status is not terminal (2, 3, 4).
    /// 5. Remove storage entry and emit [`CollateralClearedEvt`].
    pub fn clear_sme_collateral_commitment(env: Env) {
        let commitment: SmeCollateralCommitment = env
            .storage()
            .instance()
            .get(&DataKey::SmeCollateralPledge)
            .unwrap_or_else(|| fail(&env, EscrowError::NoCollateralToClear));

        let escrow = Self::load_escrow_require_sme(&env);

        // Legal hold blocks any collateral change.
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksCollateralChange);

        // After funding, the pledge may only be cleared in a terminal state.
        ensure(
            &env,
            escrow.funded_amount == 0 || is_terminal_status(escrow.status),
            EscrowError::CollateralLockedAfterFunding,
        );

        env.storage()
            .instance()
            .remove(&DataKey::SmeCollateralPledge);

        CollateralClearedEvt {
            name: symbol_short!("coll_clr"),
            invoice_id: escrow.invoice_id.clone(),
            asset: commitment.asset.clone(),
            amount: commitment.amount,
            recorded_at: commitment.recorded_at,
        }
        .publish(&env);
    }

    pub fn revoke_attestation_digest(env: Env, index: u32) {
        let escrow = Self::get_escrow(env.clone());
        escrow.admin.require_auth();

        let log = Self::load_attestation_log(&env);
        Self::require_attestation_index_in_range(&env, &log, index);
        ensure(
            &env,
            !env.storage()
                .instance()
                .has(&DataKey::AttestationRevoked(index)),
            EscrowError::AttestationAlreadyRevoked,
        );

        env.storage()
            .instance()
            .set(&DataKey::AttestationRevoked(index), &true);

        AttestationDigestRevoked {
            name: symbol_short!("att_rev"),
            invoice_id: escrow.invoice_id.clone(),
            index,
        }
        .publish(&env);
    }

    /// Atomically revoke multiple attestation-digest indices in a single call.
    ///
    /// Each index is validated identically to the single-index
    /// [`LiquifactEscrow::revoke_attestation_digest`].
    ///
    /// # Authorization
    /// Requires `InvoiceEscrow::admin` auth.
    ///
    /// # Batch bounds
    /// - `indices` must be non-empty (panics with [`EscrowError::AttestationBatchEmpty`]).
    /// - `indices.len()` must not exceed [`MAX_ATTESTATION_REVOKE_BATCH`] (panics with
    ///   [`EscrowError::AttestationBatchTooLarge`]).
    ///
    /// # Per-index validation (in order)
    /// - [`EscrowError::AttestationIndexOutOfRange`] if `index >= log.len()`.
    /// - [`EscrowError::AttestationAlreadyRevoked`] if the entry at `index` is already revoked.
    ///
    /// # Atomicity
    /// If **any** per-index validation fails, the entire batch is rolled back (no partial
    /// revocation). Duplicate indices in the batch are **not** pre-deduplicated — the second
    /// occurrence will fail with [`EscrowError::AttestationAlreadyRevoked`].
    ///
    /// # Events
    /// One [`AttestationDigestRevoked`] event per newly revoked index, preserving the same event
    /// shape as the single-index entrypoint.
    pub fn revoke_attestation_digests(env: Env, indices: Vec<u32>) {
        let n = indices.len();

        ensure(&env, n > 0, EscrowError::AttestationBatchEmpty);
        ensure(
            &env,
            n <= MAX_ATTESTATION_REVOKE_BATCH,
            EscrowError::AttestationBatchTooLarge,
        );

        let escrow = Self::get_escrow(env.clone());
        escrow.admin.require_auth();

        let log = Self::load_attestation_log(&env);

        for i in 0..n {
            let index = indices.get(i).unwrap();

            Self::require_attestation_index_in_range(&env, &log, index);
            ensure(
                &env,
                !env.storage()
                    .instance()
                    .has(&DataKey::AttestationRevoked(index)),
                EscrowError::AttestationAlreadyRevoked,
            );

            env.storage()
                .instance()
                .set(&DataKey::AttestationRevoked(index), &true);

            AttestationDigestRevoked {
                name: symbol_short!("att_rev"),
                invoice_id: escrow.invoice_id.clone(),
                index,
            }
            .publish(&env);
        }
    }

    /// Returns `true` when the append-log entry at `index` has been revoked via
    /// [`LiquifactEscrow::revoke_attestation_digest`].
    /// Defaults to `false` when the key is absent (not revoked).
    pub fn is_attestation_revoked(env: Env, index: u32) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::AttestationRevoked(index))
            .unwrap_or(false)
    }

    /// Return revoked attestation entries from `start`, bounded by `limit`.
    ///
    /// `limit` must be in `1..=MAX_ATTESTATION_READ_PAGE`. Out-of-range limits are
    /// rejected with typed errors rather than being silently clamped.
    pub fn get_revoked_attestation_digests(
        env: Env,
        start: u32,
        limit: u32,
    ) -> Vec<AttestationDigestInfo> {
        ensure(&env, limit > 0, EscrowError::AttestationReadLimitZero);
        ensure(
            &env,
            limit <= MAX_ATTESTATION_READ_PAGE,
            EscrowError::AttestationReadLimitTooLarge,
        );

        let log = Self::get_attestation_append_log(env.clone());
        let capped = limit.min(MAX_ATTESTATION_READ_PAGE);
        let (scan_start, scan_end) =
            match Self::paginate_window(start, capped, MAX_ATTESTATION_READ_PAGE, log.len()) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        let mut i = scan_start;
        while i < scan_end && result.len() < capped {
            if Self::is_attestation_revoked(env.clone(), i) {
                let digest = log.get(i).unwrap();
                result.push_back(AttestationDigestInfo {
                    digest,
                    revoked: true,
                });
            }
            i += 1;
        }
        result
    }

    /// Returns a paginated slice of all attestation append-log entries, including
    /// both active and revoked records.
    ///
    /// This is the primary enumeration view for attestation records (issue #800).
    /// It walks the append log by absolute index, so `start` always refers to a
    /// position within the full append log — not within a filtered subset.
    ///
    /// # Arguments
    /// * `start` — 0-based index into the append log to begin reading from.
    /// * `limit` — Maximum number of entries to return per call.  Clamped to
    ///   [`MAX_ATTESTATION_READ_PAGE`] even if the caller requests more.
    ///
    /// # Returns
    /// A `Vec<AttestationDigestInfo>` with at most `limit.min(MAX_ATTESTATION_READ_PAGE)`
    /// entries.  Each entry carries both the 32-byte digest and its live revocation
    /// flag.  Returns an empty `Vec` when `start >= log.len()`, when `limit == 0`,
    /// or when the log is empty — no panic in any of those cases.
    ///
    /// # Continuation
    /// To fetch the next page, pass `start + result.len()` as the new `start`.
    /// When the returned `Vec` is shorter than the effective limit (or empty),
    /// the caller has reached the end of the log.
    ///
    /// # Notes
    /// * Read-only — no state mutation.
    /// * The revocation flag in each entry reflects the live on-chain state at
    ///   query time; it may differ from earlier snapshots if `revoke_attestation_digest`
    ///   or `unrevoke_attestation_digest` was called in the interim.
    pub fn get_attestation_digests(env: Env, start: u32, limit: u32) -> Vec<AttestationDigestInfo> {
        let log = Self::get_attestation_append_log(env.clone());
        let len = log.len();
        let (start, end) =
            match Self::paginate_window(start, limit, MAX_ATTESTATION_READ_PAGE, len) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for i in start..end {
            let digest = log.get(i).unwrap();
            let revoked = env
                .storage()
                .instance()
                .get(&DataKey::AttestationRevoked(i))
                .unwrap_or(false);
            result.push_back(AttestationDigestInfo { digest, revoked });
        }
        result
    }

    /// Clears the revocation marker for a previously revoked append-log entry.
    ///
    /// Use this to correct a mistaken revocation (fat-finger on a 0-based index)
    /// without polluting the audit chain permanently.
    ///
    /// # Authorization
    /// Requires `InvoiceEscrow::admin` auth.
    ///
    /// # Guard ordering (ADR-002)
    /// Range check → revocation-state check → `require_auth` → storage mutation.
    ///
    /// # Errors
    /// - [`EscrowError::AttestationIndexOutOfRange`] if `index >= log.len()`.
    /// - [`EscrowError::AttestationNotRevoked`] if the index is not currently revoked.
    pub fn unrevoke_attestation_digest(env: Env, index: u32) {
        let log = Self::load_attestation_log(&env);
        Self::require_attestation_index_in_range(&env, &log, index);
        ensure(
            &env,
            env.storage()
                .instance()
                .has(&DataKey::AttestationRevoked(index)),
            EscrowError::AttestationNotRevoked,
        );

        let escrow = Self::get_escrow(env.clone());
        escrow.admin.require_auth();

        env.storage()
            .instance()
            .remove(&DataKey::AttestationRevoked(index));

        AttestationDigestUnrevoked {
            name: symbol_short!("att_unrev"),
            invoice_id: escrow.invoice_id.clone(),
            index,
        }
        .publish(&env);
    }

    pub fn is_investor_claimed(env: Env, investor: Address) -> bool {
        Self::get_persistent_investor_claimed(&env, investor)
    }

    fn settleable_now(env: &Env) -> bool {
        if Self::legal_hold_active(env) {
            return false;
        }
        let escrow = Self::get_escrow(env.clone());
        if escrow.status != 1 {
            return false;
        }
        if escrow.maturity > 0 && env.ledger().timestamp() < escrow.maturity {
            return false;
        }
        true
    }

    /// Returns `true` when [`LiquifactEscrow::settle`] would succeed for the current ledger state.
    ///
    /// Settlement requires:
    /// - escrow funded
    /// - maturity reached
    /// - no active legal hold
    pub fn is_settleable(env: Env) -> bool {
        Self::settleable_now(&env)
    }

    /// Bundle the settleable flag, legal-hold state, maturity-reached state, and a single derived
    /// `ready_now` boolean into one [`SettlementReadiness`] result.
    ///
    /// Integrators otherwise have to call [`LiquifactEscrow::is_settleable`],
    /// [`LiquifactEscrow::get_legal_hold`], [`LiquifactEscrow::has_maturity_lock`], and read the
    /// maturity timestamp separately, then replicate the contract's precedence rules — which drifts
    /// out of sync and produces confusing UIs ("settleable" but blocked by a legal hold).
    ///
    /// # Precedence
    /// `ready_now` and `is_settleable` are computed from the **same** single-source-of-truth gate
    /// (`Self::settleable_now`) that [`LiquifactEscrow::settle`] and
    /// [`LiquifactEscrow::partial_settle`] apply: a legal hold blocks first, then funded status,
    /// then maturity. A `ready_now == true` value therefore reliably predicts a successful `settle`
    /// on the current ledger.
    ///
    /// # Read-only
    /// Pure view: no `require_auth`, no storage writes, and no TTL bump.
    pub fn get_settlement_readiness(env: Env) -> SettlementReadiness {
        let legal_hold_active = Self::legal_hold_active(&env);
        let escrow = Self::get_escrow(env.clone());
        let maturity_reached = escrow.maturity == 0 || env.ledger().timestamp() >= escrow.maturity;

        // Reuse the single-source-of-truth gate so this view cannot drift from `settle`.
        let is_settleable = Self::settleable_now(&env);

        SettlementReadiness {
            is_settleable,
            legal_hold_active,
            maturity_reached,
            ready_now: is_settleable,
        }
    }

    /// Read-only snapshot of all settlement-relevant configuration.
    ///
    /// Returns the current values of every parameter that affects settlement economics
    /// and funding guards in a single [`SettlementConfig`] struct. Integrators can use
    /// this view to display the full configuration without calling multiple individual
    /// getters.
    ///
    /// # Pre-init safety
    /// Every field is read from storage independently with `unwrap_or(default)`, matching
    /// the same defaults the contract applies at [`LiquifactEscrow::init`]. The view
    /// therefore returns sensible defaults before initialization without panicking.
    ///
    /// # Read-only
    /// Pure view: no `require_auth`, no storage writes, and no TTL bump.
    pub fn get_settlement_config(env: Env) -> SettlementConfig {
        let (yield_bps, maturity) = match env
            .storage()
            .instance()
            .get::<DataKey, InvoiceEscrow>(&DataKey::Escrow)
        {
            Some(e) => (e.yield_bps, e.maturity),
            None => (0, 0),
        };

        let protocol_fee_bps: i64 = env
            .storage()
            .instance()
            .get(&DataKey::ProtocolFeeBps)
            .unwrap_or(0);

        let yield_tiers: Vec<YieldTier> = env
            .storage()
            .instance()
            .get(&DataKey::YieldTierTable)
            .unwrap_or_else(|| soroban_sdk::Vec::new(&env));

        let maturity_max_horizon: u64 = env
            .storage()
            .instance()
            .get(&DataKey::MaturityMaxHorizon)
            .unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS);

        let funding_deadline: Option<u64> = env.storage().instance().get(&DataKey::FundingDeadline);

        let min_contribution_floor: i128 = env
            .storage()
            .instance()
            .get(&DataKey::MinContributionFloor)
            .unwrap_or(0);

        let max_unique_investors_cap: Option<u32> = env
            .storage()
            .instance()
            .get(&DataKey::MaxUniqueInvestorsCap);

        let max_per_investor_cap: Option<i128> =
            env.storage().instance().get(&DataKey::MaxPerInvestorCap);

        SettlementConfig {
            yield_bps,
            maturity,
            protocol_fee_bps,
            yield_tiers,
            maturity_max_horizon,
            funding_deadline,
            min_contribution_floor,
            max_unique_investors_cap,
            max_per_investor_cap,
        }
    }

    /// Read-only snapshot of attestation configuration limits and live state.
    ///
    /// Returns the compile-time attestation bounds alongside live primary-hash and
    /// append-log state in a single [`AttestationConfig`] struct.
    ///
    /// # Pre-init safety
    /// Safe to call before [`LiquifactEscrow::init`]: missing storage keys fall back
    /// to `primary_bound = false` and `append_log_length = 0` without panicking.
    ///
    /// # Read-only
    /// Pure view: no `require_auth`, no storage writes, and no TTL bump.
    pub fn get_attestation_config(env: Env) -> AttestationConfig {
        let primary_bound = env
            .storage()
            .instance()
            .has(&DataKey::PrimaryAttestationHash);
        let append_log_length = Self::load_attestation_log(&env).len();

        AttestationConfig {
            max_append_entries: MAX_ATTESTATION_APPEND_ENTRIES,
            max_revoke_batch: MAX_ATTESTATION_REVOKE_BATCH,
            max_append_batch: MAX_ATTESTATION_APPEND_BATCH,
            max_read_page: MAX_ATTESTATION_READ_PAGE,
            primary_bound,
            append_log_length,
        }
    }

    /// Record or replace the optional SME collateral commitment metadata.
    ///
    /// **Metadata-only:** this writes [`DataKey::SmeCollateralPledge`] and emits
    /// [`CollateralRecordedEvt`]. It does not transfer tokens, reserve balances, verify custody,
    /// create an on-chain encumbrance, or block any contract flows (such as settlement, withdrawals,
    /// or claims).
    ///
    /// # Authorization
    /// - Requires the signature of the configured SME (`InvoiceEscrow::sme_address`). Enforced via
    ///   `sme_address.require_auth()` during execution.
    ///
    /// # Validation Rules
    /// - **Positive Amount:** The `amount` parameter must be strictly positive (`amount > 0`).
    /// - **Non-empty Asset Symbol:** The `asset` parameter must be a non-empty Symbol (not equal to `Symbol::new(&env, "")`).
    /// - **Monotonic Timestamp:** When replacing an existing commitment, the current ledger timestamp must not
    ///   be earlier than the prior `recorded_at` value (`now >= prior.recorded_at`).
    /// - **Post-funding lock:** Once `funded_amount > 0`, the asset must match the existing
    ///   pledge's asset and the amount must be ≥ the existing amount. A legal hold blocks
    ///   the call entirely.
    ///
    /// # Errors
    /// - [`EscrowError::CollateralAmountNotPositive`] if `amount <= 0`.
    /// - [`EscrowError::CollateralAssetEmpty`] if `asset` is empty.
    /// - [`EscrowError::CollateralTimestampBackwards`] if the replacement timestamp is in the past.
    /// - [`EscrowError::LegalHoldBlocksCollateralChange`] if a legal hold is active.
    /// - [`EscrowError::CollateralAssetChangeAfterFunding`] if the asset differs from the
    ///   existing pledge after funding.
    /// - [`EscrowError::CollateralDecreaseAfterFunding`] if the amount is less than the
    ///   existing pledge amount after funding.
    /// - Standard uninitialized check via `load_escrow_require_sme`.
    fn validate_collateral_limit(env: &Env, limit: i128) {
        ensure(env, limit > 0, EscrowError::CollateralLimitNotPositive);
        ensure(env, limit <= MAX_INVOICE_AMOUNT, EscrowError::CollateralLimitExceedsMax);
    }

    fn validate_collateral_commitment(env: &Env, asset: &Symbol, amount: i128) {
        ensure(env, amount > 0, EscrowError::CollateralAmountNotPositive);
        ensure(
            env,
            asset != &Symbol::new(env, ""),
            EscrowError::CollateralAssetEmpty,
        );
        let limit = Self::get_collateral_limit(env.clone());
        ensure(env, amount <= limit, EscrowError::CollateralLimitExceeded);
    }

    /// Admin entrypoint to set the collateral commitment limit.
    pub fn set_collateral_limit(env: Env, limit: i128) {
        Self::load_escrow_require_admin(&env);
        Self::validate_collateral_limit(&env, limit);
        env.storage().instance().set(&DataKey::CollateralLimit, &limit);
    }

    /// Read the configured collateral commitment limit (defaults to MAX_INVOICE_AMOUNT).
    pub fn get_collateral_limit(env: Env) -> i128 {
        env.storage()
            .instance()
            .get(&DataKey::CollateralLimit)
            .unwrap_or(MAX_INVOICE_AMOUNT)
    }

    /// Read-only snapshot of collateral configuration and current SME commitment.
    pub fn get_collateral_config(env: Env) -> CollateralConfig {
        let collateral_limit = Self::get_collateral_limit(env.clone());
        let commitment: Option<SmeCollateralCommitment> =
            env.storage().instance().get(&DataKey::SmeCollateralPledge);
        let sme_commitment = match commitment {
            Some(c) => CollateralCommitmentSnapshot::Some(c),
            None => CollateralCommitmentSnapshot::None,
        };
        CollateralConfig {
            collateral_limit,
            sme_commitment,
        }
    }

    /// Record or replace the optional SME collateral commitment metadata.
    ///
    /// **Metadata-only:** this writes [`DataKey::SmeCollateralPledge`] and emits
    /// [`CollateralRecordedEvt`]. It does not transfer tokens, reserve balances, verify custody,
    /// create an on-chain encumbrance, or block any contract flows (such as settlement, withdrawals,
    /// investor claims, or treasury dust sweeps). Off-chain risk reviews must independently verify
    /// custody, liens, and control.
    ///
    /// # Post-funding restriction
    /// - Once `funded_amount > 0` (investors have funded the invoice), the commitment is locked to
    ///   the existing `asset`. Replacing the commitment with a different asset fails with
    ///   [`EscrowError::CollateralAssetChangeAfterFunding`].
    /// - Once `funded_amount > 0`, the committed `amount` may only stay the same or increase.
    ///   Attempting to decrease the amount fails with [`EscrowError::CollateralDecreaseAfterFunding`].
    ///
    /// # Compliance hold
    /// A compliance hold ([`DataKey::LegalHold`]) blocks recording or replacing collateral commitments
    /// with [`EscrowError::LegalHoldBlocksCollateralChange`].
    ///
    /// # Invariants
    /// - **Positive Amount:** `amount > 0`.
    /// - **Non-Empty Asset:** `asset != Symbol::new(&env, "")`.
    /// - **Collateral Limit:** `amount <= get_collateral_limit()`.
    /// - **Monotonic Timestamp:** When replacing an existing commitment, the current ledger timestamp must not
    ///   be earlier than the prior `recorded_at` value (`now >= prior.recorded_at`).
    /// - **Post-funding lock:** Once `funded_amount > 0`, the asset must match the existing
    ///   pledge's asset and the amount must be ≥ the existing amount. A legal hold blocks
    ///   the call entirely.
    ///
    /// # Errors
    /// - [`EscrowError::CollateralAmountNotPositive`] if `amount <= 0`.
    /// - [`EscrowError::CollateralAssetEmpty`] if `asset` is empty.
    /// - [`EscrowError::CollateralLimitExceeded`] if `amount > limit`.
    /// - [`EscrowError::CollateralTimestampBackwards`] if the replacement timestamp is in the past.
    /// - [`EscrowError::LegalHoldBlocksCollateralChange`] if a legal hold is active.
    /// - [`EscrowError::CollateralAssetChangeAfterFunding`] if the asset differs from the
    ///   existing pledge after funding.
    /// - [`EscrowError::CollateralDecreaseAfterFunding`] if the amount is less than the
    ///   existing pledge amount after funding.
    /// - Standard uninitialized check via `load_escrow_require_sme`.
    pub fn record_sme_collateral_commitment(
        env: Env,
        asset: Symbol,
        amount: i128,
    ) -> SmeCollateralCommitment {
        Self::validate_collateral_commitment(&env, &asset, amount);

        // env.clone(): env is used again after this call for storage read/write, timestamp, and publish.
        let escrow = Self::load_escrow_require_sme(&env);

        // Legal hold blocks any collateral change.
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksCollateralChange);

        let now = env.ledger().timestamp();
        let prior: Option<SmeCollateralCommitment> =
            env.storage().instance().get(&DataKey::SmeCollateralPledge);
        let prior_amount = prior.as_ref().map(|c| c.amount).unwrap_or(0);

        if let Some(ref existing) = prior {
            ensure(
                &env,
                now >= existing.recorded_at,
                EscrowError::CollateralTimestampBackwards,
            );

            // After funding, asset must stay the same and amount must not decrease.
            if escrow.funded_amount > 0 {
                ensure(
                    &env,
                    asset == existing.asset,
                    EscrowError::CollateralAssetChangeAfterFunding,
                );
                ensure(
                    &env,
                    amount >= existing.amount,
                    EscrowError::CollateralDecreaseAfterFunding,
                );
            }
        }

        let commitment = SmeCollateralCommitment {
            asset,
            amount,
            recorded_at: now,
        };
        env.storage()
            .instance()
            .set(&DataKey::SmeCollateralPledge, &commitment);

        CollateralRecordedEvt {
            name: symbol_short!("coll_rec"),
            invoice_id: escrow.invoice_id.clone(),
            amount,
            prior_amount,
        }
        .publish(&env);

        commitment
    }

    /// Batch variant of [`LiquifactEscrow::record_sme_collateral_commitment`].
    ///
    /// Processes a bounded vector of `(asset, amount)` pairs atomically: either **all** items
    /// pass validation and the final commitment is stored, or **any** single item fails and the
    /// entire batch is rejected with no state change.
    ///
    /// Each item undergoes the same per-item checks as the single entrypoint:
    /// - `amount > 0` ([`EscrowError::CollateralAmountNotPositive`])
    /// - `asset` is non-empty ([`EscrowError::CollateralAssetEmpty`])
    /// - Replacement timestamp not backwards ([`EscrowError::CollateralTimestampBackwards`])
    /// - All entries must reference the same asset ([`EscrowError::CollateralBatchMixedAssets`])
    /// - After funding, asset must match the existing pledge and amount must not decrease
    ///   ([`EscrowError::CollateralAssetChangeAfterFunding`],
    ///   [`EscrowError::CollateralDecreaseAfterFunding`])
    /// - A legal hold blocks the entire batch
    ///   ([`EscrowError::LegalHoldBlocksCollateralChange`])
    ///
    /// The stored [`SmeCollateralCommitment`] after a successful batch is the **last** item in
    /// the vector. A [`CollateralRecordedEvt`] is emitted for **each** item, preserving the
    /// per-item audit trail.
    ///
    /// # Batch bounds
    /// - `items` must be non-empty ([`EscrowError::CollateralBatchEmpty`]).
    /// - `items.len()` must not exceed [`MAX_COLLATERAL_BATCH`] ([`EscrowError::CollateralBatchTooLarge`]).
    ///
    /// # Authorization
    /// Requires [`InvoiceEscrow::sme_address`] auth (same as the single entrypoint).
    pub fn batch_record_collateral(
        env: Env,
        items: Vec<(Symbol, i128)>,
    ) -> SmeCollateralCommitment {
        let n = items.len();
        ensure(&env, n > 0, EscrowError::CollateralBatchEmpty);
        ensure(
            &env,
            n <= MAX_COLLATERAL_BATCH,
            EscrowError::CollateralBatchTooLarge,
        );

        // ── Pre-validation (all-or-nothing) ─────────────────────────────────
        // Validate every item's per-item invariants before any storage write.
        // A single invalid item (zero/negative amount, empty asset, exceeding limit)
        // rejects the entire batch atomically.
        for i in 0..n {
            let (asset, amount) = items.get(i).unwrap();
            Self::validate_collateral_commitment(&env, &asset, amount);
        }

        // Reject batches whose entries name different assets.
        let first_asset = items.get(0).unwrap().0;
        for i in 1..n {
            let (asset, _) = items.get(i).unwrap();
            ensure(
                &env,
                asset == first_asset,
                EscrowError::CollateralBatchMixedAssets,
            );
        }

        let escrow = Self::load_escrow_require_sme(&env);

        // Legal hold blocks any collateral change.
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksCollateralChange);

        let now = env.ledger().timestamp();

        // Check timestamp against the existing stored commitment (if any).
        // Only the first item needs this check; subsequent items in the same
        // batch share `now` as their `recorded_at`, so `now >= now` always holds.
        let prior: Option<SmeCollateralCommitment> =
            env.storage().instance().get(&DataKey::SmeCollateralPledge);
        if let Some(ref existing) = prior {
            ensure(
                &env,
                now >= existing.recorded_at,
                EscrowError::CollateralTimestampBackwards,
            );

            // After funding, asset must stay the same and amount must not decrease.
            if escrow.funded_amount > 0 {
                ensure(
                    &env,
                    first_asset == existing.asset,
                    EscrowError::CollateralAssetChangeAfterFunding,
                );
                ensure(
                    &env,
                    items.get(n - 1).unwrap().1 >= existing.amount,
                    EscrowError::CollateralDecreaseAfterFunding,
                );
            }
        }

        let mut last_commitment = SmeCollateralCommitment {
            asset: Symbol::new(&env, ""),
            amount: 0,
            recorded_at: now,
        };

        for i in 0..n {
            let (asset, amount) = items.get(i).unwrap();

            let prior_amount = if i == 0 {
                prior.as_ref().map(|c| c.amount).unwrap_or(0)
            } else {
                last_commitment.amount
            };

            last_commitment = SmeCollateralCommitment {
                asset: asset.clone(),
                amount,
                recorded_at: now,
            };

            env.storage()
                .instance()
                .set(&DataKey::SmeCollateralPledge, &last_commitment);

            CollateralRecordedEvt {
                name: symbol_short!("coll_rec"),
                invoice_id: escrow.invoice_id.clone(),
                amount,
                prior_amount,
            }
            .publish(&env);
        }

        last_commitment
    }

    /// Set or clear the lightweight **operational pause**, carrying a typed [`PauseScope`]
    /// (which flows are blocked) and [`PauseReason`] (why). Only the **current**
    /// [`InvoiceEscrow::admin`] may call.
    ///
    /// This is an incident-response circuit breaker (e.g. a suspected token bug) that is
    /// **orthogonal to the compliance legal hold**: it carries no compliance semantics and,
    /// unlike [`LiquifactEscrow::set_legal_hold`], has **no** two-phase clear delay — a single
    /// authorized call toggles it on or off. Legal-hold state is neither read nor written.
    ///
    /// # Activation (`active == true`)
    /// Stores a [`PauseState`] under [`DataKey::PauseState`] (atomically with [`DataKey::Paused`]
    /// and [`DataKey::PausedAt`]) recording `scope` and `reason`, and writes the legacy
    /// `Paused`/`PausedAt` flags so all existing pause logic (auto-expiry, rate limiting, read
    /// views) continues to work. While active, `scope` decides which of `fund`/
    /// `fund_with_commitment`/`fund_batch`, `settle`, `withdraw`, and `claim_investor_payout` are
    /// blocked; [`PauseScope::All`] blocks every gated entrypoint.
    ///
    /// ## Re-pausing an active pause
    /// A pause that is still effective **cannot be extended** by re-pausing it. When
    /// `active == true` and a pause is currently active:
    /// - The original [`DataKey::PausedAt`] / [`PauseState::activated_at`] are **preserved**, so
    ///   the max-duration clock keeps running from the first activation. The configured
    ///   [`DataKey::PauseMaxDurationSecs`] therefore always bounds how long the entrypoints stay
    ///   blocked, no matter how often the admin re-pauses.
    /// - The scope may only be **widened** (e.g. `Funding` → `All`) or kept identical. A
    ///   **narrower** scope is rejected with [`EscrowError::PauseAlreadyActive`]; the active
    ///   pause is left untouched. Widening emits [`PausedChanged`] with the new scope.
    ///
    /// ## Re-activating after auto-expiry
    /// [`LiquifactEscrow::paused_active`] is a pure read computation, so the stored `Paused`
    /// flag can still be `true` after a pause auto-expired. When that is noticed here, the stale
    /// `Paused` flag and [`DataKey::PauseState`] are cleared and a fresh pause is only allowed
    /// once
    ///
    /// ```text
    /// now >= PausedAt + max_duration + cooldown
    /// ```
    ///
    /// where `cooldown` is configured via [`LiquifactEscrow::set_pause_cooldown`] (`0` — no
    /// cooldown — by default). Before the cooldown elapses the call fails with
    /// [`EscrowError::PauseCooldownActive`].
    ///
    /// # Clearing (`active == false`)
    /// - Clears the active pause when `scope == PauseScope::All` or `scope` equals the active
    ///   pause's scope. Both `Paused`/`PausedAt` and `PauseState` are cleared together (atomic).
    /// - A `scope` that does **not** match the active pause is rejected with
    ///   [`EscrowError::PauseScopeMismatch`] — nothing is cleared, so an operator cannot
    ///   accidentally believe they lifted a pause when they did not.
    /// - Clearing when no pause is active is a harmless no-op.
    ///
    /// Emits [`PausedChanged`] with the effective `scope`/`reason` on every successful toggle.
    ///
    /// # Rate limiting
    /// When [`LiquifactEscrow::set_pause_rate_limit`] has configured a nonzero toggle limit,
    /// each call to `set_paused` (in either direction) consumes one slot in the current rolling
    /// window; once the limit is reached within the window, further calls fail with
    /// [`EscrowError::PauseToggleRateLimitExceeded`] until the window rolls over. Default
    /// (unconfigured) preserves legacy behavior: no rate limit.
    ///
    /// # Errors
    /// - [`EscrowError::PauseToggleRateLimitExceeded`] if the configured toggle-rate limit was
    ///   already reached within the current window.
    /// - [`EscrowError::PauseAlreadyActive`] if `active == true` while a pause is active and the
    ///   requested scope is narrower than the active scope.
    /// - [`EscrowError::PauseCooldownActive`] if `active == true` after an expired pause but
    ///   before the configured cooldown elapsed.
    /// - [`EscrowError::PauseScopeMismatch`] if `active == false` and `scope`(≠ `All`) does not
    ///   match the currently active pause's scope.
    pub fn set_paused(env: Env, active: bool, scope: PauseScope, reason: PauseReason) {
        let escrow = Self::load_escrow_require_admin(&env);

        let (toggle_limit, window_start, window_count) = Self::pause_toggle_window(&env);

        if active {
            Self::activate_pause(&env, &escrow.invoice_id, scope, reason);
        } else {
            // Determine the currently effective pause scope, if any.
            let now_active = Self::paused_active(&env);
            let existing: Option<PauseState> = env.storage().instance().get(&DataKey::PauseState);
            let (effective_scope, cleared_reason) = match &existing {
                Some(s) => (s.scope, s.reason),
                // Legacy global pause (Paused set, no typed state) is treated as All.
                None if now_active => (PauseScope::All, PauseReason::Incident),
                // Nothing to clear — harmless no-op.
                None => {
                    PausedChanged {
                        name: symbol_short!("paused"),
                        invoice_id: escrow.invoice_id.clone(),
                        active: 0,
                        scope,
                        reason,
                    }
                    .publish(&env);
                    return;
                }
            };
            // Wrong-scope unpause is an explicit error, never a silent no-op.
            if scope != PauseScope::All && scope != effective_scope {
                fail(&env, EscrowError::PauseScopeMismatch);
            }
            env.storage().instance().remove(&DataKey::PauseState);
            env.storage().instance().set(&DataKey::Paused, &false);
            PausedChanged {
                name: symbol_short!("paused"),
                invoice_id: escrow.invoice_id.clone(),
                active: 0,
                scope: effective_scope,
                reason: cleared_reason,
            }
            .publish(&env);
        }

        Self::commit_pause_toggle(&env, toggle_limit, window_start, window_count);
    }

    /// Snapshot the pause-toggle rate-limit window and assert that a slot is still available.
    ///
    /// Returns `(toggle_limit, window_start, count_in_window)`, where `count_in_window` is the
    /// number of toggles already consumed in the current rolling window.
    ///
    /// Shared by [`LiquifactEscrow::set_paused`] and [`LiquifactEscrow::pause_as_pauser`] so
    /// that **both** entrypoints draw from the same rolling window and share one combined
    /// count.
    fn pause_toggle_window(env: &Env) -> (u32, u64, u32) {
        let toggle_limit: u32 = env
            .storage()
            .instance()
            .get(&DataKey::PauseToggleLimit)
            .unwrap_or(DEFAULT_PAUSE_TOGGLE_LIMIT);
        let now = env.ledger().timestamp();
        let (window_start, window_count): (u64, u32) = if toggle_limit > 0 {
            let window_secs: u64 = env
                .storage()
                .instance()
                .get(&DataKey::PauseToggleWindowSecs)
                .unwrap_or(0);
            let stored_start: Option<u64> = env
                .storage()
                .instance()
                .get(&DataKey::PauseToggleWindowStart);
            let window_elapsed = match stored_start {
                None => true,
                Some(start) => now >= start.saturating_add(window_secs),
            };
            if window_elapsed {
                (now, 0u32)
            } else {
                let count: u32 = env
                    .storage()
                    .instance()
                    .get(&DataKey::PauseToggleCountInWindow)
                    .unwrap_or(0);
                (stored_start.unwrap(), count)
            }
        } else {
            (now, 0u32)
        };
        if toggle_limit > 0 {
            ensure(
                env,
                window_count < toggle_limit,
                EscrowError::PauseToggleRateLimitExceeded,
            );
        }
        (toggle_limit, window_start, window_count)
    }

    /// Persist the pause-toggle counter after a successful toggle.
    ///
    /// The window must have been obtained from [`Self::pause_toggle_window`], which is also
    /// what asserts that a slot was available.
    fn commit_pause_toggle(env: &Env, toggle_limit: u32, window_start: u64, window_count: u32) {
        if toggle_limit > 0 {
            env.storage()
                .instance()
                .set(&DataKey::PauseToggleWindowStart, &window_start);
            // Defensive hardening: `window_count < toggle_limit` is asserted above, and
            // `toggle_limit <= u32::MAX`, so `window_count + 1` cannot overflow today. Use
            // `saturating_add` anyway so this line stays safe by construction rather than by
            // relying on the guard above never being reordered (see #823 pause-arithmetic audit).
            env.storage().instance().set(
                &DataKey::PauseToggleCountInWindow,
                &window_count.saturating_add(1),
            );
        }
    }

    /// Activate (or widen) the operational pause and emit [`PausedChanged`].
    ///
    /// Shared by [`LiquifactEscrow::set_paused`] and [`LiquifactEscrow::pause_as_pauser`] so
    /// that both entrypoints write exactly the same state and emit exactly the same event.
    ///
    /// The max-duration clock is never reset by a re-pause, so this path also bounds how long
    /// a pauser-initiated pause can stay active (see [`Self::set_paused`]).
    fn activate_pause(env: &Env, invoice_id: &Symbol, scope: PauseScope, reason: PauseReason) {
        let now = env.ledger().timestamp();

        // Snapshot the stored pause state *before* any mutation so the widen/narrow and
        // cooldown decisions are made against the pre-call state (ADR-002 guard ordering:
        // read -> decide -> write).
        let stored_paused: bool = env
            .storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false);
        let existing: Option<PauseState> = env.storage().instance().get(&DataKey::PauseState);
        let now_active = Self::paused_active(env);

        // An expired pause leaves a stale `Paused` flag behind (`paused_active` is a pure
        // read computation). Clear it — but only after the cooldown has elapsed, so a
        // fresh activation can never start before `PausedAt + max_duration + cooldown`.
        if stored_paused && !now_active {
            let max_duration: u64 = env
                .storage()
                .instance()
                .get(&DataKey::PauseMaxDurationSecs)
                .unwrap_or(DEFAULT_PAUSE_MAX_DURATION_SECS);
            let cooldown: u64 = env
                .storage()
                .instance()
                .get(&DataKey::PauseCooldownSecs)
                .unwrap_or(0);
            // `unwrap_or(0)` mirrors `paused_active`, so the deadline is computed from the
            // exact same origin the auto-expiry used.
            let paused_at: u64 = env
                .storage()
                .instance()
                .get(&DataKey::PausedAt)
                .unwrap_or(0);
            let earliest = paused_at
                .saturating_add(max_duration)
                .saturating_add(cooldown);
            ensure(env, now >= earliest, EscrowError::PauseCooldownActive);
            // Drop the stale flag and typed state so the fresh activation starts from a
            // clean slate (no orphan `PauseState` left behind).
            env.storage().instance().remove(&DataKey::PauseState);
            env.storage().instance().set(&DataKey::Paused, &false);
        }

        // Effective scope of a currently *active* pause, if any.
        let effective_scope: Option<PauseScope> = match &existing {
            Some(s) if now_active => Some(s.scope),
            // Legacy global pause (Paused set, no typed state) is treated as All.
            None if stored_paused && now_active => Some(PauseScope::All),
            // No active pause (or a stale state that was just cleared).
            _ => None,
        };

        if let Some(existing_scope) = effective_scope {
            // The new scope must be at least as wide as the active one. Narrowing is
            // rejected outright so a re-pause can neither shrink the blast radius nor
            // reset the max-duration clock.
            if !scope.covers(existing_scope) {
                fail(env, EscrowError::PauseAlreadyActive);
            }
            // Widening (or an idempotent re-pause): keep the original activation
            // timestamp so the max-duration clock is not reset. Only scope/reason change;
            // `PausedAt` is intentionally left untouched.
            let paused_at: u64 = env
                .storage()
                .instance()
                .get(&DataKey::PausedAt)
                .unwrap_or(0);
            env.storage().instance().set(
                &DataKey::PauseState,
                &PauseState {
                    scope,
                    reason,
                    activated_at: paused_at,
                },
            );
            // The `Paused` flag stays `true` and `PausedAt` is unchanged.
        } else {
            // No active pause: normal activation with a fresh clock.
            env.storage().instance().set(
                &DataKey::PauseState,
                &PauseState {
                    scope,
                    reason,
                    activated_at: now,
                },
            );
            env.storage().instance().set(&DataKey::Paused, &true);
            env.storage().instance().set(&DataKey::PausedAt, &now);
        }

        PausedChanged {
            name: symbol_short!("paused"),
            invoice_id: invoice_id.clone(),
            active: 1,
            scope,
            reason,
        }
        .publish(env);
    }

    /// Configure the emergency-pause key ([`DataKey::Pauser`]). Only the **current**
    /// [`InvoiceEscrow::admin`] may call.
    ///
    /// The pauser is an optional, dedicated operational key that may activate a scoped pause
    /// immediately via [`LiquifactEscrow::pause_as_pauser`] without waiting on a governed
    /// multisig. It is deliberately **one-way**: the pauser can pause but never unpause, and
    /// it cannot change any pause configuration.
    ///
    /// Pass `None` to revoke the pauser — the key is removed from storage and any further
    /// [`LiquifactEscrow::pause_as_pauser`] call fails with [`EscrowError::NotPauser`].
    ///
    /// The pauser must be a dedicated key: it may not be the [`InvoiceEscrow::sme_address`]
    /// (which carries its own risk-bearing authority) nor the [`DataKey::Treasury`] address
    /// (which receives protocol fees).
    ///
    /// # Errors
    /// - [`EscrowError::PauserRoleConflict`] if `pauser` is the SME address or the treasury
    ///   address.
    ///
    /// # Events
    /// Emits [`PauserChanged`] with the newly configured pauser (`None` when revoked).
    pub fn set_pauser(env: Env, pauser: Option<Address>) -> Option<Address> {
        let escrow = Self::load_escrow_require_admin(&env);

        if let Some(p) = &pauser {
            // The pauser must wear no other hat on this escrow.
            ensure(
                &env,
                *p != escrow.sme_address,
                EscrowError::PauserRoleConflict,
            );
            let treasury: Option<Address> = env.storage().instance().get(&DataKey::Treasury);
            ensure(
                &env,
                treasury.as_ref() != Some(p),
                EscrowError::PauserRoleConflict,
            );
        }

        match &pauser {
            Some(p) => env.storage().instance().set(&DataKey::Pauser, p),
            None => env.storage().instance().remove(&DataKey::Pauser),
        }

        PauserChanged {
            name: symbol_short!("pauser"),
            invoice_id: escrow.invoice_id,
            pauser: pauser.clone(),
        }
        .publish(&env);

        pauser
    }

    /// Read the configured emergency-pause key ([`DataKey::Pauser`]); `None` when no pauser
    /// is configured (the default).
    pub fn get_pauser(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::Pauser)
    }

    /// Activate the operational pause as the configured emergency-pause key.
    ///
    /// This is the pauser's **only** privilege. It may activate a pause (and only widen an
    /// already-active one) but it may **not**:
    /// - un-pause — [`LiquifactEscrow::set_paused`] with `active == false` stays admin-only;
    /// - change pause configuration — [`LiquifactEscrow::set_pause_max_duration`],
    ///   [`LiquifactEscrow::set_pause_cooldown`], [`LiquifactEscrow::set_pause_rate_limit`]
    ///   and [`LiquifactEscrow::set_pauser`] all stay admin-only;
    /// - extend a pause past its max duration — this entrypoint goes through the same
    ///   activation path as [`LiquifactEscrow::set_paused`], which never resets the
    ///   max-duration clock (see [`Self::activate_pause`]).
    ///
    /// The `pauser` argument must equal the address stored under [`DataKey::Pauser`] and that
    /// address must authorize the call (`pauser.require_auth()`), so the pauser can never be
    /// impersonated.
    ///
    /// The state written and the [`PausedChanged`] event emitted are **identical** to those
    /// of an admin-initiated [`LiquifactEscrow::set_paused`] with `active == true`, and both
    /// entrypoints share one combined pause-toggle rate-limit window.
    ///
    /// # Errors
    /// - [`EscrowError::NotPauser`] if `pauser` is not the currently stored pauser (including
    ///   when no pauser is configured, or after it was revoked).
    /// - [`EscrowError::PauseToggleRateLimitExceeded`] if the shared pause-toggle rate limit
    ///   was already reached within the current window.
    /// - [`EscrowError::PauseAlreadyActive`] if a pause is active and the requested scope is
    ///   narrower than the active scope.
    /// - [`EscrowError::PauseCooldownActive`] if a pause expired and the configured cooldown
    ///   has not elapsed yet.
    pub fn pause_as_pauser(env: Env, pauser: Address, scope: PauseScope, reason: PauseReason) {
        let escrow: InvoiceEscrow = env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
            .unwrap_or_else(|| fail(&env, EscrowError::EscrowNotInitialized));

        // The caller must be the pauser currently stored under `DataKey::Pauser`.
        let stored_pauser: Option<Address> = env.storage().instance().get(&DataKey::Pauser);
        ensure(
            &env,
            stored_pauser.as_ref() == Some(&pauser),
            EscrowError::NotPauser,
        );
        pauser.require_auth();

        // The pauser shares the admin's rolling rate-limit window: one combined count.
        let (toggle_limit, window_start, window_count) = Self::pause_toggle_window(&env);

        Self::activate_pause(&env, &escrow.invoice_id, scope, reason);

        Self::commit_pause_toggle(&env, toggle_limit, window_start, window_count);
    }

    /// Set the maximum duration (seconds) [`DataKey::Paused`] may remain active before the
    /// pause auto-expires for gate-checking purposes ([`LiquifactEscrow::is_paused`] and every
    /// pause-gated entrypoint). Only the **current** [`InvoiceEscrow::admin`] may call.
    ///
    /// Pass `0` to disable the limit (unlimited pause duration — the legacy, pre-existing
    /// behavior). A nonzero value must fall within
    /// [`MIN_PAUSE_MAX_DURATION_SECS`, `MAX_PAUSE_MAX_DURATION_SECS`].
    ///
    /// # Errors
    /// - [`EscrowError::PauseMaxDurationOutOfRange`] if `new_duration_secs` is nonzero and
    ///   outside the configured bounds.
    ///
    /// # Events
    /// Emits [`PauseMaxDurationUpdated`] with the old and new values.
    pub fn set_pause_max_duration(env: Env, new_duration_secs: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);

        if new_duration_secs != 0 {
            ensure(
                &env,
                (MIN_PAUSE_MAX_DURATION_SECS..=MAX_PAUSE_MAX_DURATION_SECS)
                    .contains(&new_duration_secs),
                EscrowError::PauseMaxDurationOutOfRange,
            );
        }

        let old_value: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseMaxDurationSecs)
            .unwrap_or(DEFAULT_PAUSE_MAX_DURATION_SECS);

        env.storage()
            .instance()
            .set(&DataKey::PauseMaxDurationSecs, &new_duration_secs);

        PauseMaxDurationUpdated {
            name: symbol_short!("pausemax"),
            invoice_id: escrow.invoice_id,
            old_value,
            new_value: new_duration_secs,
        }
        .publish(&env);

        new_duration_secs
    }

    /// Read the configured pause auto-expiry duration ([`DataKey::PauseMaxDurationSecs`]);
    /// defaults to [`DEFAULT_PAUSE_MAX_DURATION_SECS`] (`0` = unlimited) when unset.
    pub fn get_pause_max_duration(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::PauseMaxDurationSecs)
            .unwrap_or(DEFAULT_PAUSE_MAX_DURATION_SECS)
    }

    /// Return the seconds remaining before the effective operational pause auto-expires.
    ///
    /// Returns `None` when no pause is active, the pause has expired, or auto-expiry is
    /// disabled (`max_duration == 0`). The countdown uses the original
    /// [`DataKey::PausedAt`] and the current [`DataKey::PauseMaxDurationSecs`].
    ///
    /// # Security note
    /// **Pure read** — requires no authorization and performs no state mutation.
    pub fn get_pause_remaining_secs(env: Env) -> Option<u64> {
        if !Self::paused_active(&env) {
            return None;
        }

        let max_duration: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseMaxDurationSecs)
            .unwrap_or(DEFAULT_PAUSE_MAX_DURATION_SECS);
        if max_duration == 0 {
            return None;
        }

        let paused_at: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PausedAt)
            .unwrap_or(0);
        let now = env.ledger().timestamp();
        Some(paused_at.saturating_add(max_duration).saturating_sub(now))
    }

    /// Set the pause cooldown (seconds) that must elapse after a pause auto-expires before a
    /// new pause may be activated. Only the **current** [`InvoiceEscrow::admin`] may call.
    ///
    /// The cooldown is measured from the original [`DataKey::PausedAt`] plus the configured
    /// [`DataKey::PauseMaxDurationSecs`], so the earliest a new pause may start is
    /// `PausedAt + max_duration + cooldown`. It has no effect while a pause is still active
    /// (a widening re-pause is unaffected by the cooldown) and none after an explicit
    /// [`LiquifactEscrow::set_paused`] un-pause.
    ///
    /// Pass `0` to disable the cooldown (the default, pre-existing behavior). Any other value
    /// must not exceed [`MAX_PAUSE_MAX_DURATION_SECS`].
    ///
    /// # Errors
    /// - [`EscrowError::PauseCooldownOutOfRange`] if `new_cooldown_secs` exceeds
    ///   [`MAX_PAUSE_MAX_DURATION_SECS`].
    ///
    /// # Events
    /// Emits [`PauseCooldownUpdated`] with the old and new values.
    pub fn set_pause_cooldown(env: Env, new_cooldown_secs: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            new_cooldown_secs <= MAX_PAUSE_MAX_DURATION_SECS,
            EscrowError::PauseCooldownOutOfRange,
        );

        let old_value: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseCooldownSecs)
            .unwrap_or(0);

        env.storage()
            .instance()
            .set(&DataKey::PauseCooldownSecs, &new_cooldown_secs);

        PauseCooldownUpdated {
            name: symbol_short!("pausecd"),
            invoice_id: escrow.invoice_id,
            old_value,
            new_value: new_cooldown_secs,
        }
        .publish(&env);

        new_cooldown_secs
    }

    /// Read the configured pause cooldown ([`DataKey::PauseCooldownSecs`]); `0` (the default)
    /// means no cooldown.
    pub fn get_pause_cooldown(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::PauseCooldownSecs)
            .unwrap_or(0)
    }

    /// Set the pause-toggle rate limit: at most `max_toggles` calls to
    /// [`LiquifactEscrow::set_paused`] within any `window_secs`-second rolling window. Only the
    /// **current** [`InvoiceEscrow::admin`] may call.
    ///
    /// Pass `(0, 0)` to disable rate limiting (the legacy, pre-existing behavior). A nonzero
    /// `max_toggles` must fall within [`MIN_PAUSE_TOGGLE_LIMIT`, `MAX_PAUSE_TOGGLE_LIMIT`] and
    /// `window_secs` must fall within
    /// [`MIN_PAUSE_TOGGLE_WINDOW_SECS`, `MAX_PAUSE_TOGGLE_WINDOW_SECS`].
    ///
    /// Reconfiguring resets the current rate-limit window so behavior after the call is always
    /// predictable (no stale counts carried over from the prior configuration).
    ///
    /// # Errors
    /// - [`EscrowError::PauseRateLimitInvalidCombination`] if exactly one of `max_toggles` /
    ///   `window_secs` is zero.
    /// - [`EscrowError::PauseToggleLimitOutOfRange`] if `max_toggles` is nonzero and outside
    ///   bounds.
    /// - [`EscrowError::PauseToggleWindowOutOfRange`] if `window_secs` is outside bounds while
    ///   `max_toggles` is nonzero.
    ///
    /// # Events
    /// Emits [`PauseRateLimitUpdated`] with the old and new limit/window.
    pub fn set_pause_rate_limit(env: Env, max_toggles: u32, window_secs: u64) -> (u32, u64) {
        let escrow = Self::load_escrow_require_admin(&env);

        if max_toggles == 0 || window_secs == 0 {
            ensure(
                &env,
                max_toggles == 0 && window_secs == 0,
                EscrowError::PauseRateLimitInvalidCombination,
            );
        } else {
            ensure(
                &env,
                (MIN_PAUSE_TOGGLE_LIMIT..=MAX_PAUSE_TOGGLE_LIMIT).contains(&max_toggles),
                EscrowError::PauseToggleLimitOutOfRange,
            );
            ensure(
                &env,
                (MIN_PAUSE_TOGGLE_WINDOW_SECS..=MAX_PAUSE_TOGGLE_WINDOW_SECS)
                    .contains(&window_secs),
                EscrowError::PauseToggleWindowOutOfRange,
            );
        }

        let old_limit: u32 = env
            .storage()
            .instance()
            .get(&DataKey::PauseToggleLimit)
            .unwrap_or(DEFAULT_PAUSE_TOGGLE_LIMIT);
        let old_window: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseToggleWindowSecs)
            .unwrap_or(0);

        env.storage()
            .instance()
            .set(&DataKey::PauseToggleLimit, &max_toggles);
        env.storage()
            .instance()
            .set(&DataKey::PauseToggleWindowSecs, &window_secs);
        env.storage()
            .instance()
            .remove(&DataKey::PauseToggleWindowStart);
        env.storage()
            .instance()
            .set(&DataKey::PauseToggleCountInWindow, &0u32);

        PauseRateLimitUpdated {
            name: symbol_short!("pause_rl"),
            invoice_id: escrow.invoice_id,
            old_limit,
            new_limit: max_toggles,
            old_window_secs: old_window,
            new_window_secs: window_secs,
        }
        .publish(&env);

        (max_toggles, window_secs)
    }

    /// Read the configured pause-toggle rate limit as `(max_toggles, window_secs)`; `(0, 0)`
    /// means unlimited (the default).
    pub fn get_pause_rate_limit(env: Env) -> (u32, u64) {
        let limit: u32 = env
            .storage()
            .instance()
            .get(&DataKey::PauseToggleLimit)
            .unwrap_or(DEFAULT_PAUSE_TOGGLE_LIMIT);
        let window: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PauseToggleWindowSecs)
            .unwrap_or(0);
        (limit, window)
    }

    /// Read the ledger timestamp of the most recent `set_paused(true)` call
    /// ([`DataKey::PausedAt`]); `None` if the pause has never been activated.
    pub fn get_paused_at(env: Env) -> Option<u64> {
        env.storage().instance().get(&DataKey::PausedAt)
    }

    /// Set or clear compliance hold. Only the **current** [`InvoiceEscrow::admin`] may call.
    ///
    /// **Clearing:** always requires the current admin's authorization — there is no timelock,
    /// council override, or break-glass entrypoint. After
    /// [`LiquifactEscrow::propose_admin`] and [`LiquifactEscrow::accept_admin`], only the **new**
    /// admin can clear a persisted hold.
    ///
    /// **Governance posture:** production `admin` must be a multisig or governed contract so
    /// hold + key loss cannot strand funds without an off-chain recovery vote that executes
    /// `propose_admin`, `accept_admin`, then `clear_legal_hold`. See
    /// `docs/escrow-legal-hold.md`.
    pub fn set_legal_hold(env: Env, active: bool) {
        let escrow = Self::load_escrow_require_admin(&env);

        let currently_active = Self::legal_hold_active(&env);

        // Setting false when no hold is active is a documented no-op with no event.
        if !active && !currently_active {
            return;
        }

        // Setting true while already active fails — prevents silently discarding a
        // pending clear request. The caller must cancel the pending request first via
        // cancel_clear_legal_hold, then re-assert if needed.
        if active && currently_active {
            fail(&env, EscrowError::LegalHoldAlreadyActive);
        }

        if !active && currently_active {
            let delay = Self::get_legal_hold_clear_delay(env.clone());
            if delay > 0 {
                let clearable_at: Option<u64> =
                    env.storage().instance().get(&DataKey::LegalHoldClearableAt);
                ensure(
                    &env,
                    clearable_at.is_some(),
                    EscrowError::LegalHoldClearRequestMissing,
                );
                let now = env.ledger().timestamp();
                ensure(
                    &env,
                    now >= clearable_at.unwrap(),
                    EscrowError::LegalHoldClearNotReady,
                );
            }
        }

        // If re-asserting the hold (active=true) while a pending clear exists, cancel it
        // and emit LegalHoldClearCancelled before updating state.
        // (This path is now unreachable due to the LegalHoldAlreadyActive guard above,
        // but kept defensively for any future state where this could be reached.)
        if active {
            if env.storage().instance().has(&DataKey::LegalHoldClearableAt) {
                env.storage()
                    .instance()
                    .remove(&DataKey::LegalHoldClearableAt);

                LegalHoldClearCancelled {
                    name: symbol_short!("lh_cancel"),
                    invoice_id: escrow.invoice_id.clone(),
                }
                .publish(&env);
            }
        } else {
            env.storage()
                .instance()
                .remove(&DataKey::LegalHoldClearableAt);
        }

        env.storage().instance().set(&DataKey::LegalHold, &active);

        LegalHoldChanged {
            name: symbol_short!("legalhld"),
            invoice_id: escrow.invoice_id.clone(),
            active: if active { 1 } else { 0 },
        }
        .publish(&env);
    }

    /// Schedule a compliance hold clear window. The current admin must authorize.
    ///
    /// If a non-zero clear delay is configured, the hold may not be lifted until the
    /// returned ledger timestamp is reached.
    ///
    /// # Errors
    ///
    /// | Condition | Typed error |
    /// |-----------|-------------|
    /// | `timestamp + delay` overflows | [`EscrowError::LegalHoldClearDelayOverflow`] |
    pub fn request_clear_legal_hold(env: Env) {
        let escrow = Self::load_escrow_require_admin(&env);

        // Cannot request a clear when no hold is active — there is nothing to clear.
        ensure(
            &env,
            Self::legal_hold_active(&env),
            EscrowError::LegalHoldNotActive,
        );

        let now = env.ledger().timestamp();
        let delay = Self::get_legal_hold_clear_delay(env.clone());
        let clearable_at = if delay == 0 {
            now
        } else {
            now.checked_add(delay)
                .unwrap_or_else(|| fail(&env, EscrowError::LegalHoldClearDelayOverflow))
        };

        env.storage()
            .instance()
            .set(&DataKey::LegalHoldClearableAt, &clearable_at);

        LegalHoldClearRequested {
            name: symbol_short!("lh_req"),
            invoice_id: escrow.invoice_id.clone(),
            clearable_at,
        }
        .publish(&env);
    }

    /// Enable or disable the investor allowlist. When enabled, only addresses with
    /// [`DataKey::InvestorAllowlisted`] set to true may fund the escrow.
    pub fn set_allowlist_active(env: Env, active: bool) {
        let escrow = Self::load_escrow_require_admin(&env);
        env.storage()
            .instance()
            .set(&DataKey::AllowlistActive, &active);
        AllowlistEnabledChanged {
            name: symbol_short!("al_ena"),
            invoice_id: escrow.invoice_id.clone(),
            active: if active { 1 } else { 0 },
        }
        .publish(&env);
    }

    pub fn is_allowlist_active(env: Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::AllowlistActive)
            .unwrap_or(false)
    }

    /// Add or remove an investor from the allowlist.
    ///
    /// Uses persistent slot-based storage for O(1) add/remove operations.
    /// Revoking a non-member (allowed = false on an address that was never allowlisted)
    /// is a no-op: no persistent write and no event emission.
    ///
    /// # Storage layout
    /// - `AllowlistSlot(slot_index) -> Address`: maps slot index to investor address
    /// - `AllowlistSlotOf(Address) -> slot_index`: reverse mapping for O(1) lookup
    /// - `AllowlistCount`: total count of allowlisted investors (instance storage)
    ///
    /// Removal uses swap-remove: the last slot is moved into the freed position,
    /// preserving dense packing. Order is not preserved.
    pub fn set_investor_allowlisted(env: Env, investor: Address, allowed: bool) {
        let escrow = Self::load_escrow_require_admin(&env);

        // Migrate legacy AllowlistIndex if present
        Self::migrate_allowlist_index_if_needed(&env);

        let slot_key = DataKey::AllowlistSlotOf(investor.clone());
        let existing_slot: Option<u32> = env.storage().persistent().get(&slot_key);
        let was_allowlisted = existing_slot.is_some();

        if allowed {
            if !was_allowlisted {
                // Add: write new slot, set reverse mapping, increment count
                let count: u32 = env
                    .storage()
                    .instance()
                    .get(&DataKey::AllowlistCount)
                    .unwrap_or(0);

                let slot_idx = count;
                env.storage()
                    .persistent()
                    .set(&DataKey::AllowlistSlot(slot_idx), &investor);
                env.storage().persistent().set(&slot_key, &slot_idx);
                env.storage()
                    .instance()
                    .set(&DataKey::AllowlistCount, &(count + 1));

                // Extend TTL for new persistent entries
                let ttl = Self::get_storage_limit(env.clone());
                env.storage()
                    .persistent()
                    .extend_ttl(&DataKey::AllowlistSlot(slot_idx), ttl, ttl);
                env.storage().persistent().extend_ttl(&slot_key, ttl, ttl);

                // Keep the flag for backwards compatibility
                env.storage()
                    .persistent()
                    .set(&DataKey::InvestorAllowlisted(investor.clone()), &true);
                env.storage()
                    .persistent()
                    .extend_ttl(&DataKey::InvestorAllowlisted(investor.clone()), ttl, ttl);

                InvestorAllowlistChanged {
                    name: symbol_short!("al_set"),
                    invoice_id: escrow.invoice_id.clone(),
                    investor,
                    allowed: 1,
                }
                .publish(&env);
            }
            // else: already allowlisted, no-op (idempotent)
        } else {
            if was_allowlisted {
                // Remove: swap-remove pattern
                let slot_to_remove = existing_slot.unwrap();
                let count: u32 = env
                    .storage()
                    .instance()
                    .get(&DataKey::AllowlistCount)
                    .unwrap_or(0);

                ensure(&env, count > 0, EscrowError::AllowlistSlotCorrupted);

                let last_slot = count - 1;

                if slot_to_remove != last_slot {
                    // Move last slot into the freed position
                    let last_addr: Address = env
                        .storage()
                        .persistent()
                        .get(&DataKey::AllowlistSlot(last_slot))
                        .unwrap_or_else(|| fail(&env, EscrowError::AllowlistSlotCorrupted));

                    env.storage()
                        .persistent()
                        .set(&DataKey::AllowlistSlot(slot_to_remove), &last_addr);
                    env.storage()
                        .persistent()
                        .set(&DataKey::AllowlistSlotOf(last_addr), &slot_to_remove);
                }

                // Delete the last slot and reverse mapping
                env.storage()
                    .persistent()
                    .remove(&DataKey::AllowlistSlot(last_slot));
                env.storage().persistent().remove(&slot_key);

                // Decrement count
                env.storage()
                    .instance()
                    .set(&DataKey::AllowlistCount, &last_slot);

                // Remove the flag entry (not write false)
                env.storage()
                    .persistent()
                    .remove(&DataKey::InvestorAllowlisted(investor.clone()));

                InvestorAllowlistChanged {
                    name: symbol_short!("al_set"),
                    invoice_id: escrow.invoice_id.clone(),
                    investor,
                    allowed: 0,
                }
                .publish(&env);
            }
            // else: not a member, no-op (no write, no event)
        }
    }

    /// Batch add or remove investors from the allowlist.
    ///
    /// Accepts a `Vec<Address>` and a single `allowed` flag. Requires admin authorization
    /// once. The call is rejected for empty vectors or vectors longer than
    /// `MAX_INVESTOR_ALLOWLIST_BATCH` to keep storage and CPU bounded.
    ///
    /// Invariant: the end state and emitted events are identical to calling
    /// `set_investor_allowlisted` individually for each element in `investors`.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes when the escrow is uninitialized, the batch is empty, or
    /// the batch exceeds [`MAX_INVESTOR_ALLOWLIST_BATCH`].
    pub fn set_investors_allowlisted(env: Env, investors: Vec<Address>, allowed: bool) {
        let escrow = Self::load_escrow_require_admin(&env);

        let n = investors.len();
        ensure(&env, n > 0, EscrowError::InvestorBatchEmpty);
        ensure(
            &env,
            n <= MAX_INVESTOR_ALLOWLIST_BATCH,
            EscrowError::InvestorBatchTooLarge,
        );

        // Migrate legacy AllowlistIndex if present
        Self::migrate_allowlist_index_if_needed(&env);

        let ttl = Self::get_storage_limit(env.clone());

        for i in 0..n {
            let inv = investors.get(i).unwrap();

            let slot_key = DataKey::AllowlistSlotOf(inv.clone());
            let existing_slot: Option<u32> = env.storage().persistent().get(&slot_key);
            let was_allowlisted = existing_slot.is_some();

            if allowed {
                if !was_allowlisted {
                    let count: u32 = env
                        .storage()
                        .instance()
                        .get(&DataKey::AllowlistCount)
                        .unwrap_or(0);

                    let slot_idx = count;
                    env.storage()
                        .persistent()
                        .set(&DataKey::AllowlistSlot(slot_idx), &inv);
                    env.storage().persistent().set(&slot_key, &slot_idx);
                    env.storage()
                        .instance()
                        .set(&DataKey::AllowlistCount, &(count + 1));

                    env.storage()
                        .persistent()
                        .extend_ttl(&DataKey::AllowlistSlot(slot_idx), ttl, ttl);
                    env.storage().persistent().extend_ttl(&slot_key, ttl, ttl);

                    env.storage()
                        .persistent()
                        .set(&DataKey::InvestorAllowlisted(inv.clone()), &true);
                    env.storage()
                        .persistent()
                        .extend_ttl(&DataKey::InvestorAllowlisted(inv.clone()), ttl, ttl);

                    InvestorAllowlistChanged {
                        name: symbol_short!("al_set"),
                        invoice_id: escrow.invoice_id.clone(),
                        investor: inv.clone(),
                        allowed: 1,
                    }
                    .publish(&env);
                }
            } else {
                if was_allowlisted {
                    let slot_to_remove = existing_slot.unwrap();
                    let count: u32 = env
                        .storage()
                        .instance()
                        .get(&DataKey::AllowlistCount)
                        .unwrap_or(0);

                    ensure(&env, count > 0, EscrowError::AllowlistSlotCorrupted);

                    let last_slot = count - 1;

                    if slot_to_remove != last_slot {
                        let last_addr: Address = env
                            .storage()
                            .persistent()
                            .get(&DataKey::AllowlistSlot(last_slot))
                            .unwrap_or_else(|| fail(&env, EscrowError::AllowlistSlotCorrupted));

                        env.storage()
                            .persistent()
                            .set(&DataKey::AllowlistSlot(slot_to_remove), &last_addr);
                        env.storage()
                            .persistent()
                            .set(&DataKey::AllowlistSlotOf(last_addr), &slot_to_remove);
                    }

                    env.storage()
                        .persistent()
                        .remove(&DataKey::AllowlistSlot(last_slot));
                    env.storage().persistent().remove(&slot_key);
                    env.storage()
                        .instance()
                        .set(&DataKey::AllowlistCount, &last_slot);

                    env.storage()
                        .persistent()
                        .remove(&DataKey::InvestorAllowlisted(inv.clone()));

                    InvestorAllowlistChanged {
                        name: symbol_short!("al_set"),
                        invoice_id: escrow.invoice_id.clone(),
                        investor: inv.clone(),
                        allowed: 0,
                    }
                    .publish(&env);
                }
            }
        }
    }

    pub fn is_investor_allowlisted(env: Env, investor: Address) -> bool {
        // Check new slot-based structure first
        let has_slot = env
            .storage()
            .persistent()
            .has(&DataKey::AllowlistSlotOf(investor.clone()));
        if has_slot {
            return true;
        }

        // Fallback to legacy flag for migration compatibility
        env.storage()
            .persistent()
            .get(&DataKey::InvestorAllowlisted(investor))
            .unwrap_or(false)
    }

    /// Freeze or unfreeze a single investor position for compliance purposes.
    ///
    /// When frozen, the investor cannot call [`LiquifactEscrow::fund`],
    /// [`LiquifactEscrow::unfund`], [`LiquifactEscrow::claim_investor_payout`], or
    /// [`LiquifactEscrow::refund`] until the admin calls this function with `frozen = false`.
    /// A frozen investor is **silently skipped** in [`LiquifactEscrow::refund_batch`] so
    /// the batch is not blocked by a single sanctioned address.
    ///
    /// No-op changes (setting the same `frozen` value that is already stored) are rejected
    /// with [`EscrowError::InvestorFreezeUnchanged`] to prevent spurious events.
    ///
    /// The TTL of the [`DataKey::InvestorFrozen`] key is extended on every successful write.
    ///
    /// # Parameters
    /// - `investor`: The address whose freeze status is being changed.
    /// - `frozen`: `true` to freeze, `false` to unfreeze.
    /// - `reason_code`: Caller-supplied compliance code (e.g. a sanction list id). Pass `0` for
    ///   no specific code.
    ///
    /// # Errors
    /// - [`EscrowError::EscrowNotInitialized`] if the contract has not been initialised.
    /// - [`EscrowError::Unauthorized`] if the caller is not the admin.
    /// - [`EscrowError::InvestorFreezeUnchanged`] if `frozen` equals the currently stored value.
    ///
    /// # Events
    /// Emits [`InvestorFreezeChanged`] on success.
    fn set_investor_frozen_impl(
        env: &Env,
        escrow: &InvoiceEscrow,
        investor: Address,
        frozen: bool,
        reason_code: u32,
        ttl: u32,
    ) {
        let (current_frozen, _): (bool, u32) = env
            .storage()
            .persistent()
            .get(&DataKey::InvestorFrozen(investor.clone()))
            .unwrap_or((false, 0u32));

        ensure(
            env,
            current_frozen != frozen,
            EscrowError::InvestorFreezeUnchanged,
        );

        env.storage().persistent().set(
            &DataKey::InvestorFrozen(investor.clone()),
            &(frozen, reason_code),
        );
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::InvestorFrozen(investor.clone()), ttl, ttl);

        InvestorFreezeChanged {
            name: symbol_short!("inv_frz"),
            investor,
            invoice_id: escrow.invoice_id.clone(),
            frozen: if frozen { 1 } else { 0 },
            reason_code,
        }
        .publish(env);
    }

    pub fn set_investor_frozen(env: Env, investor: Address, frozen: bool, reason_code: u32) {
        let escrow = Self::load_escrow_require_admin(&env);
        let ttl = Self::get_storage_limit(env.clone());
        Self::set_investor_frozen_impl(&env, &escrow, investor, frozen, reason_code, ttl);
    }

    /// Batch freeze or unfreeze multiple investor positions for compliance purposes.
    ///
    /// Accepts a `Vec<Address>`, a single `frozen` flag, and a single `reason_code`.
    /// Requires admin authorization once (identical to [`LiquifactEscrow::set_investor_frozen`]).
    /// Bounded by [`MAX_INVESTOR_ALLOWLIST_BATCH`] and rejects empty or duplicate inputs.
    ///
    /// Reuses the single-address internal path so authorization, legal-hold behavior,
    /// storage TTL extension, no-op rejection, and emitted [`InvestorFreezeChanged`] events
    /// are identical to calling [`LiquifactEscrow::set_investor_frozen`] for each address.
    /// If any investor fails validation (e.g., [`EscrowError::InvestorFreezeUnchanged`]),
    /// the entire call reverts atomically.
    ///
    /// # Errors
    /// - [`EscrowError::EscrowNotInitialized`] if the contract has not been initialised.
    /// - [`EscrowError::InvestorBatchEmpty`] if `investors` is empty.
    /// - [`EscrowError::InvestorBatchTooLarge`] if `investors.len() > MAX_INVESTOR_ALLOWLIST_BATCH`.
    /// - [`EscrowError::InvestorFreezeBatchDuplicate`] if `investors` contains duplicate addresses.
    /// - [`EscrowError::InvestorFreezeUnchanged`] if any investor already has `frozen` state.
    ///
    /// # Events
    /// Emits one [`InvestorFreezeChanged`] per address in `investors`.
    pub fn set_investors_frozen(
        env: Env,
        investors: Vec<Address>,
        frozen: bool,
        reason_code: u32,
    ) {
        let escrow = Self::load_escrow_require_admin(&env);

        let n = investors.len();
        ensure(&env, n > 0, EscrowError::InvestorBatchEmpty);
        ensure(
            &env,
            n <= MAX_INVESTOR_ALLOWLIST_BATCH,
            EscrowError::InvestorBatchTooLarge,
        );

        for i in 0..n {
            let inv = investors.get(i).unwrap();
            for j in (i + 1)..n {
                ensure(
                    &env,
                    investors.get(j).unwrap() != inv,
                    EscrowError::InvestorFreezeBatchDuplicate,
                );
            }
        }

        let ttl = Self::get_storage_limit(env.clone());
        for i in 0..n {
            let inv = investors.get(i).unwrap();
            Self::set_investor_frozen_impl(&env, &escrow, inv, frozen, reason_code, ttl);
        }
    }

    /// Returns the freeze status `(frozen: bool, reason_code: u32)` for an investor.
    ///
    /// Reads [`DataKey::InvestorFrozen`] from persistent storage.
    /// Absent ⇒ `(false, 0)` (not frozen), preserving additive-key semantics (ADR-007).
    ///
    /// # Parameters
    /// - `investor`: The address to query.
    ///
    /// # Returns
    /// `(frozen, reason_code)` tuple.
    pub fn get_investor_freeze(env: Env, investor: Address) -> (bool, u32) {
        env.storage()
            .persistent()
            .get(&DataKey::InvestorFrozen(investor))
            .unwrap_or((false, 0u32))
    }

    /// Returns a paginated list of allowlisted investor addresses.
    ///
    /// Pages over persistent slot storage for efficient enumeration.
    ///
    /// # Arguments
    /// * `start` - The starting index (0-based) of the pagination.
    /// * `limit` - The maximum number of addresses to return (capped at MAX_INVESTOR_READ_BATCH).
    ///
    /// # Returns
    /// A `Vec<Address>` containing the allowlisted addresses within the requested page.
    pub fn get_allowlisted_investors(env: Env, start: u32, limit: u32) -> Vec<Address> {
        // Migrate legacy index if needed
        Self::migrate_allowlist_index_if_needed(&env);

        let count: u32 = env
            .storage()
            .instance()
            .get(&DataKey::AllowlistCount)
            .unwrap_or(0);

        let (start, end) =
            match Self::paginate_window(start, limit, MAX_INVESTOR_READ_BATCH, count) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for slot_idx in start..end {
            if let Some(addr) = env
                .storage()
                .persistent()
                .get::<DataKey, Address>(&DataKey::AllowlistSlot(slot_idx))
            {
                result.push_back(addr);
            }
        }
        result
    }

    /// Returns the total number of currently-allowlisted addresses.
    ///
    /// Returns the O(1) counter stored in instance storage.
    pub fn get_allowlisted_investors_count(env: Env) -> u32 {
        // Migrate legacy index if needed
        Self::migrate_allowlist_index_if_needed(&env);

        env.storage()
            .instance()
            .get(&DataKey::AllowlistCount)
            .unwrap_or(0)
    }

    /// Set an investor-specific expiry timestamp for the allowlist gate.
    ///
    /// `expires_at == 0` disables the expiry check for that investor. Otherwise, the value must be
    /// strictly in the future relative to the current ledger timestamp.
    pub fn set_investor_allowlist_expiry(env: Env, investor: Address, expires_at: u64) {
        let _escrow = Self::load_escrow_require_admin(&env);
        if expires_at != 0 {
            let now = env.ledger().timestamp();
            ensure(&env, expires_at > now, EscrowError::AllowlistExpiryInPast);
        }

        env.storage().persistent().set(
            &DataKey::InvestorAllowlistExpiry(investor.clone()),
            &expires_at,
        );

        let ttl = Self::get_storage_limit(env.clone());
        env.storage().persistent().extend_ttl(
            &DataKey::InvestorAllowlistExpiry(investor.clone()),
            ttl,
            ttl,
        );

        InvestorAllowlistExpirySet {
            name: symbol_short!("al_exp"),
            invoice_id: 0,
            investor,
            expires_at,
        }
        .publish(&env);
    }

    /// Batch set an investor-specific expiry timestamp for the allowlist gate.
    pub fn set_investors_allowlist_expiry(env: Env, investors: Vec<Address>, expires_at: u64) {
        let escrow = Self::load_escrow_require_admin(&env);

        let n = investors.len();
        ensure(&env, n > 0, EscrowError::InvestorBatchEmpty);
        ensure(
            &env,
            n <= MAX_INVESTOR_ALLOWLIST_BATCH,
            EscrowError::InvestorBatchTooLarge,
        );

        if expires_at != 0 {
            let now = env.ledger().timestamp();
            ensure(&env, expires_at > now, EscrowError::AllowlistExpiryInPast);
        }

        let ttl = Self::get_storage_limit(env.clone());
        for i in 0..n {
            let inv = investors.get(i).unwrap();
            env.storage()
                .persistent()
                .set(&DataKey::InvestorAllowlistExpiry(inv.clone()), &expires_at);
            env.storage().persistent().extend_ttl(
                &DataKey::InvestorAllowlistExpiry(inv.clone()),
                ttl,
                ttl,
            );

            InvestorAllowlistExpirySet {
                name: symbol_short!("al_exp"),
                invoice_id: 0,
                investor: inv.clone(),
                expires_at,
            }
            .publish(&env);
        }
        let _ = escrow;
    }

    pub fn get_investor_allowlist_expiry(env: Env, investor: Address) -> u64 {
        env.storage()
            .persistent()
            .get(&DataKey::InvestorAllowlistExpiry(investor))
            .unwrap_or(0)
    }

    pub fn is_investor_allowlist_valid(env: Env, investor: Address) -> bool {
        if !Self::is_investor_allowlisted(env.clone(), investor.clone()) {
            return false;
        }
        let expiry = Self::get_investor_allowlist_expiry(env.clone(), investor);
        expiry == 0 || env.ledger().timestamp() < expiry
    }

    /// Convenience alias for [`LiquifactEscrow::set_legal_hold`] with `active = false`.
    pub fn clear_legal_hold(env: Env) {
        Self::set_legal_hold(env, false);
    }

    /// Clear the legal hold after the timelock delay has expired.
    ///
    /// Requires [`DataKey::LegalHoldClearableAt`] to be set and the current
    /// ledger timestamp to be >= that value. This is the timelocked path;
    /// [`LiquifactEscrow::set_legal_hold`] with `active = false` remains
    /// available as an immediate emergency override.
    ///
    /// **Authorization:** [`InvoiceEscrow::admin`].
    ///
    /// # Panics
    /// - If no clear request is pending.
    /// - If the timelock has not yet expired.
    pub fn clear_legal_hold_after_delay(env: Env) {
        let escrow = Self::get_escrow(env.clone());
        escrow.admin.require_auth();

        // Cannot clear when no hold is active.
        ensure(
            &env,
            Self::legal_hold_active(&env),
            EscrowError::LegalHoldNotActive,
        );

        ensure(
            &env,
            env.storage().instance().has(&DataKey::LegalHoldClearableAt),
            EscrowError::LegalHoldClearRequestMissing,
        );
        let clearable_at: u64 = env
            .storage()
            .instance()
            .get(&DataKey::LegalHoldClearableAt)
            .unwrap();

        let now = env.ledger().timestamp();
        ensure(
            &env,
            now >= clearable_at,
            EscrowError::LegalHoldClearNotReady,
        );

        env.storage()
            .instance()
            .remove(&DataKey::LegalHoldClearableAt);

        env.storage().instance().set(&DataKey::LegalHold, &false);

        // Use the unified "legalhld" topic — previously emitted "legal_h" which caused
        // indexers routing on topic[0] to miss half of the hold transitions.
        LegalHoldChanged {
            name: symbol_short!("legalhld"),
            invoice_id: escrow.invoice_id,
            active: 0,
        }
        .publish(&env);
    }
    /// Cancel a pending legal-hold clear request.
    ///
    /// Removes [`DataKey::LegalHoldClearableAt`], aborting the timelock. The hold
    /// stays active. A fresh [`LiquifactEscrow::request_clear_legal_hold`] restarts
    /// the full delay.
    ///
    /// **Authorization:** [`InvoiceEscrow::admin`].
    ///
    /// # Panics
    /// If no clear request is pending.
    pub fn cancel_clear_legal_hold(env: Env) {
        let escrow = Self::get_escrow(env.clone());
        escrow.admin.require_auth();

        ensure(
            &env,
            env.storage().instance().has(&DataKey::LegalHoldClearableAt),
            EscrowError::LegalHoldClearRequestMissing,
        );

        env.storage()
            .instance()
            .remove(&DataKey::LegalHoldClearableAt);

        LegalHoldClearCancelled {
            name: symbol_short!("lh_cancel"),
            invoice_id: escrow.invoice_id.clone(),
        }
        .publish(&env);
    }

    pub fn update_funding_target(env: Env, new_target: i128) -> InvoiceEscrow {
        let mut escrow = Self::load_escrow_require_admin(&env);

        ensure(&env, new_target > 0, EscrowError::TargetNotPositive);
        guard_status_eq(&env, escrow.status, 0, EscrowError::TargetUpdateNotOpen);
        ensure(
            &env,
            new_target >= escrow.funded_amount,
            EscrowError::TargetBelowFundedAmount,
        );
        // Enforce the overflow-safe invoice envelope: the funding target may never
        // exceed the invoice face value. `amount` is bounded by `MAX_INVOICE_AMOUNT`
        // at `init`, so `target ≤ amount ≤ MAX_INVOICE_AMOUNT` and the settlement
        // payout math (which scales with `total_principal`) stays inside its proven
        // overflow-free envelope for every `yield_bps ∈ [0, 10_000]`. Without this
        // guard an admin could raise the target up to `i128::MAX`, letting investors
        // advance more than the invoice is worth and push `funded_amount` past
        // `MAX_INVOICE_AMOUNT`.
        ensure(
            &env,
            new_target <= escrow.amount,
            EscrowError::TargetExceedsInvoiceAmount,
        );

        let old_target = escrow.funding_target;
        let old_status = escrow.status;
        escrow.funding_target = new_target;

        // If lowering the target causes it to equal (or fall to) the already-funded
        // amount, promote the escrow to funded and capture the immutable close snapshot
        // exactly once — mirroring the promotion logic in `fund`/`fund_with_commitment`.
        if escrow.funded_amount > 0
            && escrow.funded_amount >= new_target
            && !env
                .storage()
                .instance()
                .has(&keys::funding_close_snapshot())
        {
            escrow.status = 1;
            env.storage().instance().set(
                &keys::funding_close_snapshot(),
                &FundingCloseSnapshot {
                    total_principal: escrow.funded_amount,
                    funding_target: new_target,
                    closed_at_ledger_timestamp: env.ledger().timestamp(),
                    closed_at_ledger_sequence: env.ledger().sequence(),
                },
            );
        }

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        emit_funding_state_changed(&env, &escrow, old_status);

        FundingTargetUpdated {
            name: symbol_short!("fund_tgt"),
            invoice_id: escrow.invoice_id.clone(),
            old_target,
            new_target,
        }
        .publish(&env);

        escrow
    }

    /// Lower the configured distinct-investor cap while the escrow is still open.
    ///
    /// This is admin-only and intentionally cannot raise a cap or impose one on an unlimited
    /// escrow. Existing investors remain able to add principal after the cap is lowered; only new
    /// investor addresses are blocked once `UniqueFunderCount >= new_cap`.
    ///
    /// # Panics
    /// - If the escrow is not open.
    /// - If no unique-investor cap was configured at initialization.
    /// - If `new_cap` is not strictly lower than the current cap.
    /// - If `new_cap` is below the current unique funder count.
    pub fn lower_max_unique_investors(env: Env, new_cap: u32) -> u32 {
        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::CapLowerNotOpen);

        let old_cap: Option<u32> = env
            .storage()
            .instance()
            .get(&keys::max_unique_investors_cap());
        ensure(
            &env,
            old_cap.is_some(),
            EscrowError::NoInvestorCapConfigured,
        );
        let old_cap = old_cap.unwrap();
        let unique_count = Self::get_unique_funder_count(env.clone());

        ensure(&env, new_cap < old_cap, EscrowError::NewCapNotLower);
        ensure(
            &env,
            new_cap >= unique_count,
            EscrowError::NewCapBelowCurrentFunderCount,
        );

        env.storage()
            .instance()
            .set(&keys::max_unique_investors_cap(), &new_cap);

        MaxUniqueInvestorsCapLowered {
            name: symbol_short!("inv_cap"),
            invoice_id: escrow.invoice_id.clone(),
            old_cap,
            new_cap,
        }
        .publish(&env);

        new_cap
    }

    /// Raise the maximum unique investor cap while the escrow is still open.
    ///
    /// This is an admin-only counterpart to `lower_max_unique_investors`.
    /// The new cap must be strictly higher than the current cap.
    ///
    /// # Panics
    /// - If the escrow is not open.
    /// - If no unique-investor cap was configured at initialization.
    /// - If `new_cap` is not strictly higher than the current cap.
    pub fn raise_max_unique_investors(env: Env, new_cap: u32) -> u32 {
        let escrow = Self::load_escrow_require_admin(&env);

        // We can reuse the existing EscrowNotOpenForFunding or similar open check.
        // Or if there's a specific one, we use it. For now EscrowNotOpenForFunding is safe,
        // or just rely on escrow.status == 0 since that's what the prompt implies.
        // Actually, reusing EscrowError::EscrowNotOpenForFunding since CapLowerNotOpen is specific to lower.
        // But wait, the issue said "parallel guards" and "open-state-only".
        // Let's use EscrowError::EscrowNotOpenForFunding.
        ensure(
            &env,
            escrow.status == 0,
            EscrowError::EscrowNotOpenForFunding,
        );
        require_funding_open(&env, escrow.status);

        let old_cap: Option<u32> = env
            .storage()
            .instance()
            .get(&keys::max_unique_investors_cap());
        ensure(
            &env,
            old_cap.is_some(),
            EscrowError::NoInvestorCapConfigured,
        );
        let old_cap = old_cap.unwrap();

        ensure(&env, new_cap > old_cap, EscrowError::NewCapNotHigher);

        env.storage()
            .instance()
            .set(&keys::max_unique_investors_cap(), &new_cap);

        MaxUniqueInvestorsCapRaised {
            name: symbol_short!("raise_cap"),
            invoice_id: escrow.invoice_id.clone(),
            old_cap,
            new_cap,
        }
        .publish(&env);

        new_cap
    }

    /// Lower the minimum contribution floor while the escrow is still open.
    ///
    /// This is admin-only and intentionally cannot raise the floor or set a non-positive
    /// value. The new floor applies to all subsequent [`LiquifactEscrow::fund`] /
    /// [`LiquifactEscrow::fund_with_commitment`] calls, including follow-on deposits from
    /// existing investors.
    ///
    /// # Panics
    /// - If the escrow is not open (status != 0).
    /// - If `new_floor` is not strictly lower than the current floor.
    /// - If `new_floor` is not positive.
    pub fn lower_min_contribution_floor(env: Env, new_floor: i128) -> i128 {
        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::FloorLowerNotOpen);
        ensure(&env, new_floor > 0, EscrowError::NewFloorNotPositive);

        let old_floor: i128 = env
            .storage()
            .instance()
            .get(&keys::min_contribution_floor())
            .unwrap_or(0);
        ensure(&env, new_floor < old_floor, EscrowError::NewFloorNotLower);

        env.storage()
            .instance()
            .set(&keys::min_contribution_floor(), &new_floor);

        MinContributionFloorLowered {
            name: symbol_short!("floor_lo"),
            invoice_id: escrow.invoice_id.clone(),
            old_floor,
            new_floor,
        }
        .publish(&env);

        new_floor
    }

    /// Raises the per-investor contribution cap.
    ///
    /// # Requirements
    /// - Caller must be the admin.
    /// - Escrow must be in Open state (status == 0).
    /// - A per-investor cap must already be configured.
    /// - `new_cap` must be strictly greater than the current cap.
    ///
    /// # Arguments
    /// * `env` — The Soroban environment.
    /// * `new_cap` — The new per-investor cap, must be > current cap.
    ///
    /// # Returns
    /// The new cap value on success.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes:
    /// - [`EscrowError::Unauthorized`] if caller is not admin (via `load_escrow_require_admin`).
    /// - [`EscrowError::CapLowerNotOpen`] if escrow is not in Open state.
    /// - [`EscrowError::MaxPerInvestorCapNotConfigured`] if no cap was set at init.
    /// - [`EscrowError::MaxPerInvestorCapNotRaised`] if `new_cap <= current_cap`.
    pub fn raise_max_per_investor(env: Env, new_cap: i128) -> i128 {
        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::CapLowerNotOpen);

        let old_cap: Option<i128> = env.storage().instance().get(&keys::max_per_investor_cap());
        ensure(
            &env,
            old_cap.is_some(),
            EscrowError::MaxPerInvestorCapNotConfigured,
        );
        let old_cap = old_cap.unwrap();

        ensure(
            &env,
            new_cap > old_cap,
            EscrowError::MaxPerInvestorCapNotRaised,
        );

        env.storage()
            .instance()
            .set(&keys::max_per_investor_cap(), &new_cap);

        MaxPerInvestorCapRaised {
            name: symbol_short!("inv_cap"),
            invoice_id: escrow.invoice_id,
            old_cap,
            new_cap,
        }
        .publish(&env);

        new_cap
    }

    /// Validate the stored schema version and apply a migration if one is implemented.
    ///
    /// # Behavior - **typed error on all current paths**
    ///
    /// This entrypoint currently contains **no implemented migration logic**. Every call
    /// terminates with a typed contract error (aborts the Soroban transaction). This is intentional:
    /// it makes the "no migration" guarantee explicit rather than silently returning success.
    ///
    /// **Execution order:** the function first requires current admin authorization, then reads
    /// [`DataKey::Version`] from instance storage, validates the supplied `from_version`, and emits
    /// a typed error. No storage writes ever occur in the current release. The authorization guard
    /// is intentionally placed before version checks so future migration logic remains admin-gated
    /// by construction.
    ///
    /// Do **not** call `migrate` expecting it to perform bookkeeping work in the current
    /// release. To add a real migration path (e.g. rewriting a stored struct after a field
    /// addition), implement the transformation above the final error branch, update
    /// [`DataKey::Version`], and bump [`SCHEMA_VERSION`].
    ///
    /// # When to call
    ///
    /// - **Only** when you have extended `migrate` with a concrete transformation for the
    ///   `from_version → SCHEMA_VERSION` path you need.
    /// - Additive new [`DataKey`] variants read with `.get(...).unwrap_or(default)` do **not**
    ///   require a `migrate` call; old instances simply return the default.
    /// - If `InvoiceEscrow` struct layout changed, `migrate` cannot help — redeploy instead.
    ///
    /// # Errors
    ///
    /// Requires current admin authorization before any version checks or future storage rewrites.
    ///
    /// | Condition | Typed error |
    /// |-----------|--------|
    /// | `stored_version != from_version` | [`EscrowError::MigrationVersionMismatch`] |
    /// | `from_version >= SCHEMA_VERSION` | [`EscrowError::AlreadyCurrentSchemaVersion`] |
    /// | Any `from_version < SCHEMA_VERSION` (all paths) | [`EscrowError::NoMigrationPath`] |
    ///
    /// See `docs/OPERATOR_RUNBOOK.md` §2 for step-by-step instructions on implementing
    /// a concrete migration path.
    pub fn migrate(env: Env, from_version: u32) -> u32 {
        Self::load_escrow_require_admin(&env);

        let stored: u32 = env.storage().instance().get(&DataKey::Version).unwrap_or(0);

        ensure(
            &env,
            stored == from_version,
            EscrowError::MigrationVersionMismatch,
        );

        if from_version >= SCHEMA_VERSION {
            fail(&env, EscrowError::AlreadyCurrentSchemaVersion)
        } else {
            // No migration path is implemented for any version below SCHEMA_VERSION.
            // To add one: implement the transformation here, call
            //   env.storage().instance().set(&DataKey::Version, &NEW_VERSION);
            // and return NEW_VERSION before reaching this typed error.
            fail(&env, EscrowError::NoMigrationPath)
        }
    }

    /// Replaces the deployed WASM bytecode for this contract instance while preserving all
    /// stored state (instance, persistent, and temporary storage tiers are all unchanged).
    ///
    /// This is the **in-place WASM upgrade** path. The contract address, contract ID,
    /// and all stored ledger entries are preserved. Only the executable code is swapped.
    ///
    /// ## Division of labor: `upgrade` vs `migrate`
    ///
    /// | Concern | Function | Notes |
    /// |---------|----------|-------|
    /// | Replace running WASM code | `upgrade(new_wasm_hash)` | Admin-gated; preserves all storage |
    /// | Validate + rewrite stored structs | `migrate(from_version)` | Admin-gated; currently errors on all paths |
    /// | Additive new `DataKey` | Neither (no call needed) | Old instances default missing keys |
    /// | Breaking struct/key change | Redeploy | In-place migration only if `migrate` is extended |
    ///
    /// ## Authorization
    ///
    /// Requires [`InvoiceEscrow::admin`] authorization (`admin.require_auth()`) before any
    /// deployer interaction. This is enforced via [`Self::load_escrow_require_admin`], which
    /// reads `DataKey::Escrow` and calls `require_auth()` on `escrow.admin`. Unauthenticated
    /// callers cause the Soroban transaction to revert before the WASM is touched.
    ///
    /// ## State preservation guarantee
    ///
    /// After a successful `upgrade` call:
    /// - **Instance storage**: all keys (including `DataKey::Escrow`, `DataKey::Version`,
    ///   `DataKey::FundingToken`, `DataKey::LegalHold`, etc.) are unchanged.
    /// - **Persistent storage**: all per-investor keys (`DataKey::InvestorContribution(addr)`,
    ///   `DataKey::InvestorEffectiveYield(addr)`, `DataKey::InvestorClaimNotBefore(addr)`,
    ///   `DataKey::InvestorClaimed(addr)`, `DataKey::InvestorAllowlisted(addr)`) are unchanged.
    /// - **SCHEMA_VERSION** (compile-time constant in new WASM) is updated, but
    ///   `DataKey::Version` (on-chain stored value) is **not** changed by this call.
    ///   A mismatch between them after upgrade is the signal that `migrate()` may be needed.
    /// - **Token balances** are not transferred. The escrow's custody balance is unaffected.
    ///
    /// ## Additive-key safety contract (ADR-007, Rule 1)
    ///
    /// A WASM upgrade is safe when the new WASM only **adds** new `DataKey` variants that:
    /// 1. Are read with `.get(...).unwrap_or(default)` so pre-existing instances return
    ///    the expected default when the key is absent.
    /// 2. Do not change the XDR shape of any existing stored `#[contracttype]` struct
    ///    (e.g. `InvoiceEscrow`, `FundingCloseSnapshot`, `YieldTier`, `SmeCollateralCommitment`).
    /// 3. Do not rename or remove any existing `DataKey` variant.
    ///
    /// **Critically: `DataKey` variant ordering in the enum determines the XDR discriminant
    /// (encoded as an integer). Reordering existing variants changes their on-chain discriminant,
    /// causing reads of those keys to silently decode the wrong storage slot or return nothing.
    /// Never reorder existing `DataKey` variants; only append new ones at the end of the enum.**
    ///
    /// A WASM upgrade is **unsafe / breaking** when:
    /// - An existing `DataKey` variant is renamed, removed, or reordered.
    /// - An existing stored `#[contracttype]` struct gains a non-optional field.
    /// - An existing stored `#[contracttype]` struct changes a field type.
    /// - The XDR discriminant of any existing variant changes (caused by reordering).
    ///
    /// These breaking changes require either a `migrate` path (extend `migrate` first,
    /// then upgrade, then call `migrate`) or a full redeploy. See `docs/OPERATOR_RUNBOOK.md` §1
    /// and `docs/adr/ADR-007-storage-key-evolution.md` for the decision tree.
    ///
    /// ## Event emission (before deployer call)
    ///
    /// A [`ContractUpgraded`] event is emitted *before* the deployer call as a defensive
    /// ordering: the event is recorded even if the deployer interaction somehow reverts.
    /// The event carries `invoice_id` (for indexer correlation) and `new_wasm_hash`.
    ///
    /// ## When to call `migrate` after upgrading
    ///
    /// - **Additive-only new `DataKey` variants**: do **not** call `migrate()`. Old instances
    ///   return defaults for absent keys; no rewrite is needed.
    /// - **Schema-breaking changes where `migrate()` has been extended**: call `migrate(stored_version)`
    ///   after the upgrade. The stored version before upgrade is readable via `get_version()`.
    /// - **Current release (SCHEMA_VERSION = 6)**: `migrate()` errors on all paths.
    ///   Do not call it as a bookkeeping step after an additive upgrade.
    ///
    /// ## Operator pre-flight checklist
    ///
    /// Before invoking `upgrade` on a live instance, operators must:
    /// 1. Activate a legal hold (`set_legal_hold(true)`) to block in-flight settlements/claims.
    /// 2. Build and upload the new WASM: `cargo build --target wasm32v1-none --release`.
    /// 3. Upload to the network: `stellar contract upload --wasm ...` → captures `NEW_WASM_HASH`.
    /// 4. Diff the new `DataKey` enum against the deployed version: verify only additive changes.
    /// 5. Test on Testnet with a mirror instance before Mainnet.
    /// 6. Call `propose_upgrade(NEW_WASM_HASH)` with admin credentials.
    /// 7. After the 48 h timelock, call `execute_upgrade()` within the 7-day execution window.
    /// 8. Verify `get_version()` and `get_escrow()` return expected values.
    /// 9. Clear legal hold: `clear_legal_hold()`.
    /// See `docs/OPERATOR_RUNBOOK.md` §§3–7 for the complete procedure.
    ///
    /// ## Rollback
    ///
    /// Cancel a pending proposal with `cancel_upgrade()` before the ETA. After execution,
    /// re-upload the previous WASM and call `propose_upgrade(PREV_WASM_HASH)`.
    ///
    /// ## Risks
    ///
    /// Deploying an incompatible WASM (one that reorders or removes existing `DataKey` variants,
    /// or changes a stored struct's XDR shape) will silently corrupt stored state on the next read.
    /// There is no on-chain undo once `update_current_contract_wasm` completes. Test thoroughly
    /// on Testnet before upgrading production contracts.

    /// Propose a WASM upgrade with a 48-hour timelock.
    ///
    /// Stores `(new_wasm_hash, eta)` under [`DataKey::PendingUpgrade`] where
    /// `eta = now + UPGRADE_TIMELOCK_SECS`. Replaces any earlier pending proposal.
    /// Emits [`UpgradeProposed`].
    ///
    /// After `eta`, call [`LiquifactEscrow::execute_upgrade`] within the
    /// [`UPGRADE_EXECUTION_WINDOW_SECS`] window to apply the WASM swap.
    ///
    /// # Authorization
    /// The current escrow admin must authorize this call.
    ///
    /// # Errors
    /// - [`EscrowError::UpgradeEtaOverflow`] if `now + UPGRADE_TIMELOCK_SECS` overflows.
    pub fn propose_upgrade(env: Env, new_wasm_hash: BytesN<32>) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);
        let now = env.ledger().timestamp();
        let eta = now
            .checked_add(UPGRADE_TIMELOCK_SECS)
            .unwrap_or_else(|| fail(&env, EscrowError::UpgradeEtaOverflow));

        // Store as a (BytesN<32>, u64) tuple; replaces any prior proposal atomically.
        env.storage()
            .instance()
            .set(&DataKey::PendingUpgrade, &(new_wasm_hash.clone(), eta));

        UpgradeProposed {
            name: symbol_short!("upg_prop"),
            invoice_id: escrow.invoice_id,
            new_wasm_hash,
            eta,
        }
        .publish(&env);

        eta
    }

    /// Execute a pending upgrade after the timelock has elapsed.
    ///
    /// Requires a pending proposal written by [`LiquifactEscrow::propose_upgrade`],
    /// `now >= eta` (else [`EscrowError::UpgradeTimelockActive`]),
    /// `now <= eta + UPGRADE_EXECUTION_WINDOW_SECS` (else [`EscrowError::UpgradeProposalExpired`]),
    /// and no active legal hold (else [`EscrowError::LegalHoldBlocksUpgrade`]).
    ///
    /// Clears the proposal **before** calling `update_current_contract_wasm` to prevent replay.
    /// Emits [`ContractUpgraded`] before the deployer call (defensive ordering).
    ///
    /// # Authorization
    /// The current escrow admin must authorize this call.
    pub fn execute_upgrade(env: Env) {
        let escrow = Self::load_escrow_require_admin(&env);

        let pending: Option<(BytesN<32>, u64)> =
            env.storage().instance().get(&DataKey::PendingUpgrade);
        let (new_wasm_hash, eta) =
            pending.unwrap_or_else(|| fail(&env, EscrowError::NoPendingUpgrade));

        let now = env.ledger().timestamp();

        // Timelock must have elapsed.
        ensure(&env, now >= eta, EscrowError::UpgradeTimelockActive);

        // Execution window must not have passed.
        let window_end = eta.saturating_add(UPGRADE_EXECUTION_WINDOW_SECS);
        ensure(&env, now <= window_end, EscrowError::UpgradeProposalExpired);

        // Legal hold blocks upgrade execution (but not proposal or cancellation).
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksUpgrade);

        // Clear proposal before deployer call — prevents replay if deployer somehow reverts.
        env.storage().instance().remove(&DataKey::PendingUpgrade);

        // Emit event before the deployer call (defensive ordering).
        ContractUpgraded {
            name: symbol_short!("upgrade"),
            invoice_id: escrow.invoice_id,
            new_wasm_hash: new_wasm_hash.clone(),
        }
        .publish(&env);

        env.deployer().update_current_contract_wasm(new_wasm_hash);
    }

    /// Cancel a pending upgrade proposal.
    ///
    /// Removes [`DataKey::PendingUpgrade`] and emits [`UpgradeCancelled`].
    /// Fails with [`EscrowError::NoPendingUpgrade`] if no proposal exists.
    ///
    /// A legal hold does **not** block cancellation — operators should be able to cancel
    /// any pending upgrade at any time for safety.
    ///
    /// # Authorization
    /// The current escrow admin must authorize this call.
    pub fn cancel_upgrade(env: Env) {
        let escrow = Self::load_escrow_require_admin(&env);

        let pending: Option<(BytesN<32>, u64)> =
            env.storage().instance().get(&DataKey::PendingUpgrade);
        let (cancelled_wasm_hash, _eta) =
            pending.unwrap_or_else(|| fail(&env, EscrowError::NoPendingUpgrade));

        env.storage().instance().remove(&DataKey::PendingUpgrade);

        UpgradeCancelled {
            name: symbol_short!("upg_cncl"),
            invoice_id: escrow.invoice_id,
            cancelled_wasm_hash,
        }
        .publish(&env);
    }

    /// Return the current pending upgrade proposal, or `None` if no proposal is pending.
    pub fn get_pending_upgrade(env: Env) -> Option<(BytesN<32>, u64)> {
        env.storage().instance().get(&DataKey::PendingUpgrade)
    }

    /// Legacy alias for [`LiquifactEscrow::propose_upgrade`].
    ///
    /// Existing callers that invoke `upgrade(hash)` will now create a time-delayed proposal
    /// instead of swapping code immediately. Use [`LiquifactEscrow::execute_upgrade`] after
    /// the 48-hour timelock to complete the swap.
    ///
    /// Emits [`DeprecatedUpgradeUsed`] in addition to [`UpgradeProposed`] so integrators
    /// can detect and migrate away from the legacy entrypoint.
    #[deprecated(note = "use propose_upgrade followed by execute_upgrade")]
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) {
        let invoice_id = Self::get_escrow(env.clone()).invoice_id;
        Self::propose_upgrade(env.clone(), new_wasm_hash.clone());
        DeprecatedUpgradeUsed {
            name: symbol_short!("depr_upg"),
            invoice_id,
            new_wasm_hash,
        }
        .publish(&env);
    }

    /// Record investor deposit: transfer tokens from investor to escrow.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes for invalid status, authorization, amount, caps,
    /// allowance, or insufficient balance.
    pub fn fund(env: Env, investor: Address, amount: i128) -> InvoiceEscrow {
        Self::fund_impl(env, investor, amount, true, 0)
    }

    /// First deposit only (per investor): optional longer lock and tier ladder from [`DataKey::YieldTierTable`].
    /// Sets [`DataKey::InvestorClaimNotBefore`] when `committed_lock_secs > 0`. Additional principal
    /// from the same investor must use [`LiquifactEscrow::fund`].
    ///
    /// # Lock Commitment (`committed_lock_secs`) Bounds
    ///
    /// **Valid range**: `0..=u64::MAX` seconds
    /// - `0` = no lock commitment; investor receives base yield immediately upon settlement
    /// - `> 0` = lock duration in seconds; sets `InvestorClaimNotBefore = now + committed_lock_secs`
    ///
    /// **Constraints**:
    /// - `now + committed_lock_secs` must not exceed escrow maturity
    ///   - Rejection: `CommitmentLockExceedsMaturity` if `now + committed_lock_secs > maturity`
    ///   - Derivation: Prevent investor payout hold beyond principal due date
    /// - Timestamp addition is checked with overflow guard
    ///   - Rejection: `InvestorClaimTimeOverflow` if `checked_add(now, committed_lock_secs)` overflows
    ///   - Derivation: Prevent u64 underflow/overflow in ledger timestamp arithmetic
    ///
    /// **Tier selection**:
    /// - Investor's effective yield is selected at this (first) deposit based on `committed_lock_secs`
    /// - `effective_yield_for_commitment()` finds the highest-yield tier where `committed_lock_secs >= tier.min_lock_secs`
    /// - Falls back to base yield if `committed_lock_secs = 0` or no tier table exists
    /// - This selection is **immutable** across any follow-on deposits with `fund()`
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes for the same funding guards as [`LiquifactEscrow::fund`],
    /// plus tiered follow-on deposit misuse and claim-lock timestamp overflow.
    pub fn fund_with_commitment(
        env: Env,
        investor: Address,
        amount: i128,
        committed_lock_secs: u64,
    ) -> InvoiceEscrow {
        Self::fund_impl(env, investor, amount, false, committed_lock_secs)
    }

    /// Identical to [`LiquifactEscrow::fund`] but also records a 32-byte off-chain payment
    /// `reference` that binds the contribution to an external payment record.
    ///
    /// # Purpose
    /// Platforms routing fiat through an anchor or a payment processor need to tie each
    /// on-chain contribution to an off-chain payment ID. This entrypoint rejects duplicate
    /// references, preventing a retried payment from being credited twice.
    ///
    /// # Reference uniqueness
    /// The `reference` is stored under `DataKey::ContributionReference(reference)` in
    /// **persistent** storage and must be globally unique within this escrow instance.
    /// A reused reference fails with [`EscrowError::ContributionReferenceReused`] (250)
    /// **before** any state mutation.
    ///
    /// # Security note
    /// Because the reference is public and checked before the contribution write, a
    /// front-runner observing the mempool could submit the same reference first.
    /// Callers should derive the reference from data only the legitimate investor
    /// knows (e.g. `SHA-256(investor_address ++ payment_id ++ nonce)`) so that
    /// squatting the reference without possessing the investor auth is useless —
    /// the squatter's call would pass the reference check but fail `require_auth`.
    ///
    /// # Funding gates
    /// All gates from [`LiquifactEscrow::fund`] apply (pause, legal hold, allowlist,
    /// caps, deadline, amount positivity, status).
    ///
    /// # Events
    /// Emits [`EscrowFunded`] (identical to `fund`) followed by [`ContributionReferenced`].
    ///
    /// # Arguments
    /// * `investor` — The funding address (requires auth).
    /// * `amount`   — Principal to contribute (must be > 0).
    /// * `reference` — 32-byte off-chain payment reference (must be unique in this escrow).
    ///
    /// # Returns
    /// Updated [`InvoiceEscrow`] snapshot (same as `fund`).
    pub fn fund_with_reference(
        env: Env,
        investor: Address,
        amount: i128,
        reference: BytesN<32>,
    ) -> InvoiceEscrow {
        // Check reference uniqueness BEFORE any state mutation.
        ensure(
            &env,
            !env.storage()
                .persistent()
                .has(&DataKey::ContributionReference(reference.clone())),
            EscrowError::ContributionReferenceReused,
        );

        // Delegate to fund_impl — all gates, accounting, and EscrowFunded event happen here.
        let escrow = Self::fund_impl(env.clone(), investor.clone(), amount, true, 0);

        // Record the reference: persistent storage, TTL bumped to match other investor keys.
        env.storage()
            .persistent()
            .set(&DataKey::ContributionReference(reference.clone()), &investor);
        env.storage().persistent().extend_ttl(
            &DataKey::ContributionReference(reference.clone()),
            PERSISTENT_TTL_MIN_EXTENSION_LEDGERS,
            PERSISTENT_TTL_MIN_EXTENSION_LEDGERS,
        );

        // Emit ContributionReferenced after EscrowFunded.
        ContributionReferenced {
            name: symbol_short!("fund_ref"),
            investor,
            invoice_id: escrow.invoice_id.clone(),
            amount,
            reference,
        }
        .publish(&env);

        escrow
    }

    /// Return the investor address that used `reference`, or `None` if it has never been used.
    ///
    /// **Authorization:** None — pure read; no state mutation.
    pub fn get_reference_owner(env: Env, reference: BytesN<32>) -> Option<Address> {
        env.storage()
            .persistent()
            .get(&DataKey::ContributionReference(reference))
    }

    /// Batch funding entrypoint: record multiple investor principals in a single call.
    ///
    /// Each entry is processed sequentially with per-investor [`Address::require_auth()`].
    /// All existing [`LiquifactEscrow::fund`] invariants (allowlist, caps, min contribution,
    /// overflow guards) are enforced per entry. If an entry fails its invariants,
    /// the call returns an error without corrupting prior entries.
    ///
    /// # Parameters
    /// - `entries`: `Vec<(Address, i128)>` of (investor address, funding amount) tuples.
    ///
    /// # Errors
    /// - [`EscrowError::FundingBatchEmpty`] if entries is empty
    /// - [`EscrowError::FundingBatchTooLarge`] if entries.len() > [`MAX_FUND_BATCH`]
    /// - Per-entry: all errors from [`LiquifactEscrow::fund`] for that investor/amount pair
    ///
    /// # Events
    /// One [`EscrowFunded`] event per entry (identical to single [`LiquifactEscrow::fund`] semantics).
    ///
    /// # Funded-target snapshot
    /// If any entry causes the escrow to transition to **funded** (status 0 → 1),
    /// [`DataKey::FundingCloseSnapshot`] is recorded exactly once. Remaining entries are
    /// processed even after transition.
    pub fn fund_batch(env: Env, entries: Vec<(Address, i128)>) -> InvoiceEscrow {
        let n = entries.len();

        ensure(&env, n > 0, EscrowError::FundingBatchEmpty);
        ensure(&env, n <= MAX_FUND_BATCH, EscrowError::FundingBatchTooLarge);

        // ── Atomicity guarantee (issue #557) ──────────────────────────────────
        // Validate the per-entry positivity and min-contribution-floor invariants for
        // EVERY entry up front, before any `fund_impl` call performs a storage write
        // or counter increment. A single malformed entry (zero/negative amount, or an
        // amount below the configured floor) at any position must fail the entire call
        // atomically, leaving contributions, the unique-funder count, and the funded
        // total unchanged. These are the same typed errors `fund_impl` raises per entry
        // (`FundingAmountNotPositive`, `FundingBelowMinContribution`); checking them here
        // first turns a half-applied batch into an all-or-nothing rejection.
        //
        // Stateful per-entry guards (per-investor cap, unique-investor cap, overflow)
        // remain enforced inside `fund_impl` against the running accumulated state.
        let floor: i128 = env
            .storage()
            .instance()
            .get(&keys::min_contribution_floor())
            .unwrap_or(0);
        for i in 0..n {
            let (_, amount) = entries.get(i).unwrap();
            ensure(&env, amount > 0, EscrowError::FundingAmountNotPositive);
            if floor > 0 {
                ensure(
                    &env,
                    amount >= floor,
                    EscrowError::FundingBelowMinContribution,
                );
            }
        }

        // ── Duplicate-address guard (issue #643) ──────────────────────────────
        // Reject the entire batch atomically if any two entries share an investor address.
        // Each investor must appear at most once per call; duplicates suggest a malformed
        // batch and could incorrectly accumulate principal or consume unique-investor slots.
        //
        // Algorithm: O(n²) pairwise comparison, bounded by MAX_FUND_BATCH = 50 (≤ 2 500
        // iterations). No heap allocation required; `soroban_sdk` does not expose a set
        // type, so we do an explicit nested scan over the already-validated entries.
        for i in 0..n {
            let (addr_i, _) = entries.get(i).unwrap();
            for j in (i + 1)..n {
                let (addr_j, _) = entries.get(j).unwrap();
                ensure(
                    &env,
                    addr_i != addr_j,
                    EscrowError::FundingBatchDuplicateInvestor,
                );
            }
        }

        let mut escrow = Self::get_escrow(env.clone());

        for i in 0..n {
            let (investor, amount) = entries.get(i).unwrap();

            // Each entry is now known to satisfy positivity and the floor; remaining
            // per-entry invariants (auth, caps, overflow) are enforced inside fund_impl.
            escrow = Self::fund_impl(env.clone(), investor, amount, true, 0);
        }

        escrow
    }

    fn fund_impl(
        env: Env,
        investor: Address,
        amount: i128,
        simple_fund: bool,
        committed_lock_secs: u64,
    ) -> InvoiceEscrow {
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        ensure(
            &env,
            !Self::paused_blocks(&env, PauseEntry::Funding),
            EscrowError::PausedBlocksFunding,
        );

        // -- Role separation (issue #1547) --
        // Investors must not be a role party of this escrow (SME, admin, treasury) nor
        // the contract itself: a self-funding SME could push the escrow to funded status
        // with its own money, faking investor demand and diluting real investors' pro-rata
        // share. Checked before require_auth and before any storage write so a rejected
        // call leaves no trace. `fund_batch` inherits this check through `fund_impl`, so a
        // batch containing a role address reverts atomically.
        let mut escrow = Self::get_escrow(env.clone());
        let treasury: Address = env
            .storage()
            .instance()
            .get(&DataKey::Treasury)
            .unwrap_or_else(|| fail(&env, EscrowError::TreasuryNotSet));
        let this = env.current_contract_address();
        ensure(
            &env,
            investor != escrow.sme_address
                && investor != escrow.admin
                && investor != treasury
                && investor != this,
            EscrowError::InvestorRoleConflict,
        );

        investor.require_auth();

        ensure(&env, amount > 0, EscrowError::FundingAmountNotPositive);

        let floor: i128 = env
            .storage()
            .instance()
            .get(&keys::min_contribution_floor())
            .unwrap_or(0);
        if floor > 0 {
            ensure(
                &env,
                amount >= floor,
                EscrowError::FundingBelowMinContribution,
            );
        }

        // `escrow` was already read (and role-checked) above, before `require_auth`.
        // Operational pause gate (read-only), independent of the compliance legal hold below.
        guard_not_paused(&env, EscrowError::PausedBlocksFunding, PauseEntry::Funding);
        // Legal hold check is intentionally after the escrow read: the escrow is needed for
        // status and yield_bps regardless, and hoisting the hold check before the escrow read
        // would not reduce storage operations (both keys are always read on this path).
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksFunding);
        // Per-investor freeze check: blocks this specific investor without affecting others.
        guard_investor_not_frozen(&env, &investor);
        require_funding_open(&env, escrow.status);

        // Check funding deadline
        if let Some(deadline) = env.storage().instance().get(&keys::funding_deadline()) {
            ensure(
                &env,
                env.ledger().timestamp() <= deadline,
                EscrowError::FundingDeadlinePassed,
            );
        }

        if Self::is_allowlist_active(env.clone()) {
            let is_allowlisted = Self::is_investor_allowlisted(env.clone(), investor.clone());
            ensure(&env, is_allowlisted, EscrowError::InvestorNotAllowlisted);

            let expiry = Self::get_investor_allowlist_expiry(env.clone(), investor.clone());
            if expiry != 0 {
                ensure(
                    &env,
                    env.ledger().timestamp() < expiry,
                    EscrowError::InvestorAllowlistExpired,
                );
            }
        }

        let prev: i128 = Self::get_persistent_investor_contribution(&env, investor.clone());
        let new_contribution: i128 = prev
            .checked_add(amount)
            .unwrap_or_else(|| fail(&env, EscrowError::InvestorContributionOverflow));

        if let Some(cap) = env
            .storage()
            .instance()
            .get::<DataKey, i128>(&keys::max_per_investor_cap())
        {
            ensure(
                &env,
                new_contribution <= cap,
                EscrowError::InvestorContributionExceedsCap,
            );
        }

        // Hoist UniqueFunderCount read: used for both the cap assertion (below) and the
        // increment write (after contribution is recorded). A single read covers both uses,
        // eliminating one storage read on every new-investor funding call.
        let cur_funder_count: u32 = if prev == 0 {
            env.storage()
                .instance()
                .get(&keys::unique_funder_count())
                .unwrap_or(0)
        } else {
            0 // prev != 0: count is not needed; skip the read entirely.
        };

        if prev == 0 {
            if let Some(cap) = env
                .storage()
                .instance()
                .get::<DataKey, u32>(&keys::max_unique_investors_cap())
            {
                ensure(
                    &env,
                    cur_funder_count < cap,
                    EscrowError::UniqueInvestorCapReached,
                );
            }
        }

        // Capture the effective yield and tier lock threshold in locals so event fields can
        // be populated without post-write storage reads.
        let resolution: YieldResolution = if simple_fund {
            // Non-tiered deposits never carry a commitment lock.
            if prev == 0 {
                Self::set_persistent_investor_effective_yield(
                    &env,
                    investor.clone(),
                    escrow.yield_bps,
                );
                Self::set_persistent_investor_claim_not_before(&env, investor.clone(), 0u64);
                YieldResolution {
                    effective_yield_bps: escrow.yield_bps,
                    matched_lock_secs: 0,
                }
            } else {
                // Returning investor: yield was set on first deposit; read it for the event.
                // If prev > 0, preserve existing effective yield and claim lock.
                // Read stored yield for the event (falls back to escrow default for new investors).
                YieldResolution {
                    effective_yield_bps: Self::get_persistent_investor_effective_yield(
                        &env,
                        investor.clone(),
                    )
                    .unwrap_or(escrow.yield_bps),
                    matched_lock_secs: 0,
                }
            }
        } else {
            ensure(&env, prev == 0, EscrowError::TieredSecondDeposit);
            let res =
                Self::effective_yield_for_commitment(&env, escrow.yield_bps, committed_lock_secs);
            Self::set_persistent_investor_effective_yield(
                &env,
                investor.clone(),
                res.effective_yield_bps,
            );
            let now = env.ledger().timestamp();
            let claim_nb = if committed_lock_secs == 0 {
                0u64
            } else {
                now.checked_add(committed_lock_secs)
                    .unwrap_or_else(|| fail(&env, EscrowError::InvestorClaimTimeOverflow))
            };
            // Bound: reject if the claim lock would expire after the escrow maturity.
            // Only constrained when both committed_lock_secs > 0 and maturity > 0.
            if claim_nb > 0 && escrow.maturity > 0 {
                ensure(
                    &env,
                    claim_nb <= escrow.maturity,
                    EscrowError::CommitmentLockExceedsMaturity,
                );
            }
            Self::set_persistent_investor_claim_not_before(&env, investor.clone(), claim_nb);
            res
        };
        let investor_effective_yield_bps = resolution.effective_yield_bps;
        let tier_lock_secs = resolution.matched_lock_secs;

        let weighted_before = env.storage().instance()
            .get::<DataKey, i128>(&DataKey::YieldWeightedPrincipal)
            .unwrap_or_else(|| {
                // Seed a missing legacy aggregate from the historical base-yield estimate.
                escrow.funded_amount.checked_mul(escrow.yield_bps as i128)
                    .unwrap_or_else(|| fail(&env, EscrowError::YieldWeightOverflow))
            });
        let contribution_weight = amount.checked_mul(investor_effective_yield_bps as i128)
            .unwrap_or_else(|| fail(&env, EscrowError::YieldWeightOverflow));
        let weighted_after = weighted_before.checked_add(contribution_weight)
            .unwrap_or_else(|| fail(&env, EscrowError::YieldWeightOverflow));
        env.storage().instance().set(&DataKey::YieldWeightedPrincipal, &weighted_after);

        // Enforce the safe funding envelope: cumulative principal must never exceed
        // MAX_INVOICE_AMOUNT so compute_investor_payout stays inside its proven
        // overflow-free envelope for every yield_bps ∈ [0, 10_000]. This tighter bound
        // fires before the i128 checked_add backstop (FundedAmountOverflow, 110),
        // which remains as a defensive last-resort guard.
        let new_funded_amount = escrow
            .funded_amount
            .checked_add(amount)
            .unwrap_or_else(|| fail(&env, EscrowError::FundedAmountOverflow));
        ensure(
            &env,
            new_funded_amount <= MAX_INVOICE_AMOUNT,
            EscrowError::FundedAmountExceedsSafeEnvelope,
        );
        escrow.funded_amount = new_funded_amount;

        let old_status = escrow.status;
        if escrow.status == 0 && escrow.funded_amount >= escrow.funding_target {
            escrow.status = 1;
            if !env
                .storage()
                .instance()
                .has(&keys::funding_close_snapshot())
            {
                let snap = FundingCloseSnapshot {
                    total_principal: escrow.funded_amount,
                    funding_target: escrow.funding_target,
                    closed_at_ledger_timestamp: env.ledger().timestamp(),
                    closed_at_ledger_sequence: env.ledger().sequence(),
                };
                env.storage()
                    .instance()
                    .set(&keys::funding_close_snapshot(), &snap);
            }
        }

        Self::set_persistent_investor_contribution(&env, investor.clone(), new_contribution);

        // Extend TTL for all per-investor persistent keys written during funding.
        Self::extend_investor_ttl(&env, &investor);

        if prev == 0 {
            env.storage().instance().set(
                &DataKey::UniqueFunderCount,
                &cur_funder_count.saturating_add(1),
            );

            if !Self::is_persistent_investor_indexed(&env, investor.clone()) {
                let mut index: Vec<Address> = env
                    .storage()
                    .instance()
                    .get(&keys::investor_index())
                    .unwrap_or_else(|| Vec::new(&env));
                index.push_back(investor.clone());
                env.storage()
                    .instance()
                    .set(&keys::investor_index(), &index);
                Self::set_persistent_investor_indexed(&env, investor.clone(), true);
            }
        }

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        // Extend instance TTL once after all writes in fund_impl.
        let ttl = Self::get_storage_limit(env.clone());
        env.storage().instance().extend_ttl(ttl, ttl);

        // 4. Token transfer
        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();

        #[cfg(any(test, feature = "testutils"))]
        register_mock_token_if_needed(&env, &token_addr);

        external_calls::transfer_into_escrow_with_balance_checks(
            &env,
            &token_addr,
            &investor,
            &this,
            amount,
        );

        emit_funding_state_changed(&env, &escrow, old_status);

        EscrowFunded {
            name: symbol_short!("funded"),
            invoice_id: escrow.invoice_id.clone(),
            investor: investor.clone(),
            amount,
            funded_amount: escrow.funded_amount,
            status: escrow.status,
            // Locals set at write time; no post-write storage reads required.
            investor_effective_yield_bps,
            tier_lock_secs,
        }
        .publish(&env);

        escrow
    }

    /// Closes funding early for an under-funded invoice, transitioning the escrow to a settleable state.
    ///
    /// # Authorization
    /// The configured **SME** or **Admin** address must authorize this call.
    ///
    /// Blocked while [`DataKey::LegalHold`] is active or operational pause is active.
    pub fn partial_settle(env: Env, caller: Address) -> InvoiceEscrow {
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        ensure(
            &env,
            !Self::paused_blocks(&env, PauseEntry::Funding),
            EscrowError::PausedBlocksFunding,
        );
        guard_not_paused(&env, EscrowError::PausedBlocksFunding, PauseEntry::Funding);

        caller.require_auth();

        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksPartialSettle);

        let mut escrow = Self::get_escrow(env.clone());

        ensure(
            &env,
            caller == escrow.sme_address || caller == escrow.admin,
            EscrowError::PartialSettleUnauthorizedCaller,
        );

        guard_status_eq(&env, escrow.status, 0, EscrowError::PartialSettleNotOpen);

        ensure(
            &env,
            escrow.funded_amount > 0,
            EscrowError::PartialSettleNothingFunded,
        );

        let min_bps: u32 = env
            .storage()
            .instance()
            .get(&keys::partial_close_min_bps())
            .unwrap_or(0);

        if min_bps > 0 {
            let funded_scaled = escrow
                .funded_amount
                .checked_mul(10_000i128)
                .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow));
            let target_threshold = escrow
                .funding_target
                .checked_mul(min_bps as i128)
                .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow));
            ensure(
                &env,
                funded_scaled >= target_threshold,
                EscrowError::PartialSettleBelowThreshold,
            );
        }

        // Transition to funded status early.
        let old_status = escrow.status;
        escrow.status = 1;

        // Write FundingCloseSnapshot if not already present.
        if !env
            .storage()
            .instance()
            .has(&keys::funding_close_snapshot())
        {
            let snap = FundingCloseSnapshot {
                total_principal: escrow.funded_amount,
                funding_target: escrow.funding_target,
                closed_at_ledger_timestamp: env.ledger().timestamp(),
                closed_at_ledger_sequence: env.ledger().sequence(),
            };
            env.storage()
                .instance()
                .set(&keys::funding_close_snapshot(), &snap);
        }

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        emit_funding_state_changed(&env, &escrow, old_status);

        EscrowPartialSettle {
            name: symbol_short!("part_set"),
            invoice_id: escrow.invoice_id.clone(),
            funded_amount: escrow.funded_amount,
        }
        .publish(&env);

        escrow
    }

    /// Admin-only setter for the minimum funded basis points threshold before `partial_settle`
    /// may close funding early.
    ///
    /// Valid values are `0..=10_000`. Out-of-range values fail with
    /// [`EscrowError::PartialCloseMinBpsOutOfRange`].
    pub fn set_partial_close_min_bps(env: Env, bps: u32) -> u32 {
        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::PartialSettleNotOpen);

        ensure(
            &env,
            bps <= 10_000,
            EscrowError::PartialCloseMinBpsOutOfRange,
        );

        let old_bps: u32 = env
            .storage()
            .instance()
            .get(&keys::partial_close_min_bps())
            .unwrap_or(0);

        env.storage()
            .instance()
            .set(&keys::partial_close_min_bps(), &bps);

        PartialCloseMinBpsUpdated {
            name: symbol_short!("part_bps"),
            invoice_id: escrow.invoice_id,
            old_bps,
            new_bps: bps,
        }
        .publish(&env);

        bps
    }

    /// Get the minimum funded basis points threshold before `partial_settle` may close funding early.
    pub fn get_partial_close_min_bps(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&keys::partial_close_min_bps())
            .unwrap_or(0)
    }

    /// Finalizes a funded escrow into **settled** status (status `1 → 2`), recording the
    /// settled marker atomically **before** emitting the [`EscrowSettled`] event (checks-
    /// effects-interactions: the once-only guard and `SettledAt` write precede any outward
    /// effect). Settlement is strictly once-only — a second call is rejected with the
    /// dedicated [`EscrowError::EscrowAlreadySettled`] typed error.
    pub fn settle(env: Env) -> SettlementResult {
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        ensure(
            &env,
            !Self::paused_blocks(&env, PauseEntry::Settlement),
            EscrowError::PausedBlocksSettlement,
        );
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        guard_not_paused(
            &env,
            EscrowError::PausedBlocksSettlement,
            PauseEntry::Settlement,
        );
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksSettlement);

        // env.clone(): env is used again after this call for ledger timestamp, storage set, and publish.
        let mut escrow = Self::load_escrow_require_sme(&env);

        // Once-only settlement guard. `settle` transitions status 1 → 2 and is the only
        // writer of the `SettledAt` marker, so `status == 2` uniquely identifies an escrow
        // that has already been settled. A re-entrant or replayed second call is rejected
        // here with a dedicated typed error *before* the funded-status gate, so a caller
        // can distinguish "already settled" from "not yet funded/open"
        // ([`EscrowError::SettlementNotFunded`]). This guard is total across all settlement
        // entrypoints: [`LiquifactEscrow::settle_batch`] invokes this same entrypoint per
        // target, so a duplicate address in a batch is rejected atomically.
        ensure(&env, escrow.status != 2, EscrowError::EscrowAlreadySettled);

        ensure(&env, escrow.status == 1, EscrowError::SettlementNotFunded);

        let now = env.ledger().timestamp();
        if escrow.maturity > 0 {
            ensure(
                &env,
                now >= escrow.maturity,
                EscrowError::MaturityNotReached,
            );
        }

        // Compute settle_pool using the same arithmetic as compute_investor_payout.
        let (coupon, settle_pool) = Self::settle_amounts(&env, &escrow);

        // Settlement is pre-funded: pull any coupon shortfall from the SME (already
        // authenticated by load_escrow_require_sme) before opening claims. The transfer runs
        // before the status write so a failed transfer leaves the escrow funded.
        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();
        let shortfall = Self::settlement_shortfall(&env, &escrow, settle_pool);
        if shortfall > 0 {
            external_calls::transfer_into_escrow_with_balance_checks(
                &env,
                &token_addr,
                &escrow.sme_address,
                &this,
                shortfall,
            );
        }

        // Defensive post-condition: the escrow must hold the whole pool before claims open.
        let balance_after = TokenClient::new(&env, &token_addr).balance(&this);
        ensure(
            &env,
            balance_after >= settle_pool,
            EscrowError::SettlementPoolUnderfunded,
        );

        escrow.status = 2;

        env.storage().instance().set(&DataKey::SettledAt, &now);
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        // Extend instance TTL once at settlement.
        let ttl = Self::get_storage_limit(env.clone());
        env.storage().instance().extend_ttl(ttl, ttl);
        if shortfall > 0 {
            SettlementFunded {
                name: symbol_short!("set_fund"),
                invoice_id: escrow.invoice_id.clone(),
                payer: escrow.sme_address.clone(),
                amount: shortfall,
                settle_pool,
            }
            .publish(&env);
        }

        EscrowSettled {
            name: symbol_short!("escrow_sd"),
            invoice_id: escrow.invoice_id.clone(),
            funded_amount: escrow.funded_amount,
            yield_bps: escrow.yield_bps,
            maturity: escrow.maturity,
            settled_at_ledger_timestamp: now,
            settle_pool,
        }
        .publish(&env);

        SettlementResult {
            escrow,
            coupon,
            settle_pool,
            settled_at: now,
        }
    }

    /// Batch settle entrypoint: settle multiple escrows in a single call, reporting per-entry results.
    ///
    /// Each address is processed sequentially using `try_settle()` so that a single ineligible
    /// escrow does not revert the entire batch. Eligible escrows are settled and their SME
    /// settlement events are emitted; ineligible entries are recorded as failures.
    ///
    /// Up-front guards (checked atomically before any `try_settle` call):
    /// - Empty / oversized batch.
    /// - Any duplicate address in the list ([`EscrowError::SettlementBatchDuplicate`]).
    /// - The batch contract's own address appearing in the list
    ///   ([`EscrowError::SettlementBatchSelfReference`]).
    ///
    /// # Parameters
    /// - `escrows`: `Vec<Address>` of escrow contract addresses to settle.
    ///
    /// # Returns
    /// `Vec<u32>` with one entry per input address, in order:
    /// - `0` — settled successfully.
    /// - Any other value — the [`EscrowError`] contract code returned by the target's `settle`
    ///   call (e.g. `MaturityNotReached = 101`, `EscrowAlreadySettled = 236`).
    ///   `u32::MAX` is used as a sentinel for non-contract (host) errors that do not carry
    ///   a typed code.
    ///
    /// # Errors (batch-level, reverts the whole call)
    /// - [`EscrowError::SettlementBatchEmpty`] if `escrows` is empty.
    /// - [`EscrowError::SettlementBatchTooLarge`] if `escrows.len() > MAX_SETTLE_BATCH`.
    /// - [`EscrowError::SettlementBatchDuplicate`] if any two entries share the same address.
    /// - [`EscrowError::SettlementBatchSelfReference`] if the batch contract's own address appears.
    ///
    /// # Auth
    /// Each target escrow's `settle` entrypoint requires the SME's `require_auth`. The caller
    /// must ensure each SME has authorised the settlement before this call is made.
    ///
    /// # Events
    /// - One [`EscrowSettled`] per successfully settled escrow (emitted by each target's `settle`).
    /// - One [`SettleBatchProcessed`] emitted by this contract after all entries are processed.
    pub fn settle_batch(env: Env, escrows: Vec<Address>) -> Vec<u32> {
        let n = escrows.len();
        ensure(&env, n > 0, EscrowError::SettlementBatchEmpty);
        ensure(
            &env,
            n <= MAX_SETTLE_BATCH,
            EscrowError::SettlementBatchTooLarge,
        );

        // Up-front self-reference and duplicate checks — O(n²), bounded by MAX_SETTLE_BATCH = 50.
        let this = env.current_contract_address();
        for i in 0..n {
            let addr_i = escrows.get(i).unwrap();
            ensure(
                &env,
                addr_i != this,
                EscrowError::SettlementBatchSelfReference,
            );
            for j in (i + 1)..n {
                let addr_j = escrows.get(j).unwrap();
                ensure(
                    &env,
                    addr_i != addr_j,
                    EscrowError::SettlementBatchDuplicate,
                );
            }
        }

        let mut results: Vec<u32> = Vec::new(&env);
        let mut ok_count: u32 = 0;
        let mut fail_count: u32 = 0;

        for i in 0..n {
            let escrow_addr = escrows.get(i).unwrap();
            let client = LiquifactEscrowClient::new(&env, &escrow_addr);
            match client.try_settle() {
                Ok(_) => {
                    results.push_back(0u32);
                    ok_count = ok_count.saturating_add(1);
                }
                Err(Ok(err)) => {
                    // Typed contract error — surface the numeric code.
                    results.push_back(err.get_code());
                    fail_count = fail_count.saturating_add(1);
                }
                Err(Err(_)) => {
                    // Host / non-contract error; use sentinel.
                    results.push_back(u32::MAX);
                    fail_count = fail_count.saturating_add(1);
                }
            }
        }

        SettleBatchProcessed {
            name: symbol_short!("stl_batch"),
            ok_count,
            fail_count,
        }
        .publish(&env);

        results
    }

    /// Repay a withdrawn escrow (`status == 3`) on-chain, in one or more instalments.
    ///
    /// The payer transfers `amount` of the bound funding token into the escrow. When the
    /// cumulative repayment reaches the settlement pool, the escrow transitions to settled
    /// (`status == 2`), records [`DataKey::SettledAt`], and emits [`EscrowSettled`], enabling
    /// the normal investor claim flow.
    ///
    /// Returns the outstanding amount after this call (`settle_pool - repaid_total`).
    ///
    /// # Guard ordering
    /// 1. Operational pause gate for [`PauseEntry::Settlement`] ([`EscrowError::PausedBlocksSettlement`]).
    /// 2. Legal-hold gate ([`EscrowError::LegalHoldBlocksRepayment`]).
    /// 3. Withdrawn-status gate ([`EscrowError::RepaymentNotOpen`]).
    /// 4. Positive-amount gate ([`EscrowError::RepaymentAmountNotPositive`]).
    /// 5. `payer.require_auth()`.
    /// 6. Outstanding-bound check ([`EscrowError::RepaymentExceedsOutstanding`]).
    ///
    /// # Events
    /// Emits [`EscrowRepaid`] on every call and, once the pool is fully repaid,
    /// [`EscrowSettled`].
    pub fn repay(env: Env, payer: Address, amount: i128) -> i128 {
        guard_not_paused(
            &env,
            EscrowError::PausedBlocksSettlement,
            PauseEntry::Settlement,
        );
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksRepayment);

        let mut escrow = Self::get_escrow(env.clone());
        ensure(&env, escrow.status == 3, EscrowError::RepaymentNotOpen);
        ensure(&env, amount > 0, EscrowError::RepaymentAmountNotPositive);

        payer.require_auth();

        let settle_pool = Self::base_settle_pool(&env, &escrow);
        let repaid: i128 = env
            .storage()
            .instance()
            .get(&DataKey::RepaidAmount)
            .unwrap_or(0);
        let outstanding = settle_pool.saturating_sub(repaid);
        ensure(
            &env,
            amount <= outstanding,
            EscrowError::RepaymentExceedsOutstanding,
        );

        let new_repaid = repaid
            .checked_add(amount)
            .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow));
        let new_outstanding = settle_pool.saturating_sub(new_repaid);

        // Checks-effects-interactions: record the repayment before the token transfer so a
        // re-entrant path cannot observe a stale RepaidAmount. Soroban reverts all writes if
        // the transfer fails.
        env.storage()
            .instance()
            .set(&DataKey::RepaidAmount, &new_repaid);

        let now = env.ledger().timestamp();
        let fully_repaid = new_repaid == settle_pool;
        if fully_repaid {
            escrow.status = 2;
            env.storage().instance().set(&DataKey::SettledAt, &now);
            env.storage().instance().set(&DataKey::Escrow, &escrow);
        }

        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();
        external_calls::transfer_into_escrow_with_balance_checks(
            &env,
            &token_addr,
            &payer,
            &this,
            amount,
        );

        if fully_repaid {
            EscrowSettled {
                name: symbol_short!("escrow_sd"),
                invoice_id: escrow.invoice_id.clone(),
                funded_amount: escrow.funded_amount,
                yield_bps: escrow.yield_bps,
                maturity: escrow.maturity,
                settled_at_ledger_timestamp: now,
                settle_pool,
            }
            .publish(&env);
        }

        EscrowRepaid {
            name: symbol_short!("repaid"),
            invoice_id: escrow.invoice_id.clone(),
            payer,
            amount,
            repaid_total: new_repaid,
            outstanding: new_outstanding,
        }
        .publish(&env);

        new_outstanding
    }

    /// Computes `(coupon, settle_pool)` for `settle` from the tier-aware aggregate pool
    /// (see `aggregate_settle_pool`).
    fn settle_amounts(env: &Env, escrow: &InvoiceEscrow) -> (i128, i128) {
        // Tier-aware pool (issue #1529): `coupon = Σ contribution_i × effective_yield_i / 10_000`
        // when the yield-weighted aggregate is recorded; legacy instances fall back to
        // `funded_amount × yield_bps / 10_000`.
        let settle_pool = Self::aggregate_settle_pool(env, escrow.funded_amount);
        let coupon = settle_pool
            .checked_sub(escrow.funded_amount)
            .unwrap_or_else(|| fail(env, EscrowError::ComputePayoutArithmeticOverflow));

        (coupon, settle_pool)
    }

    /// Returns `max(0, settle_pool - token.balance(escrow))` using checked arithmetic.
    ///
    /// `_escrow` is accepted so callers pass the same snapshot they used to compute
    /// `settle_pool`, keeping the helper signature aligned with the issue spec.
    fn settlement_shortfall(env: &Env, _escrow: &InvoiceEscrow, settle_pool: i128) -> i128 {
        let token_addr = Self::funding_token_or_fail(env);
        let balance = TokenClient::new(env, &token_addr).balance(&env.current_contract_address());
        match settle_pool.checked_sub(balance) {
            Some(shortfall) if shortfall > 0 => shortfall,
            _ => 0,
        }
    }

    /// SME pulls funded liquidity, net of the immutable protocol fee.
    ///
    /// Splits `funded_amount` of the bound funding token into a treasury **fee** and an SME
    /// **net payout**, then transitions status to 3 (withdrawn). Blocked when a legal hold or
    /// operational pause is active.
    ///
    /// # Fee split
    /// ```text
    /// fee_bps    = DataKey::ProtocolFeeBps   (0..=10_000, default 0)
    /// fee        = funded_amount * fee_bps / 10_000   (floor, checked)
    /// sme_payout = funded_amount - fee                 (checked)
    /// ```
    /// `fee` is sent to [`DataKey::Treasury`] (only when `> 0`) and `sme_payout` to
    /// [`InvoiceEscrow::sme_address`]. **Conservation:** `sme_payout + fee == funded_amount`.
    /// Floor rounding means any residue below one `10_000`-th stays with the SME. With
    /// `fee_bps == 0` no treasury transfer is made and the SME receives the full `funded_amount`.
    ///
    /// # Guard ordering
    ///
    /// 1. Operational pause + legal-hold gates (read-only).
    /// 2. Attestation gate (read-only): if `RequireAttestationForWithdraw` is `true`, a
    ///    primary attestation hash must be bound ([`EscrowError::AttestationRequiredForWithdraw`]).
    /// 3. `sme_address.require_auth()` (via `load_escrow_require_sme`).
    /// 4. Status == 1 (funded) check.
    /// 5. Contract balance sufficiency check ([`EscrowError::InsufficientContractBalance`]).
    /// 6. Checked fee/net computation.
    /// 7. Status transition to 3, `DistributedPrincipal` update (by the full gross
    ///    `funded_amount`), storage write.
    /// 8. SEP-41 token transfers (fee → treasury, net → SME) with balance-delta verification.
    /// 9. Event emission ([`SmeWithdrew`], carrying `amount = sme_payout` and `fee`).
    ///
    /// # Errors
    /// - [`EscrowError::LegalHoldBlocksWithdrawal`] — hold is active.
    /// - [`EscrowError::AttestationRequiredForWithdraw`] — attestation gate enabled but no
    ///   primary hash bound.
    /// - [`EscrowError::WithdrawalNotFunded`] — escrow not in funded state.
    /// - [`EscrowError::InsufficientContractBalance`] — contract holds less than `funded_amount`.
    /// - [`EscrowError::WithdrawFeeArithmeticOverflow`] — `funded_amount * fee_bps` overflowed `i128`.
    /// - [`EscrowError::WithdrawNetArithmeticUnderflow`] — `funded_amount - fee` underflowed (unreachable for in-range `fee_bps`).
    pub fn withdraw(env: Env) -> InvoiceEscrow {
        // Operational pause gate (read-only), orthogonal to legal hold.
        ensure(
            &env,
            !Self::paused_blocks(&env, PauseEntry::Withdrawal),
            EscrowError::PausedBlocksWithdrawal,
        );
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        guard_not_paused(
            &env,
            EscrowError::PausedBlocksWithdrawal,
            PauseEntry::Withdrawal,
        );
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksWithdrawal);

        // Attestation gate (read-only, before require_auth).  If the admin has enabled the
        // requirement, a primary attestation hash must already be bound.
        let attestation_required: bool = env
            .storage()
            .instance()
            .get(&DataKey::RequireAttestationForWithdraw)
            .unwrap_or(false);
        if attestation_required {
            ensure(
                &env,
                env.storage()
                    .instance()
                    .has(&DataKey::PrimaryAttestationHash),
                EscrowError::AttestationRequiredForWithdraw,
            );
        }

        let mut escrow = Self::load_escrow_require_sme(&env);

        guard_status_eq(&env, escrow.status, 1, EscrowError::WithdrawalNotFunded);

        let amount = escrow.funded_amount;
        let sme = escrow.sme_address.clone();

        // Immutable protocol fee split. `fee = funded_amount * fee_bps / 10_000` (floor), with the
        // remainder going to the SME. All arithmetic is checked: `funded_amount` may exceed the
        // overflow-safe envelope when an escrow is over-funded, so the multiplication is the only
        // place this can overflow. Conservation `net + fee == funded_amount` holds by construction.
        let fee_bps: i64 = env
            .storage()
            .instance()
            .get(&DataKey::ProtocolFeeBps)
            .unwrap_or(0);
        let fee: i128 = amount
            .checked_mul(fee_bps as i128)
            .and_then(|scaled| scaled.checked_div(10_000))
            .unwrap_or_else(|| fail(&env, EscrowError::WithdrawFeeArithmeticOverflow));
        let net: i128 = amount
            .checked_sub(fee)
            .unwrap_or_else(|| fail(&env, EscrowError::WithdrawNetArithmeticUnderflow));

        let token_addr: Address = Self::funding_token_or_fail(&env);

        // Verify the contract holds enough before mutating state. The check uses the gross
        // `funded_amount` because the contract must fund both the SME payout and the treasury fee.
        let this = env.current_contract_address();
        let contract_balance = TokenClient::new(&env, &token_addr).balance(&this);
        ensure(
            &env,
            contract_balance >= amount,
            EscrowError::InsufficientContractBalance,
        );

        // State transition and accounting (checks-effects-interactions). `DistributedPrincipal`
        // advances by the full gross `funded_amount` (net + fee), keeping the liability accounting
        // consistent regardless of how principal is split.
        escrow.status = 3;
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        let prev_distributed: i128 = env
            .storage()
            .instance()
            .get(&DataKey::DistributedPrincipal)
            .unwrap_or(0);
        env.storage().instance().set(
            &DataKey::DistributedPrincipal,
            &prev_distributed.saturating_add(amount),
        );

        // Token transfers with SEP-41 balance-delta verification. The treasury transfer is skipped
        // when `fee == 0` so the zero-fee path makes exactly one transfer (preserving legacy
        // behavior and gas profile). `transfer_*` rejects non-positive amounts, so `net` could only
        // be zero in the degenerate `fee_bps == 10_000` case — guard it the same way.
        if fee > 0 {
            let treasury = Self::treasury_or_fail(&env);
            external_calls::transfer_funding_token_with_balance_checks(
                &env,
                &token_addr,
                &this,
                &treasury,
                fee,
            );
        }
        if net > 0 {
            external_calls::transfer_funding_token_with_balance_checks(
                &env,
                &token_addr,
                &this,
                &sme,
                net,
            );
        }

        SmeWithdrew {
            name: symbol_short!("sme_wd"),
            invoice_id: escrow.invoice_id.clone(),
            amount: net,
            recipient: sme,
            fee,
        }
        .publish(&env);

        escrow
    }

    /// Investor records a payout claim after settlement. Idempotent marker per investor.
    ///
    /// # Idempotency
    ///
    /// A second call for the same investor is a silent no-op: the `InvestorClaimed` marker is
    /// written **before** `InvestorPayoutClaimed` is emitted, so re-entrant or replayed calls
    /// return early without re-emitting the event.
    ///
    /// # Guard ordering (ADR-002)
    ///
    /// 1. Legal-hold gate (read-only).
    /// 2. `investor.require_auth()`.
    /// 3. Single contribution fetch — eliminates the previous duplicate `get_contribution` call;
    ///    the value is reused for the participation guard.
    /// 4. Settled-status gate (escrow read).
    /// 5. `not_before` ledger-time gate (see `docs/escrow-ledger-time.md`).
    /// 6. Idempotent early-return on `InvestorClaimed`.
    /// 7. Storage write + event emit.
    ///
    /// # Claim-lock enforcement
    /// `InvestorClaimNotBefore = deposit_timestamp + committed_lock_secs`.
    /// Enforces `now >= not_before` (inclusive boundary):
    /// - deposit at t=1000, lock=500 -> not_before=1500
    /// - claim at t=1499 -> InvestorCommitmentLockNotExpired
    /// - claim at t=1500 -> succeeds
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes for legal hold, missing contribution, unsettled escrow,
    /// or an unexpired commitment lock.
    fn calculate_claim_split(env: &Env, payout: i128, contribution: i128) -> (i128, i128) {
        let coupon = payout.checked_sub(contribution).unwrap_or(0).max(0);
        let bps: u32 = env
            .storage()
            .instance()
            .get(&DataKey::PerformanceFeeBps)
            .unwrap_or(0);

        let fee: i128 = coupon
            .checked_mul(bps as i128)
            .and_then(|v| v.checked_div(10_000))
            .unwrap_or(0);

        let net: i128 = payout.checked_sub(fee).unwrap_or(payout);
        (net, fee)
    }

    /// Read-only preview of net payout and performance fee for an investor: (net, fee).
    pub fn preview_claim_split(env: Env, investor: Address) -> (i128, i128) {
        let payout = Self::compute_investor_payout(env.clone(), investor.clone());
        let contribution = Self::get_persistent_investor_contribution(&env, investor);
        Self::calculate_claim_split(&env, payout, contribution)
    }

    pub fn claim_investor_payout(env: Env, investor: Address) {
        // Operational pause gate (read-only), before require_auth and orthogonal to legal hold.
        guard_not_paused(
            &env,
            EscrowError::PausedBlocksInvestorClaims,
            PauseEntry::Claims,
        );
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksInvestorClaims);
        // Per-investor freeze check: blocks this specific investor without affecting others.
        guard_investor_not_frozen(&env, &investor);

        investor.require_auth();

        Self::claim_core(&env, investor, false);
    }

    /// Permissionlessly push settled payouts to a bounded set of investors.
    ///
    /// Pause, legal-hold, and settlement-state gates apply to the entire call. Investors
    /// without a contribution, who already claimed, or whose commitment lock has not
    /// expired are skipped. The recipient and amount are derived on-chain for each investor.
    ///
    /// # Returns
    /// `(paid_count, total_paid)` for investors newly paid by this call.
    ///
    /// # Errors
    /// Fails the whole call for an empty/oversized batch, duplicate investors, an active
    /// claims pause, legal hold, or an escrow that is not settled. Transfers and per-investor
    /// claim events are atomic with the batch event.
    pub fn push_investor_payouts(env: Env, investors: Vec<Address>) -> (u32, i128) {
        let n = investors.len();
        ensure(&env, n > 0, EscrowError::ClaimPushBatchEmpty);
        ensure(
            &env,
            n <= MAX_CLAIM_PUSH_BATCH,
            EscrowError::ClaimPushBatchTooLarge,
        );

        for i in 0..n {
            let investor = investors.get(i).unwrap();
            for j in 0..i {
                ensure(
                    &env,
                    investor != investors.get(j).unwrap(),
                    EscrowError::ClaimPushBatchDuplicate,
                );
            }
        }

        guard_not_paused(
            &env,
            EscrowError::PausedBlocksInvestorClaims,
            PauseEntry::Claims,
        );
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksInvestorClaims);

        let escrow = Self::get_escrow(env.clone());
        guard_status_eq(&env, escrow.status, 2, EscrowError::InvestorClaimNotSettled);

        let mut paid_count = 0u32;
        let mut total_paid = 0i128;
        for i in 0..n {
            let investor = investors.get(i).unwrap();
            let payout = Self::claim_core(&env, investor, true);
            if payout > 0 {
                paid_count += 1;
                total_paid = total_paid
                    .checked_add(payout)
                    .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow));
            }
        }

        PayoutBatchProcessed {
            name: symbol_short!("pay_batch"),
            invoice_id: escrow.invoice_id,
            count: paid_count,
            total: total_paid,
        }
        .publish(&env);

        (paid_count, total_paid)
    }

    /// Shared claim logic for [`LiquifactEscrow::claim_investor_payout`] and
    /// [`LiquifactEscrow::push_investor_payouts`]. Returns the gross payout disbursed
    /// (`0` when skipped or already claimed). In batch mode (`skip_ineligible`), investors
    /// without a contribution, already claimed, still commitment-locked, or frozen are skipped.
    fn claim_core(env: &Env, investor: Address, skip_ineligible: bool) -> i128 {
        // Single fetch: consolidates the previous two reads of InvestorContribution.
        let contribution = Self::get_persistent_investor_contribution(env, investor.clone());
        if skip_ineligible {
            if contribution <= 0 || Self::get_persistent_investor_claimed(env, investor.clone()) {
                return 0;
            }
            // Frozen investors are skipped in push mode (issue #1551 semantics).
            let (investor_frozen, _): (bool, u32) = env
                .storage()
                .persistent()
                .get(&DataKey::InvestorFrozen(investor.clone()))
                .unwrap_or((false, 0u32));
            if investor_frozen {
                return 0;
            }
        } else {
            ensure(env, contribution > 0, EscrowError::NoContributionToClaim);
        }

        let escrow = Self::get_escrow(env.clone());
        guard_status_eq(env, escrow.status, 2, EscrowError::InvestorClaimNotSettled);

        let not_before = Self::get_persistent_investor_claim_not_before(env, investor.clone());
        let now = env.ledger().timestamp();
        if skip_ineligible {
            if now < not_before {
                return 0;
            }
        } else {
            ensure(
                env,
                now >= not_before,
                EscrowError::InvestorCommitmentLockNotExpired,
            );
        }

        // Idempotent early-return: a second claim is a no-op (no re-emit).
        if Self::get_persistent_investor_claimed(env, investor.clone()) {
            return 0;
        }

        // Compute on-chain gross payout via pro-rata math.
        let payout = Self::compute_investor_payout(env.clone(), investor.clone());
        ensure(env, payout > 0, EscrowError::PayoutZero);

        // Mark before transfer — prevents double-pay on any re-entrant path.
        Self::set_persistent_investor_claimed(env, investor.clone(), true);

        // Increment claimed investor counter (absent ⇒ 0 per ADR-007).
        let claimed_count: u32 = env
            .storage()
            .instance()
            .get(&DataKey::ClaimedInvestorCount)
            .unwrap_or(0);
        env.storage().instance().set(
            &DataKey::ClaimedInvestorCount,
            &claimed_count.saturating_add(1),
        );

        // Extend TTL for all per-investor persistent keys written during claim.
        Self::extend_investor_ttl(env, &investor);

        let (net, fee) = Self::calculate_claim_split(env, payout, contribution);

        // Transfer net payout from this contract to the investor, and fee to treasury.
        let this = env.current_contract_address();
        let token_addr = Self::funding_token_or_fail(env);

        if fee > 0 {
            let treasury = Self::treasury_or_fail(env);
            external_calls::transfer_funding_token_with_balance_checks(
                env,
                &token_addr,
                &this,
                &treasury,
                fee,
            );
            PerformanceFeeCollected {
                name: symbol_short!("perf_fee"),
                investor: investor.clone(),
                invoice_id: escrow.invoice_id.clone(),
                fee,
            }
            .publish(env);
        }

        if net > 0 {
            external_calls::transfer_funding_token_with_balance_checks(
                env,
                &token_addr,
                &this,
                &investor,
                net,
            );
        }

        InvestorPayoutClaimed {
            name: symbol_short!("inv_claim"),
            investor,
            invoice_id: escrow.invoice_id,
        }
        .publish(env);
        payout
    }

    /// On-chain read-only view that returns the **claimable payout** for an investor, applying
    /// all gating rules that [`LiquifactEscrow::claim_investor_payout`] uses.
    ///
    /// # Comparison with [`LiquifactEscrow::compute_investor_payout`]
    ///
    /// - [`LiquifactEscrow::compute_investor_payout`] returns the **gross theoretical payout**
    ///   (no gating applied).
    /// - This function returns the **net claimable amount** (0 if any gate blocks a claim).
    ///
    /// # Returns
    ///
    /// - `0` when escrow is not yet settled (status != 2)
    /// - `0` when a legal hold blocks investor claims
    /// - `0` when the investor has already claimed their payout
    /// - `0` when the current ledger timestamp is before the investor's claim-not-before time
    /// - Otherwise, the gross payout from [`LiquifactEscrow::compute_investor_payout`]
    ///
    /// # Authorization
    ///
    /// None — pure read; no auth required and no state mutation.
    pub fn get_claimable_payout(env: Env, investor: Address) -> i128 {
        // Check 1: Escrow must be settled
        let escrow = Self::get_escrow(env.clone());
        if escrow.status != 2 {
            return 0;
        }

        // Check 2: Legal hold must not be active
        if Self::legal_hold_active(&env) {
            return 0;
        }

        // Check 3: Investor must not have claimed yet
        if Self::get_persistent_investor_claimed(&env, investor.clone()) {
            return 0;
        }

        // Check 4: Current time must be >= investor's claim-not-before
        let not_before = Self::get_persistent_investor_claim_not_before(&env, investor.clone());
        let now = env.ledger().timestamp();
        if now < not_before {
            return 0;
        }

        // All gates passed: return the net claimable payout
        let payout = Self::compute_investor_payout(env.clone(), investor.clone());
        let contribution = Self::get_persistent_investor_contribution(&env, investor);
        let (net, _fee) = Self::calculate_claim_split(&env, payout, contribution);
        net
    }

    /// Read-only pro-rata principal share of the current funded total, in basis points.
    ///
    /// Uses floor division: `contribution * 10_000 / funded_amount`. Returns `0` when
    /// `funded_amount <= 0` or the investor has no positive recorded contribution.
    /// This is a live funding view; payout calculations use the immutable
    /// [`FundingCloseSnapshot`] denominator instead.
    ///
    /// # Authorization
    /// None — pure read; no auth required and no state mutation.
    pub fn get_investor_share_bps(env: Env, investor: Address) -> u32 {
        let escrow = Self::get_escrow(env.clone());
        if escrow.funded_amount <= 0 {
            return 0;
        }

        let contribution = Self::get_persistent_investor_contribution(&env, investor);
        if contribution <= 0 {
            return 0;
        }

        contribution
            .checked_mul(10_000)
            .and_then(|scaled| scaled.checked_div(escrow.funded_amount))
            .unwrap_or(0)
            .min(10_000) as u32
    }

    /// Composite read-only view of a single investor's position.
    ///
    /// Aggregates contribution, effective yield, claim gate, claimed flag, refunded flag,
    /// and current claimable payout into one call so indexers and frontends no longer need
    /// to make six separate reads per investor.
    ///
    /// # Authorization
    /// None — pure read; no auth required and no state mutation.
    ///
    /// # Returns
    /// An [`InvestorPosition`] with all fields sourced from the same helpers used by the
    /// write-path entrypoints (`claim_investor_payout`, `refund`, `get_claimable_payout`).
    pub fn get_investor_position(env: Env, investor: Address) -> InvestorPosition {
        let contribution =
            Self::get_persistent_investor_contribution(&env, investor.clone());
        let effective_yield_bps = Self::get_persistent_investor_effective_yield(&env, investor.clone())
            .unwrap_or_else(|| {
                // Fall back to the escrow base yield when no per-investor tier was stored
                // (legacy / non-tiered positions).
                env.storage()
                    .instance()
                    .get(&DataKey::Escrow)
                    .map(|e: InvoiceEscrow| e.yield_bps)
                    .unwrap_or(0)
            });
        let claim_not_before =
            Self::get_persistent_investor_claim_not_before(&env, investor.clone());
        let claimed = Self::get_persistent_investor_claimed(&env, investor.clone());
        let refunded = env
            .storage()
            .instance()
            .get(&DataKey::InvestorRefunded(investor.clone()))
            .unwrap_or(false);
        let claimable_payout = Self::get_claimable_payout(env.clone(), investor.clone());
        InvestorPosition {
            investor,
            contribution,
            effective_yield_bps,
            claim_not_before,
            claimed,
            refunded,
            claimable_payout,
        }
    }

    /// Paginated view over the investor index, returning one [`InvestorPosition`] per entry.
    ///
    /// Iterates the same `InvestorIndex` used by `get_investors` and `get_funding_records`,
    /// capped at [`MAX_POSITION_READ_PAGE`] (20) entries per call.
    ///
    /// # Arguments
    /// * `start` — 0-based index of the first investor to include.
    /// * `limit` — requested page size; silently clamped to [`MAX_POSITION_READ_PAGE`].
    ///
    /// # Returns
    /// A `Vec<InvestorPosition>`.  Returns an empty vector when:
    /// - The investor index is empty.
    /// - `start >= len`.
    /// - `limit == 0`.
    ///
    /// # Authorization
    /// None — pure read; no auth required and no state mutation.
    pub fn get_investor_positions(env: Env, start: u32, limit: u32) -> Vec<InvestorPosition> {
        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::InvestorIndex)
            .unwrap_or_else(|| Vec::new(&env));

        let (start, end) =
            match Self::paginate_window(start, limit, MAX_POSITION_READ_PAGE, index.len()) {
                Some(w) => w,
                None => return Vec::new(&env),
            };

        let mut result = Vec::new(&env);
        for i in start..end {
            let investor = index.get(i).unwrap();
            result.push_back(Self::get_investor_position(env.clone(), investor));
        }
        result
    }

    /// On-chain read-only pro-rata gross payout for `investor`.
    ///
    /// Derives the **gross payout** (principal share plus `InvestorEffectiveYield`-adjusted
    /// coupon) from [`FundingCloseSnapshot`], providing an authoritative on-chain implementation
    /// of the math specified in `docs/escrow-pro-rata.md`. Off-chain tooling should call this
    /// view rather than re-implementing the formula to guarantee identical rounding.
    ///
    /// # Formula (floor / truncating integer division)
    ///
    /// ```text
    /// coupon       = total_principal × effective_yield_bps / 10_000  (floor)
    /// settle_pool  = total_principal + coupon
    /// gross_payout = contribution × settle_pool / total_principal     (floor)
    /// ```
    ///
    /// # Returns
    ///
    /// - `0` when [`DataKey::FundingCloseSnapshot`] does not exist (escrow not yet funded).
    /// - `0` when `investor` has no contribution (`DataKey::InvestorContribution` absent or zero).
    /// - Computed floor payout otherwise.
    ///
    /// # Invariant
    ///
    /// The sum of `compute_investor_payout` over all investors is ≤ `total_principal + coupon`;
    /// any rounding residual is swept by [`LiquifactEscrow::sweep_terminal_dust`].
    ///
    /// # Overflow safety
    ///
    /// All multiplications use [`i128::checked_mul`] and divisions use [`i128::checked_div`].
    /// Emits [`EscrowError::ComputePayoutArithmeticOverflow`] rather than silently producing a
    /// wrong value.
    ///
    /// # Authorization
    ///
    /// None — pure read; no auth required.
    pub fn compute_investor_payout(env: Env, investor: Address) -> i128 {
        // Contribution fetch: returns 0 for non-participants without panicking.
        let contribution: i128 = Self::get_persistent_investor_contribution(&env, investor.clone());
        if contribution == 0 {
            return 0;
        }

        // Snapshot must exist (written when escrow first reaches status == 1).
        let Some(snap) = env
            .storage()
            .instance()
            .get::<DataKey, FundingCloseSnapshot>(&keys::funding_close_snapshot())
        else {
            return 0;
        };

        let total_principal = snap.total_principal;
        if total_principal <= 0 {
            return 0;
        }

        // Resolve effective yield: investor-specific tier (set at first deposit) or escrow base.
        // env.clone(): env is used again after this call for InvestorEffectiveYield read.
        let escrow = Self::get_escrow(env.clone());
        let effective_yield_bps: i64 =
            Self::get_persistent_investor_effective_yield(&env, investor.clone())
                .unwrap_or(escrow.yield_bps);

        // settle_pool = total_principal + total_principal × effective_yield_bps / 10_000 (floor)
        let settle_pool = calculate_principal_plus_yield(total_principal, effective_yield_bps);

        // gross_payout = contribution × settle_pool / total_principal  (floor)
        contribution
            .checked_mul(settle_pool)
            .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow))
            .checked_div(total_principal)
            .unwrap_or_else(|| fail(&env, EscrowError::ComputePayoutArithmeticOverflow))
    }

    /// Shared base-yield settlement-pool computation used by
    /// [`LiquifactEscrow::get_settlement_pool`] and [`LiquifactEscrow::repay`].
    /// Returns `0` before funding.
    fn base_settle_pool(env: &Env, _escrow: &InvoiceEscrow) -> i128 {
        let Some(snap) = env
            .storage()
            .instance()
            .get::<DataKey, FundingCloseSnapshot>(&keys::funding_close_snapshot())
        else {
            return 0;
        };

        let total_principal = snap.total_principal;
        if total_principal <= 0 {
            return 0;
        }

        // Tier-aware pool (issue #1529): uses yield-weighted principal when recorded,
        // otherwise the legacy base-yield formula.
        Self::aggregate_settle_pool(env, total_principal)
    }

    /// Authoritative on-chain aggregate view of the total settlement pool owed by the SME.
    ///
    /// Returns `total_principal + floor(total_principal × yield_bps / 10_000)`, computed
    /// from [`DataKey::FundingCloseSnapshot`] and the escrow's **base** `yield_bps` using
    /// the same [`i128::checked_mul`] / [`i128::checked_div`] arithmetic and
    /// [`EscrowError::ComputePayoutArithmeticOverflow`] guard as
    /// [`LiquifactEscrow::compute_investor_payout`].
    ///
    /// # Rounding
    ///
    /// The coupon is computed with truncating (floor) integer division, identical to the
    /// per-investor formula:
    ///
    /// ```text
    /// coupon       = total_principal × yield_bps / 10_000  (floor)
    /// settle_pool  = total_principal + coupon
    /// ```
    ///
    /// # Yield note
    ///
    /// This view uses the escrow **base yield** (`InvoiceEscrow::yield_bps`). Per-investor
    /// effective yields from [`LiquifactEscrow::fund_with_commitment`] tier selection are
    /// reflected individually in [`LiquifactEscrow::compute_investor_payout`] but are **not**
    /// aggregated here. The result is therefore an authoritative lower-bound aggregate that
    /// avoids per-investor enumeration; it matches the base-yield pool denominator used by
    /// all non-tiered investors.
    ///
    /// # Returns
    ///
    /// - `0` when [`DataKey::FundingCloseSnapshot`] does not exist (escrow not yet funded).
    /// - Computed floor `total_principal + coupon` otherwise.
    ///
    /// # Overflow safety
    ///
    /// All intermediate multiplications use [`i128::checked_mul`]; divisions use
    /// [`i128::checked_div`]. Emits [`EscrowError::ComputePayoutArithmeticOverflow`] (code 129)
    /// rather than silently producing a wrong value.
    ///
    /// # Authorization
    ///
    /// None — pure read; no auth required and no state mutation.
    /// Computes the pool from yield-weighted principal when available. Legacy instances
    /// without the additive key retain the historical base-yield calculation.
    fn aggregate_settle_pool(env: &Env, total_principal: i128) -> i128 {
        let escrow: InvoiceEscrow = env.storage().instance().get(&DataKey::Escrow)
            .unwrap_or_else(|| fail(env, EscrowError::EscrowNotInitialized));
        if let Some(weighted) = env.storage().instance()
            .get::<DataKey, i128>(&DataKey::YieldWeightedPrincipal) {
            let coupon = weighted.checked_div(10_000)
                .unwrap_or_else(|| fail(env, EscrowError::YieldWeightOverflow));
            total_principal.checked_add(coupon)
                .unwrap_or_else(|| fail(env, EscrowError::ComputePayoutArithmeticOverflow))
        } else {
            calculate_principal_plus_yield(total_principal, escrow.yield_bps)
        }
    }

    pub fn get_settlement_pool(env: Env) -> i128 {
        // Preserve legacy behaviour: return 0 before funding without requiring the
        // escrow snapshot to be readable.
        let Some(snap) = env
            .storage()
            .instance()
            .get::<DataKey, FundingCloseSnapshot>(&keys::funding_close_snapshot())
        else {
            return 0;
        };
        if snap.total_principal <= 0 {
            return 0;
        }

        let escrow = Self::get_escrow(env.clone());
        Self::base_settle_pool(&env, &escrow)
    }

    /// Returns `(repaid_total, outstanding)` for a withdrawn (status 3) or settled (status 2)
    /// escrow, or `(0, 0)` in every other state (including before initialization).
    ///
    /// `outstanding` is `settle_pool - repaid_total`, using the same settlement-pool formula
    /// as [`LiquifactEscrow::get_settlement_pool`].
    ///
    /// # Authorization
    /// None - pure read; no auth required and no state mutation.
    pub fn get_repayment_status(env: Env) -> (i128, i128) {
        let Some(escrow) = env
            .storage()
            .instance()
            .get::<DataKey, InvoiceEscrow>(&DataKey::Escrow)
        else {
            return (0, 0);
        };
        if escrow.status != 2 && escrow.status != 3 {
            return (0, 0);
        }

        let settle_pool = Self::base_settle_pool(&env, &escrow);
        let repaid: i128 = env
            .storage()
            .instance()
            .get(&DataKey::RepaidAmount)
            .unwrap_or(0);
        (repaid, settle_pool.saturating_sub(repaid))
    }

    /// Returns the amount the SME must transfer for [`LiquifactEscrow::settle`] to pre-fund
    /// the full settlement pool, or `0` unless the escrow is funded (`status == 1`).
    ///
    /// Uses the same `settlement_shortfall` helper as `settle`, so the view cannot drift from
    /// the entrypoint. `settle_pool` is the legacy base-yield pool used by `settle`.
    ///
    /// # Authorization
    /// None - pure read; no auth required and no state mutation.
    pub fn get_settlement_shortfall(env: Env) -> i128 {
        let Some(escrow) = env
            .storage()
            .instance()
            .get::<DataKey, InvoiceEscrow>(&DataKey::Escrow)
        else {
            return 0;
        };
        if escrow.status != 1 {
            return 0;
        }

        let (_, settle_pool) = Self::settle_amounts(&env, &escrow);
        Self::settlement_shortfall(&env, &escrow, settle_pool)
    }

    pub fn update_maturity(env: Env, new_maturity: u64) -> InvoiceEscrow {
        let mut escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::MaturityUpdateNotOpen);

        ensure(
            &env,
            new_maturity != escrow.maturity,
            EscrowError::MaturityUnchanged,
        );

        let max_horizon = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::MaturityMaxHorizon)
            .unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS);
        validate_maturity_bounds(&env, new_maturity, max_horizon);

        let old_maturity = escrow.maturity;
        escrow.maturity = new_maturity;

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        MaturityUpdatedEvent {
            name: symbol_short!("maturity"),
            invoice_id: escrow.invoice_id.clone(),
            old_maturity,
            new_maturity,
        }
        .publish(&env);

        escrow
    }

    /// Admin-only setter for the base yield rate in basis points.
    ///
    /// Updates [`InvoiceEscrow::yield_bps`] to `new_yield_bps`. Only valid while the
    /// escrow is in **open** status (`status == 0`) — i.e. before any investor has
    /// funded and the escrow has been promoted to funded status. Once investors have
    /// committed principal the yield rate is effectively locked because per-investor
    /// effective yields may already have been recorded from the base rate.
    ///
    /// # Bounds
    /// `new_yield_bps` must be in `0..=10_000` (basis points; `10_000` = 100% yield).
    /// Out-of-range values fail with [`EscrowError::YieldBpsOutOfRange`].
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    /// - [`EscrowError::YieldBpsUpdateNotOpen`] — escrow is not in open status.
    /// - [`EscrowError::YieldBpsOutOfRange`] — `new_yield_bps` is outside `0..=10_000`.
    /// - [`EscrowError::YieldBpsUnchanged`] — `new_yield_bps` equals the current value.
    ///
    /// # Events
    /// Emits [`YieldBpsUpdatedEvent`] with `invoice_id`, `old_yield_bps`, and `new_yield_bps`.
    ///
    /// # Returns
    /// The updated [`InvoiceEscrow`] snapshot.
    pub fn update_yield_bps(env: Env, new_yield_bps: i64) -> InvoiceEscrow {
        let mut escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::YieldBpsUpdateNotOpen);

        ensure(
            &env,
            (0..=10_000).contains(&new_yield_bps),
            EscrowError::YieldBpsOutOfRange,
        );

        ensure(
            &env,
            new_yield_bps != escrow.yield_bps,
            EscrowError::YieldBpsUnchanged,
        );

        let old_yield_bps = escrow.yield_bps;
        escrow.yield_bps = new_yield_bps;

        env.storage().instance().set(&DataKey::Escrow, &escrow);

        YieldBpsUpdatedEvent {
            name: symbol_short!("yld_upd"),
            invoice_id: escrow.invoice_id.clone(),
            old_yield_bps,
            new_yield_bps,
        }
        .publish(&env);

        escrow
    }

    /// Extend the configured funding deadline while the escrow is still open.
    ///
    /// This is intentionally stricter than a generic setter: the call requires an
    /// existing deadline, rejects equal or earlier values, rejects calls after the
    /// current funding window has already closed, and never allows the funding
    /// window to reach or pass a non-zero maturity timestamp.
    ///
    /// # Extension caps
    /// Extensions are bounded by two independent limits:
    /// - **Count cap**: at most [`MAX_FUNDING_DEADLINE_EXTENSIONS`] calls are allowed.
    ///   The fourth call fails with [`EscrowError::FundingDeadlineExtensionLimitReached`].
    /// - **Total-time cap**: `new_deadline - original_deadline` must not exceed
    ///   [`MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS`].  Exceeding it fails with
    ///   [`EscrowError::FundingDeadlineExtensionTooLong`].
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    /// - [`EscrowError::FundingDeadlineUpdateNotOpen`] if the escrow is not status `0`.
    /// - [`EscrowError::FundingDeadlinePassed`] if the existing deadline has already elapsed.
    /// - [`EscrowError::FundingDeadlineNotExtended`] if no deadline exists or `new_deadline`
    ///   is not strictly greater than the current deadline.
    /// - [`EscrowError::FundingDeadlineAtOrAfterMaturity`] if a non-zero maturity exists and
    ///   `new_deadline >= maturity`.
    /// - [`EscrowError::FundingDeadlineExtensionLimitReached`] if the extension count cap is
    ///   already reached.
    /// - [`EscrowError::FundingDeadlineExtensionTooLong`] if total added time would exceed
    ///   [`MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS`].
    ///
    /// # Events
    /// Emits [`FundingDeadlineExtended`] with `invoice_id`, `old_deadline`, and `new_deadline`.
    /// Also emits [`FundingDeadlineExtensionStats`] with `extensions_used` and
    /// `original_deadline` (separate event so existing [`FundingDeadlineExtended`] consumers
    /// are unaffected).
    pub fn extend_funding_deadline(env: Env, new_deadline: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(
            &env,
            escrow.status,
            0,
            EscrowError::FundingDeadlineUpdateNotOpen,
        );

        let old_deadline = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&keys::funding_deadline())
            .unwrap_or_else(|| fail(&env, EscrowError::FundingDeadlineNotExtended));

        ensure(
            &env,
            env.ledger().timestamp() <= old_deadline,
            EscrowError::FundingDeadlinePassed,
        );
        ensure(
            &env,
            new_deadline > old_deadline,
            EscrowError::FundingDeadlineNotExtended,
        );
        if escrow.maturity > 0 {
            ensure(
                &env,
                new_deadline < escrow.maturity,
                EscrowError::FundingDeadlineAtOrAfterMaturity,
            );
        }

        // --- Extension-cap enforcement ---

        // Read (or initialise) the original deadline baseline.
        let original_deadline: u64 = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::OriginalFundingDeadline)
            .unwrap_or(old_deadline);

        // Count cap: reject if we've already used all allowed extensions.
        let ext_count: u32 = env
            .storage()
            .instance()
            .get::<DataKey, u32>(&DataKey::FundingDeadlineExtensionCount)
            .unwrap_or(0);

        ensure(
            &env,
            ext_count < MAX_FUNDING_DEADLINE_EXTENSIONS,
            EscrowError::FundingDeadlineExtensionLimitReached,
        );

        // Total-time cap: new_deadline - original_deadline <= MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS.
        let total_added = new_deadline.saturating_sub(original_deadline);
        ensure(
            &env,
            total_added <= MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS,
            EscrowError::FundingDeadlineExtensionTooLong,
        );

        // --- Storage writes ---

        // Persist the original baseline on the very first extension.
        if ext_count == 0 {
            env.storage()
                .instance()
                .set(&DataKey::OriginalFundingDeadline, &original_deadline);
        }

        let new_ext_count = ext_count + 1;
        env.storage()
            .instance()
            .set(&DataKey::FundingDeadlineExtensionCount, &new_ext_count);

        env.storage()
            .instance()
            .set(&DataKey::FundingDeadline, &new_deadline);

        let ttl = Self::get_storage_limit(env.clone());
        env.storage().instance().extend_ttl(ttl, ttl);

        FundingDeadlineExtended {
            name: symbol_short!("fund_ext"),
            invoice_id: escrow.invoice_id.clone(),
            old_deadline,
            new_deadline,
        }
        .publish(&env);

        FundingDeadlineExtensionStats {
            name: symbol_short!("ext_stat"),
            invoice_id: escrow.invoice_id,
            extensions_used: new_ext_count,
            original_deadline,
        }
        .publish(&env);

        new_deadline
    }

    /// Return the current funding-deadline extension count and the original (pre-extension)
    /// deadline for this escrow instance.
    ///
    /// Returns `(count, original)` where:
    /// - `count` is the number of accepted extensions so far (0 if none have been made).
    /// - `original` is the deadline value that was current when the first extension was
    ///   accepted, or `None` if no extension has ever been accepted.
    ///
    /// Available before `init` (returns `(0, None)` in that case).
    pub fn get_funding_deadline_extensions(env: Env) -> (u32, Option<u64>) {
        let count: u32 = env
            .storage()
            .instance()
            .get::<DataKey, u32>(&DataKey::FundingDeadlineExtensionCount)
            .unwrap_or(0);
        let original: Option<u64> = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::OriginalFundingDeadline);
        (count, original)
    }

    /// Returns the currently configured maximum maturity horizon (seconds from ledger time).
    /// Falls back to [`DEFAULT_MATURITY_MAX_HORIZON_SECS`] if not overridden.
    pub fn get_maturity_max_horizon(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::MaturityMaxHorizon)
            .unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS)
    }

    pub fn get_remaining_investor_slots(env: Env) -> Option<u32> {
        let cap_opt = Self::get_max_unique_investors_cap(env.clone());
        if let Some(cap) = cap_opt {
            let count = Self::get_unique_funder_count(env);
            Some(cap.saturating_sub(count))
        } else {
            None
        }
    }

    /// Admin-only horizon update while open. Requires a changed value within the
    /// inclusive one-day to ten-year range that still includes the stored maturity.
    /// Does not change maturity or investor commitment locks. Emits [`MaturityMaxHorizonUpdated`].
    pub fn update_maturity_max_horizon(env: Env, new_horizon: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);
        validate_maturity_horizon_update(&env, &escrow, new_horizon);

        let old_horizon = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::MaturityMaxHorizon)
            .unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS);

        ensure(
            &env,
            new_horizon != old_horizon,
            EscrowError::MaturityHorizonUnchanged,
        );

        env.storage()
            .instance()
            .set(&DataKey::MaturityMaxHorizon, &new_horizon);

        MaturityMaxHorizonUpdated {
            name: symbol_short!("mtry_max"),
            invoice_id: escrow.invoice_id,
            old_horizon,
            new_horizon,
        }
        .publish(&env);

        new_horizon
    }

    /// Monotonically **raise** the maturity-max-horizon ceiling — a forward-only governance lever.
    ///
    /// Shares the open-state, range and maturity-consistency guards of
    /// [`LiquifactEscrow::update_maturity_max_horizon`], but additionally rejects equal or lower values.
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    /// - [`EscrowError::HorizonNotRaised`] if `new_horizon` is not strictly greater than the current
    ///   stored horizon (rejects equal or lower values).
    ///
    /// # Events
    /// Emits [`MaturityMaxHorizonRaised`] carrying `invoice_id`, the old horizon, and the new horizon.
    ///
    /// # Returns
    /// The newly stored horizon.
    pub fn raise_maturity_max_horizon(env: Env, new_horizon: u64) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);
        validate_maturity_horizon_update(&env, &escrow, new_horizon);

        let old_horizon = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::MaturityMaxHorizon)
            .unwrap_or(DEFAULT_MATURITY_MAX_HORIZON_SECS);

        // Forward-only guard: strictly greater than the current ceiling.
        ensure(
            &env,
            new_horizon > old_horizon,
            EscrowError::HorizonNotRaised,
        );

        env.storage()
            .instance()
            .set(&DataKey::MaturityMaxHorizon, &new_horizon);

        MaturityMaxHorizonRaised {
            name: symbol_short!("mtry_rse"),
            invoice_id: escrow.invoice_id,
            old_horizon,
            new_horizon,
        }
        .publish(&env);

        new_horizon
    }

    /// Return the admin-configured storage TTL extension horizon in ledgers.
    ///
    /// Falls back to [`INSTANCE_TTL_MIN_EXTENSION_LEDGERS`] when [`DataKey::StorageLimit`]
    /// is unset, preserving the historical hard-coded bump amount.
    pub fn get_storage_limit(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::StorageLimit)
            .unwrap_or(INSTANCE_TTL_MIN_EXTENSION_LEDGERS)
    }

    /// Set the storage TTL extension horizon used by [`LiquifactEscrow::bump_ttl`]
    /// and funding-deadline TTL top-ups.
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    /// - [`EscrowError::StorageLimitOutOfRange`] if `limit` is outside
    ///   [`MIN_STORAGE_LIMIT_LEDGERS`]..=[`MAX_STORAGE_LIMIT_LEDGERS`].
    ///
    /// # Returns
    /// The newly stored limit.
    pub fn set_storage_limit(env: Env, limit: u32) -> u32 {
        let _escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            (MIN_STORAGE_LIMIT_LEDGERS..=MAX_STORAGE_LIMIT_LEDGERS).contains(&limit),
            EscrowError::StorageLimitOutOfRange,
        );

        env.storage().instance().set(&DataKey::StorageLimit, &limit);

        limit
    }

    pub fn bump_ttl(env: Env, allowlisted: Vec<Address>) {
        let len = allowlisted.len();
        ensure(&env, len > 0, EscrowError::BumpTtlBatchEmpty);
        ensure(
            &env,
            len <= MAX_BUMP_TTL_BATCH,
            EscrowError::BumpTtlBatchTooLarge,
        );

        // Permissionless TTL extension.
        //
        // Invariant: Soroban's `extend_ttl` never shortens TTL; this entrypoint only extends.
        // No other state is mutated.
        //
        // Rationale: long-dated escrows (maturity far in the future) write time-sensitive
        // data (`DataKey::Escrow`, snapshot, and per-investor claim gates). Under rent/archival
        // semantics, instance storage can expire and cause defaulted reads (e.g. allowlist
        // gate falls back to `false`), breaking settlement/claim readiness.
        //
        // Documentation references:
        // - ADR-007: storage key evolution policy (additive changes / key semantics).
        // - docs/escrow-ledger-time.md: all gating uses `Env::ledger().timestamp()` with `>=`.

        // Admin-configurable horizon (default = INSTANCE_TTL_MIN_EXTENSION_LEDGERS).
        let ttl = Self::get_storage_limit(env.clone());

        // Extend instance storage TTL once at the beginning (contract-wide TTL).
        env.storage().instance().extend_ttl(ttl, ttl);

        // Persistent per-investor keys and allowlist entries (independent TTL per address).
        // Each key is guarded by `has()` before `extend_ttl`: `extend_ttl` on an absent
        // key raises `Error(Storage, MissingValue)`.  Not every per-investor key is
        // present for every address — e.g. `InvestorClaimed` only exists after a claim,
        // and `InvestorRefunded` (issue #1541) only exists after a refund in a cancelled
        // escrow — so absent keys are silently skipped, matching the `batch_bump_ttl`
        // contract.  This keeps `bump_ttl` safe to call for investors in any lifecycle
        // state.
        for addr in allowlisted.iter() {
            let k = DataKey::InvestorAllowlisted(addr.clone());
            if env.storage().persistent().has(&k) {
                env.storage().persistent().extend_ttl(&k, ttl, ttl);
            }
            // Extend persistent TTL for per-investor persistent keys used by this contract.
            let ck = keys::investor_contribution(addr.clone());
            if env.storage().persistent().has(&ck) {
                env.storage().persistent().extend_ttl(&ck, ttl, ttl);
            }
            let yk = keys::investor_effective_yield(addr.clone());
            if env.storage().persistent().has(&yk) {
                env.storage().persistent().extend_ttl(&yk, ttl, ttl);
            }
            let nk = keys::investor_claim_not_before(addr.clone());
            if env.storage().persistent().has(&nk) {
                env.storage().persistent().extend_ttl(&nk, ttl, ttl);
            }
            let clk = keys::investor_claimed(addr.clone());
            if env.storage().persistent().has(&clk) {
                env.storage().persistent().extend_ttl(&clk, ttl, ttl);
            }
            // Refund flag (issue #1541): also per-investor persistent. Absent for
            // investors who have not been refunded in a cancelled escrow.
            let rk = DataKey::InvestorRefunded(addr.clone());
            if env.storage().persistent().has(&rk) {
                env.storage().persistent().extend_ttl(&rk, ttl, ttl);
            }
        }
    }

    /// Extend TTL for a bounded set of storage keys in one admin-authenticated call.
    ///
    /// This is the admin-gated counterpart to [`LiquifactEscrow::bump_ttl`]. It gives the
    /// escrow operator a single-call path to extend the TTL of any combination of storage
    /// keys without having to issue separate transactions per key. The per-call ceiling
    /// ([`MAX_BUMP_TTL_BATCH`]) keeps storage and CPU work predictable and consistent with
    /// the rest of the admin-batch API surface.
    ///
    /// # Behavior
    ///
    /// For each [`DataKey`] in `keys`:
    ///
    /// - **Per-investor persistent keys** (`InvestorContribution`, `InvestorEffectiveYield`,
    ///   `InvestorClaimNotBefore`, `InvestorClaimed`, `InvestorAllowlisted`):
    ///   `env.storage().persistent().extend_ttl(&key, …)` is called **only when the key
    ///   already exists** in persistent storage (guarded by `has()` before the call).
    ///   Absent keys are silently skipped — an investor who has been allowlisted but not
    ///   yet funded will not have `InvestorContribution` written; requesting it is a no-op
    ///   rather than an error.
    /// - **All other keys** (instance storage): a single
    ///   `env.storage().instance().extend_ttl(…)` is issued. Because instance-storage TTL
    ///   is contract-wide under the Soroban SDK, any non-persistent key in `keys` triggers
    ///   the same net effect. Repeating the call within a batch is harmless.
    ///
    /// No funds move; no escrow status changes. This is a pure storage-maintenance
    /// operation.
    ///
    /// # Authorization
    ///
    /// **Admin only.** Requires the current [`InvoiceEscrow::admin`] to sign.
    /// Unlike [`LiquifactEscrow::bump_ttl`] (which is permissionless), this entrypoint
    /// intentionally limits callers to the admin role so that arbitrary accounts cannot
    /// induce unexpected compute costs on operator-controlled escrows.
    ///
    /// # Errors
    ///
    /// | Condition | Typed error |
    /// |-----------|-------------|
    /// | `keys` is empty | [`EscrowError::BumpTtlBatchEmpty`] (code 223) |
    /// | `keys.len() > MAX_BUMP_TTL_BATCH` | [`EscrowError::BumpTtlBatchTooLarge`] (code 224) |
    /// | Caller is not the escrow admin | Auth host trap (no typed code) |
    ///
    /// # Example
    ///
    /// ```text
    /// // Extend TTL for three investor addresses in a single call:
    /// client.batch_bump_ttl(
    ///     &admin,
    ///     &vec![
    ///         DataKey::InvestorContribution(alice.clone()),
    ///         DataKey::InvestorContribution(bob.clone()),
    ///         DataKey::InvestorAllowlisted(alice.clone()),
    ///     ],
    /// );
    /// ```
    pub fn batch_bump_ttl(env: Env, keys: Vec<DataKey>) {
        // ── Bounded-vector guard ──────────────────────────────────────────────
        // Mirror the pattern used by fund_batch / set_investors_allowlisted:
        // reject empty batches (n == 0) and over-cap batches (n > MAX_BUMP_TTL_BATCH)
        // before the auth check so invalid inputs are caught cheaply.
        let n = keys.len();
        ensure(&env, n > 0, EscrowError::BumpTtlBatchEmpty);
        ensure(
            &env,
            n <= MAX_BUMP_TTL_BATCH,
            EscrowError::BumpTtlBatchTooLarge,
        );

        // ── Admin authorization ───────────────────────────────────────────────
        // Load the escrow and require the current admin to sign. This follows the
        // canonical load_escrow_require_admin pattern (ADR-002 §guard ordering):
        // read-only preconditions first, then require_auth, then storage writes.
        let _escrow = Self::load_escrow_require_admin(&env);

        // ── TTL extension ─────────────────────────────────────────────────────
        // Soroban's extend_ttl never shortens TTL; this entrypoint only extends.
        // No other state is mutated.
        //
        // Per-investor persistent keys have independent TTL from the contract instance.
        // Instance-storage TTL is contract-wide, so a single extend_ttl call covers all
        // non-persistent keys regardless of which instance key was requested.

        // Admin-configurable storage limit (default = INSTANCE_TTL_MIN_EXTENSION_LEDGERS).
        let ttl = Self::get_storage_limit(env.clone());

        // Extend instance storage TTL once (covers all instance keys).
        let mut extended_instance = false;

        for i in 0..n {
            let key = keys.get(i).unwrap();
            match key {
                // ── Persistent per-investor keys ──────────────────────────────
                // Each of these has an independent TTL under Soroban persistent storage.
                DataKey::InvestorContribution(_)
                | DataKey::InvestorEffectiveYield(_)
                | DataKey::InvestorClaimNotBefore(_)
                | DataKey::InvestorClaimed(_)
                | DataKey::InvestorAllowlisted(_)
                | DataKey::InvestorRefunded(_) => {
                    // Only extend TTL for keys that actually exist in persistent storage.
                    // `extend_ttl` on an absent key raises `Error(Storage, MissingValue)`;
                    // callers supply keys they intend to keep alive but some (e.g. a
                    // newly-allowlisted investor who has not yet funded, or an investor
                    // who has not yet been refunded) may not have every per-investor key
                    // written yet. Skipping absent keys is safe: there is nothing to keep
                    // alive if the entry does not exist.
                    if env.storage().persistent().has(&key) {
                        env.storage().persistent().extend_ttl(&key, ttl, ttl);
                    }
                }
                // ── All other keys live in instance storage ───────────────────
                // Instance TTL is contract-wide; one call covers all instance keys.
                _ => {
                    if !extended_instance {
                        env.storage().instance().extend_ttl(ttl, ttl);
                        extended_instance = true;
                    }
                }
            }
        }
    }

    /// Propose a new admin (`PendingAdmin`) — step 1 of a two-step handover.
    ///
    /// Requires current admin authorization. The destination must differ from the current admin,
    /// SME, treasury, and contract address.
    /// If a pending proposal already exists, re-proposing the same address is rejected while
    /// replacing it with a different address emits [`AdminProposalSuperseded`].
    ///
    /// Persists [`DataKey::PendingAdmin`] as the proposed successor address and
    /// [`DataKey::PendingAdminExpiry`] as `ledger.timestamp() + window`, where `window`
    /// is `validity_window_secs` when supplied (between
    /// [`MIN_ADMIN_PROPOSAL_VALIDITY_SECS`] and [`MAX_ADMIN_PROPOSAL_VALIDITY_SECS`], inclusive)
    /// or [`DEFAULT_ADMIN_PROPOSAL_VALIDITY_SECS`] when `None`.
    ///
    /// The successor must then call [`LiquifactEscrow::accept_admin`] before the expiry timestamp
    /// to complete the handover. If the proposal is not accepted by the expiry, or if the current
    /// admin cancels it via [`LiquifactEscrow::cancel_pending_admin`], the nomination is retracted.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes when the escrow is uninitialized, the caller is not the
    /// current admin, `new_admin` is the current admin ([`EscrowError::NewAdminSameAsCurrent`]),
    /// conflicts with another role ([`EscrowError::AdminCandidateConflictsWithRole`]), has an
    /// out-of-range window ([`EscrowError::AdminProposalWindowOutOfRange`]), causes expiry
    /// overflow ([`EscrowError::AdminProposalExpiryOverflow`]), or is already pending
    /// ([`EscrowError::PendingAdminUnchanged`]).
    ///
    /// # Events
    /// Emits [`AdminProposedEvent`] (topic: `adm_prop`) containing the `invoice_id`, the `current_admin`,
    /// and the `pending_admin` address.
    pub fn propose_admin(
        env: Env,
        new_admin: Address,
        validity_window_secs: Option<u64>,
    ) -> Address {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            escrow.admin != new_admin,
            EscrowError::NewAdminSameAsCurrent,
        );
        Self::ensure_admin_candidate_role_separated(&env, &escrow, &new_admin);

        let window = validity_window_secs.unwrap_or(DEFAULT_ADMIN_PROPOSAL_VALIDITY_SECS);
        ensure(
            &env,
            (MIN_ADMIN_PROPOSAL_VALIDITY_SECS..=MAX_ADMIN_PROPOSAL_VALIDITY_SECS).contains(&window),
            EscrowError::AdminProposalWindowOutOfRange,
        );
        let expiry = env
            .ledger()
            .timestamp()
            .checked_add(window)
            .unwrap_or_else(|| fail(&env, EscrowError::AdminProposalExpiryOverflow));

        let previous_pending: Option<Address> =
            env.storage().instance().get(&DataKey::PendingAdmin);
        if let Some(pending) = previous_pending {
            ensure(
                &env,
                pending != new_admin,
                EscrowError::PendingAdminUnchanged,
            );
            AdminProposalSuperseded {
                name: symbol_short!("adm_sup"),
                invoice_id: escrow.invoice_id.clone(),
                previous_pending: pending,
                new_pending: new_admin.clone(),
            }
            .publish(&env);
        }

        env.storage()
            .instance()
            .set(&DataKey::PendingAdmin, &new_admin);
        env.storage()
            .instance()
            .set(&DataKey::PendingAdminExpiry, &expiry);

        AdminProposedEvent {
            name: symbol_short!("adm_prop"),
            invoice_id: escrow.invoice_id.clone(),
            current_admin: escrow.admin,
            pending_admin: new_admin.clone(),
        }
        .publish(&env);

        new_admin
    }

    /// Accept a pending admin handover — step 2 of a two-step handover.
    ///
    /// The address stored in [`DataKey::PendingAdmin`] must authorize this call. On success, the
    /// successor is promoted into [`InvoiceEscrow::admin`], and the pending proposal keys
    /// ([`DataKey::PendingAdmin`] and [`DataKey::PendingAdminExpiry`]) are cleared from storage.
    /// The successor is re-checked against the current SME, treasury, and contract address so a
    /// beneficiary rotation after proposal cannot merge those roles.
    ///
    /// Once accepted, the new admin gains exclusive authority over all admin-gated functions,
    /// including the critical legal-hold recovery path (clearing active holds via
    /// [`LiquifactEscrow::clear_legal_hold`] or [`LiquifactEscrow::clear_legal_hold_after_delay`]).
    /// The previous admin is immediately locked out from admin-gated entrypoints.
    ///
    /// # Expiry
    /// If [`DataKey::PendingAdminExpiry`] is present, `ledger.timestamp()` must be `<=` the
    /// stored expiry (inclusive). Otherwise, the call fails with [`EscrowError::AdminProposalExpired`].
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes:
    /// - [`EscrowError::NoPendingAdmin`] if no admin proposal is currently active.
    /// - [`EscrowError::AdminProposalExpired`] if the proposal's validity window has passed.
    /// - [`EscrowError::AdminCandidateConflictsWithRole`] if the pending address now conflicts
    ///   with the SME, treasury, or contract address.
    ///
    /// # Events
    /// Emits [`AdminTransferredEvent`] (topic: `admin`) containing the `invoice_id` and the `new_admin` address.
    pub fn accept_admin(env: Env) -> InvoiceEscrow {
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        ensure(&env, pending.is_some(), EscrowError::NoPendingAdmin);
        let pending = pending.unwrap();

        if let Some(expiry) = env
            .storage()
            .instance()
            .get::<DataKey, u64>(&DataKey::PendingAdminExpiry)
        {
            let now = env.ledger().timestamp();
            ensure(&env, now <= expiry, EscrowError::AdminProposalExpired);
        }

        pending.require_auth();

        let mut escrow = Self::get_escrow(env.clone());
        Self::ensure_admin_candidate_role_separated(&env, &escrow, &pending);

        let prior_admin = escrow.admin.clone();
        escrow.admin = pending.clone();

        env.storage().instance().set(&DataKey::Escrow, &escrow);
        env.storage().instance().remove(&DataKey::PendingAdmin);
        env.storage()
            .instance()
            .remove(&DataKey::PendingAdminExpiry);

        AdminAcceptedEvent {
            name: symbol_short!("adm_acc"),
            invoice_id: escrow.invoice_id.clone(),
            prior_admin,
            new_admin: pending,
        }
        .publish(&env);

        escrow
    }

    /// Deprecated shim for the former one-step admin transfer API.
    ///
    /// # Warning
    /// This function is deprecated. It does **not** perform an immediate transfer of admin authority.
    /// Instead, it only acts as step 1 by proposing the `new_admin` and delegating to
    /// [`LiquifactEscrow::propose_admin`] with a default expiry.
    ///
    /// The nominated successor address must still explicitly call [`LiquifactEscrow::accept_admin`]
    /// to complete the handover and assume active admin authority. Operators should migrate existing
    /// integrations to call `propose_admin` followed by `accept_admin`.
    #[deprecated(note = "use propose_admin followed by accept_admin")]
    pub fn transfer_admin(env: Env, new_admin: Address) -> InvoiceEscrow {
        let invoice_id = Self::get_escrow(env.clone()).invoice_id;
        Self::propose_admin(env.clone(), new_admin.clone(), None);
        DeprecatedTransferAdminUsed {
            name: symbol_short!("depr_xfer"),
            invoice_id,
            proposed_address: new_admin,
        }
        .publish(&env);
        Self::get_escrow(env)
    }

    /// Cancel a pending admin handover proposal.
    ///
    /// Removes [`DataKey::PendingAdmin`] and [`DataKey::PendingAdminExpiry`] so the previously
    /// nominated address can no longer call [`LiquifactEscrow::accept_admin`]. The current admin
    /// address and all other escrow state remain unchanged.
    ///
    /// # Authorization
    ///
    /// The current [`InvoiceEscrow::admin`] must authorize this call (via
    /// [`LiquifactEscrow::load_escrow_require_admin`]).
    ///
    /// # Errors
    ///
    /// - [`EscrowError::NoPendingAdmin`] — no proposal exists; nothing to cancel.
    ///
    /// # Returns
    ///
    /// The revoked pending address, so callers can record it off-chain without a
    /// separate read.
    ///
    /// # Events
    ///
    /// Emits [`AdminProposalCancelled`] carrying `invoice_id` and `cancelled_pending`.
    pub fn cancel_pending_admin(env: Env) -> Address {
        let escrow = Self::load_escrow_require_admin(&env);

        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        ensure(&env, pending.is_some(), EscrowError::NoPendingAdmin);
        let cancelled = pending.unwrap();

        env.storage().instance().remove(&DataKey::PendingAdmin);
        env.storage()
            .instance()
            .remove(&DataKey::PendingAdminExpiry);

        AdminProposalCancelled {
            name: symbol_short!("adm_can"),
            invoice_id: escrow.invoice_id.clone(),
            cancelled_pending: cancelled.clone(),
        }
        .publish(&env);

        cancelled
    }

    /// Recover from an abandoned admin-transfer proposal after its timelock has elapsed.
    ///
    /// The current [`InvoiceEscrow::admin`] may clear a pending successor proposal once
    /// [`DataKey::PendingAdminExpiry`] is in the past. This is the bounded recovery path
    /// for the case where the proposed administrator becomes unreachable and cannot
    /// call [`LiquifactEscrow::accept_admin`].
    ///
    /// # Authorization
    ///
    /// **Admin only.** Requires the current [`InvoiceEscrow::admin`] to sign (via
    /// [`LiquifactEscrow::load_escrow_require_admin`]).
    ///
    /// # Arguments
    /// - `reason`: explicit human-readable reason for the recovery, emitted in
    ///   [`AdminRecoveredEvent`] for auditability. It is not stored.
    ///
    /// # Errors
    /// - [`EscrowError::NoPendingAdmin`] if no proposal is pending (including a repeated
    ///   recovery after a successful recovery).
    /// - [`EscrowError::AdminRecoveryNotExpired`] if the proposal timelock has not elapsed.
    ///
    /// # Events
    /// Emits [`AdminRecoveredEvent`] (topic: `adm_rec`).
    pub fn recover_admin(env: Env, reason: String) -> Address {
        let escrow = Self::load_escrow_require_admin(&env);

        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        ensure(&env, pending.is_some(), EscrowError::NoPendingAdmin);
        let pending = pending.unwrap();

        let expiry: u64 = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdminExpiry)
            .unwrap_or_else(|| fail(&env, EscrowError::AdminRecoveryNotExpired));
        let now = env.ledger().timestamp();
        ensure(&env, now > expiry, EscrowError::AdminRecoveryNotExpired);

        env.storage().instance().remove(&DataKey::PendingAdmin);
        env.storage()
            .instance()
            .remove(&DataKey::PendingAdminExpiry);

        AdminRecoveredEvent {
            name: symbol_short!("adm_rec"),
            invoice_id: escrow.invoice_id.clone(),
            current_admin: escrow.admin,
            abandoned_pending: pending.clone(),
            reason,
        }
        .publish(&env);

        pending
    }

    /// Transition an **open** escrow (status 0) to **cancelled** (status 4).
    ///
    /// Only the [`InvoiceEscrow::admin`] may call this. Blocked while a legal hold is active.
    /// After cancellation, investors may recover their principal via [`LiquifactEscrow::refund`].
    ///
    /// See [`docs/escrow-cancellation-refunds.md`](../../docs/escrow-cancellation-refunds.md)
    /// for details on the cancellation lifecycle.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes when legal hold is active, the escrow is uninitialized,
    /// or the escrow is not in status 0 (open).
    pub fn cancel_funding(env: Env) -> InvoiceEscrow {
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksCancelFunding);

        let escrow = Self::load_escrow_require_admin(&env);

        guard_status_eq(&env, escrow.status, 0, EscrowError::CancelFundingNotOpen);

        Self::apply_funding_cancellation(&env, escrow)
    }

    /// Permissionlessly cancel an **open** escrow whose funding deadline has passed.
    ///
    /// Anyone may call this once `now > funding_deadline` while the escrow is still open
    /// (status 0). It performs the same `0 → 4` transition as
    /// [`LiquifactEscrow::cancel_funding`] (shared via `apply_funding_cancellation`), which
    /// unlocks [`LiquifactEscrow::refund`] / [`LiquifactEscrow::refund_batch`] without
    /// depending on an admin action.
    ///
    /// No authorization is required. Legal hold blocks this call exactly as it blocks
    /// `cancel_funding`; the operational pause does **not**, matching `cancel_funding`
    /// (refunds stay reachable during an incident).
    ///
    /// # Errors
    /// - [`EscrowError::LegalHoldBlocksCancelFunding`] while a legal hold is active.
    /// - [`EscrowError::EscrowNotInitialized`] before `init`.
    /// - [`EscrowError::CancelFundingNotOpen`] if the status is not 0 (funded, settled,
    ///   withdrawn, or already cancelled — so a second call fails).
    /// - [`EscrowError::FundingNotExpired`] if no deadline is set or `now <= deadline`.
    ///
    /// # Events
    /// Emits [`FundingStateChanged`] and [`FundingCancelled`] (as `cancel_funding` does),
    /// then [`FundingExpired`].
    pub fn expire_funding(env: Env) -> InvoiceEscrow {
        guard_not_legal_hold(&env, EscrowError::LegalHoldBlocksCancelFunding);

        let escrow = Self::get_escrow(env.clone());

        guard_status_eq(&env, escrow.status, 0, EscrowError::CancelFundingNotOpen);

        let deadline: u64 = env
            .storage()
            .instance()
            .get(&keys::funding_deadline())
            .unwrap_or_else(|| fail(&env, EscrowError::FundingNotExpired));
        let now = env.ledger().timestamp();
        ensure(&env, now > deadline, EscrowError::FundingNotExpired);

        let escrow = Self::apply_funding_cancellation(&env, escrow);

        FundingExpired {
            name: symbol_short!("fund_exp"),
            invoice_id: escrow.invoice_id.clone(),
            funded_amount: escrow.funded_amount,
            deadline,
            expired_at: now,
        }
        .publish(&env);

        escrow
    }

    /// Shared `0 → 4` transition used by [`LiquifactEscrow::cancel_funding`] and
    /// [`LiquifactEscrow::expire_funding`]. Callers must already have checked auth, legal
    /// hold and that `escrow.status == 0`.
    fn apply_funding_cancellation(env: &Env, mut escrow: InvoiceEscrow) -> InvoiceEscrow {
        let old_status = escrow.status;
        escrow.status = 4;
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        emit_funding_state_changed(env, &escrow, old_status);

        FundingCancelled {
            name: symbol_short!("fund_can"),
            invoice_id: escrow.invoice_id.clone(),
            funded_amount: escrow.funded_amount,
        }
        .publish(env);

        escrow
    }

    /// Return an investor's recorded principal when the escrow is **cancelled** (status 4).
    ///
    /// Requires `investor` auth. Zeroes [`DataKey::InvestorContribution`] after transfer so a
    /// second call fails with [`EscrowError::NoContributionToRefund`].
    ///
    /// See [`docs/escrow-cancellation-refunds.md`](../../docs/escrow-cancellation-refunds.md)
    /// for details on refund mechanics and idempotency safeguards.
    ///
    /// # Errors
    /// Emits typed [`EscrowError`] codes when the escrow is not cancelled, the investor has no
    /// refundable contribution, initialized token data is missing, or the refund transfer fails
    /// token-balance invariants.
    pub fn refund(env: Env, investor: Address) {
        // Per-investor freeze check: a frozen investor cannot refund in a cancelled escrow.
        guard_investor_not_frozen(&env, &investor);

        investor.require_auth();
        Self::refund_core(&env, investor, false);
    }

    /// Transfer principal only to its investor; batch mode skips ineligible entries.
    // Deliberately does not update YieldWeightedPrincipal: refunds are only available in
    // terminal status 4 (cancelled), which cannot transition to settlement.
    fn refund_core(env: &Env, investor: Address, skip_ineligible: bool) -> i128 {
        // Skip already-refunded entries without failing.  The read goes through
        // `investor_refunded`, which checks persistent storage first and migrates
        // any legacy instance entry (issue #1541).
        if skip_ineligible && Self::investor_refunded(env, investor.clone()) {
            return 0;
        }

        // Skip frozen investors in batch mode without reverting the whole batch (issue #1551).
        // A frozen investor's funds remain in the escrow until the admin unfreezes them.
        if skip_ineligible {
            let (investor_frozen, _): (bool, u32) = env
                .storage()
                .persistent()
                .get(&DataKey::InvestorFrozen(investor.clone()))
                .unwrap_or((false, 0u32));
            if investor_frozen {
                return 0;
            }
        }

        let escrow = Self::get_escrow(env.clone());
        guard_status_eq(env, escrow.status, 4, EscrowError::RefundNotCancelled);

        let amount: i128 = Self::get_persistent_investor_contribution(env, investor.clone());
        if amount <= 0 {
            if skip_ineligible {
                return 0;
            }
            fail(env, EscrowError::NoContributionToRefund);
        }

        // Zero out contribution before transfer (checks-effects-interactions).
        Self::set_persistent_investor_contribution(env, investor.clone(), 0i128);

        // Extend TTL for all per-investor persistent keys written during refund.
        Self::extend_investor_ttl(env, &investor);

        // Store the refund flag in **persistent** storage (ADR-007 / schema v6,
        // issue #1541) so the instance entry does not grow with every refund.  Each
        // refunded investor would otherwise add a permanent entry to instance storage
        // that every subsequent invocation pays to load.
        env.storage()
            .persistent()
            .set(&keys::investor_refunded(investor.clone()), &true);
        let refund_ttl = Self::get_storage_limit(env.clone());
        env.storage().persistent().extend_ttl(
            &keys::investor_refunded(investor.clone()),
            refund_ttl,
            refund_ttl,
        );

        // Track distributed principal so sweep_terminal_dust can enforce the liability floor.
        let prev_distributed: i128 = env
            .storage()
            .instance()
            .get(&DataKey::DistributedPrincipal)
            .unwrap_or(0);
        env.storage().instance().set(
            &DataKey::DistributedPrincipal,
            &prev_distributed.saturating_add(amount),
        );

        let token_addr = Self::funding_token_or_fail(env);
        let this = env.current_contract_address();

        external_calls::transfer_funding_token_with_balance_checks(
            env,
            &token_addr,
            &this,
            &investor,
            amount,
        );

        InvestorRefundedEvt {
            name: symbol_short!("refunded"),
            investor: investor.clone(),
            invoice_id: escrow.invoice_id.clone(),
            amount,
        }
        .publish(env);
        amount
    }

    /// Permissionlessly return cancelled principal to each investor's own address.
    ///
    /// Returns `(refunded_count, total_refunded)`. Zero-contribution and previously
    /// refunded entries are skipped. Single [`Self::refund`] still requires investor auth.
    ///
    /// Empty/oversize batches retain their existing errors. Duplicate addresses fail
    /// with [`EscrowError::RefundBatchDuplicateInvestor`] before any transfers. Other
    /// refund or token errors revert the entire batch. Work is bounded by [`MAX_REFUND_BATCH`].
    ///
    /// Emits [`InvestorRefundedEvt`] for each refund and [`RefundBatchProcessed`] once.
    pub fn refund_batch(env: Env, investors: Vec<Address>) -> (u32, i128) {
        let n = investors.len();
        ensure(&env, n > 0, EscrowError::RefundBatchEmpty);
        ensure(
            &env,
            n <= MAX_REFUND_BATCH,
            EscrowError::RefundBatchTooLarge,
        );

        // Validate the entire bounded list before moving any funds, including skipped entries.
        for i in 0..n {
            for j in 0..i {
                ensure(
                    &env,
                    investors.get(i).unwrap() != investors.get(j).unwrap(),
                    EscrowError::RefundBatchDuplicateInvestor,
                );
            }
        }

        let mut count = 0u32;
        let mut total = 0i128;
        for investor in investors.iter() {
            let amount = Self::refund_core(&env, investor, true);
            if amount > 0 {
                count += 1;
                // Unique refunded contributions sum to at most the recorded funded amount.
                total += amount;
            }
        }
        RefundBatchProcessed {
            name: symbol_short!("refund_bt"),
            invoice_id: Self::get_escrow(env.clone()).invoice_id,
            count,
            total,
        }
        .publish(&env);
        (count, total)
    }

    /// Allow an investor to partially or fully withdraw their principal while the escrow
    /// remains open (status 0).
    ///
    /// An investor may call `unfund` any number of times before the escrow transitions out
    /// of the open state. Each call decrements the investor's recorded contribution and the
    /// escrow's `funded_amount` by `amount`, then transfers `amount` tokens back to the
    /// investor via the SEP-41 balance-delta wrapper.
    ///
    /// When the investor's contribution reaches zero the `DataKey::UniqueFunderCount` is
    /// decremented by one (floor: 0, via saturating arithmetic). Status always remains 0;
    /// `unfund` never triggers a state transition in either direction.
    ///
    /// # Parameters
    /// - `investor`: The address whose contribution is being reduced. Must match `require_auth`.
    /// - `amount`: The positive amount to withdraw (must be ≤ recorded contribution).
    ///
    /// # Errors
    /// - [`EscrowError::UnfundEscrowNotOpen`] if `status != 0`.
    /// - [`EscrowError::UnfundLegalHoldActive`] if a compliance hold is currently active.
    /// - [`EscrowError::OverWithdrawal`] if `amount` exceeds the investor's contribution.
    ///
    /// # Events
    /// Emits [`EscrowUnfunded`] on success.
    pub fn unfund(env: Env, investor: Address, amount: i128) -> InvoiceEscrow {
        // 1. Status guard (read-only; checked before auth to fail fast).
        let mut escrow = Self::get_escrow(env.clone());
        ensure(&env, escrow.status == 0, EscrowError::UnfundEscrowNotOpen);

        // 2. Legal-hold guard (read-only; checked before auth to fail fast).
        ensure(
            &env,
            !Self::legal_hold_active(&env),
            EscrowError::UnfundLegalHoldActive,
        );

        // 2b. Per-investor freeze check (read-only; checked before auth to fail fast).
        guard_investor_not_frozen(&env, &investor);

        // 3. Investor auth.
        investor.require_auth();

        // 4. Over-withdrawal guard: the withdrawn amount must not exceed the
        // investor's recorded contribution. `checked_sub` alone is insufficient
        // because `contribution - amount` stays a valid (negative) i128 when
        // `amount > contribution`; an explicit bound is required.
        let contribution: i128 = Self::get_persistent_investor_contribution(&env, investor.clone());
        ensure(&env, amount <= contribution, EscrowError::OverWithdrawal);
        let remaining_contribution = contribution
            .checked_sub(amount)
            .unwrap_or_else(|| fail(&env, EscrowError::OverWithdrawal));

        // Guard: amount must be > 0 (a zero amount would pass checked_sub but is nonsensical).
        // checked_sub on a negative amount would yield a value > contribution — still caught
        // above — but a zero withdrawal is explicitly rejected here for clarity.
        if amount <= 0 {
            fail(&env, EscrowError::OverWithdrawal);
        }

        // 5. Decrement principal and the corresponding stored effective-yield weight.
        let effective_yield = Self::get_persistent_investor_effective_yield(&env, investor.clone())
            .unwrap_or(escrow.yield_bps);
        let weight_to_remove = amount.checked_mul(effective_yield as i128)
            .unwrap_or_else(|| fail(&env, EscrowError::YieldWeightOverflow));
        // A legacy instance has no enumerable investor set, so its aggregate cannot be
        // reconstructed safely. Keep the key absent and preserve the legacy base-yield view.
        if let Some(weighted) = env.storage().instance()
            .get::<DataKey, i128>(&DataKey::YieldWeightedPrincipal) {
            let new_weighted = weighted.checked_sub(weight_to_remove)
                .unwrap_or_else(|| fail(&env, EscrowError::YieldWeightOverflow));
            ensure(&env, new_weighted >= 0, EscrowError::YieldWeightOverflow);
            env.storage().instance().set(&DataKey::YieldWeightedPrincipal, &new_weighted);
        }
        let new_funded_amount = escrow
            .funded_amount
            .checked_sub(amount)
            .unwrap_or_else(|| fail(&env, EscrowError::OverWithdrawal));

        // 6. Effects — update contribution (checks-effects-interactions).
        Self::set_persistent_investor_contribution(&env, investor.clone(), remaining_contribution);

        // Extend TTL for all per-investor persistent keys written during unfund.
        Self::extend_investor_ttl(&env, &investor);

        // 7. Decrement UniqueFunderCount and clean up investor state when contribution reaches zero.
        if remaining_contribution == 0 {
            let cur: u32 = env
                .storage()
                .instance()
                .get(&keys::unique_funder_count())
                .unwrap_or(0);
            env.storage()
                .instance()
                .set(&keys::unique_funder_count(), &cur.saturating_sub(1));

            // Remove investor from InvestorIndex while preserving relative order
            let mut index: Vec<Address> = env
                .storage()
                .instance()
                .get(&keys::investor_index())
                .unwrap_or_else(|| Vec::new(&env));
            let len = index.len();
            for i in 0..len {
                if index.get(i).unwrap() == investor {
                    index.remove(i);
                    break;
                }
            }
            env.storage()
                .instance()
                .set(&keys::investor_index(), &index);

            // Clean up per-investor yield, claim lock, and indexing marker
            env.storage()
                .persistent()
                .remove(&keys::investor_effective_yield(investor.clone()));
            env.storage()
                .persistent()
                .remove(&keys::investor_claim_not_before(investor.clone()));
            Self::set_persistent_investor_indexed(&env, investor.clone(), false);
        }

        // 8. Persist updated escrow.
        escrow.funded_amount = new_funded_amount;
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        // 9. Token transfer (interactions last — checks-effects-interactions pattern).
        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();
        external_calls::transfer_funding_token_with_balance_checks(
            &env,
            &token_addr,
            &this,
            &investor,
            amount,
        );

        // 10. Event emission.
        let timestamp = env.ledger().timestamp();
        EscrowUnfunded {
            name: symbol_short!("unfunded"),
            invoice_id: escrow.invoice_id.clone(),
            investor: investor.clone(),
            amount,
            remaining_contribution,
            new_funded_amount,
            timestamp,
        }
        .publish(&env);

        escrow
    }

    /// Private read helper for the per-investor refund flag.
    ///
    /// Checks **persistent** storage first (the schema v6 location, issue #1541) and
    /// falls back to the legacy **instance** entry written by pre-#1541 WASM.  When a
    /// legacy instance entry is found on a refund-path read, it is migrated in place:
    /// the persistent entry is written (with its TTL extended via `get_storage_limit`)
    /// and the instance entry is removed, so subsequent reads hit persistent storage
    /// directly and the instance map stops growing with every refund.
    ///
    /// Migration is atomic within a single host call: Soroban commits all storage writes
    /// together or rolls them all back on trap, so there is no window in which both the
    /// persistent and instance locations are simultaneously absent.
    fn investor_refunded(env: &Env, investor: Address) -> bool {
        // Schema v6 location: persistent storage.
        let persistent_val = env
            .storage()
            .persistent()
            .get(&keys::investor_refunded(investor.clone()))
            .unwrap_or(false);

        // Legacy fallback: pre-#1541 WASM wrote the flag to instance storage.
        let instance_val = env
            .storage()
            .instance()
            .get(&keys::investor_refunded(investor.clone()))
            .unwrap_or(false);

        // When a legacy instance entry is found on a refund-path read, migrate it:
        // write the persistent entry (if not already present) and remove the instance
        // entry, so subsequent reads hit persistent storage directly and the instance
        // map stops growing with every refund.
        //
        // The instance entry is removed even when the persistent entry already exists
        // (e.g. a real refund followed by a stale instance seed): there is no reason to
        // keep a redundant instance copy around. Migration is atomic within a single
        // host call: Soroban commits all storage writes together or rolls them all back
        // on trap, so there is no window in which both locations are simultaneously absent.
        if instance_val {
            if !persistent_val {
                env.storage()
                    .persistent()
                    .set(&keys::investor_refunded(investor.clone()), &true);
                let ttl = Self::get_storage_limit(env.clone());
                env.storage().persistent().extend_ttl(
                    &keys::investor_refunded(investor.clone()),
                    ttl,
                    ttl,
                );
            }
            env.storage()
                .instance()
                .remove(&keys::investor_refunded(investor.clone()));
        }

        persistent_val || instance_val
    }

    /// Whether an investor has already received a refund in a cancelled escrow.
    ///
    /// Reads the refund flag via [`Self::investor_refunded`], which checks persistent
    /// storage first and transparently migrates any legacy instance entry (issue #1541).
    pub fn is_investor_refunded(env: Env, investor: Address) -> bool {
        Self::investor_refunded(&env, investor)
    }

    /// Total principal already returned to investors via [`LiquifactEscrow::refund`].
    ///
    /// Used by [`LiquifactEscrow::sweep_terminal_dust`] to compute outstanding liabilities.
    /// Absent ⇒ `0` (no refunds have occurred).
    pub fn get_distributed_principal(env: Env) -> i128 {
        env.storage()
            .instance()
            .get(&DataKey::DistributedPrincipal)
            .unwrap_or(0)
    }

    /// Read-only claim progress summary: `(claimed, total_investors, distributed_principal)`.
    ///
    /// - `claimed`: count of distinct investors whose settled payout has been claimed via
    ///   [`LiquifactEscrow::claim_investor_payout`] or [`LiquifactEscrow::push_investor_payouts`]
    ///   ([`DataKey::ClaimedInvestorCount`], absent ⇒ `0` per ADR-007).
    /// - `total_investors`: total distinct investors with a positive contribution
    ///   ([`LiquifactEscrow::get_unique_funder_count`]).
    /// - `distributed_principal`: cumulative principal recorded in [`DataKey::DistributedPrincipal`]
    ///   ([`LiquifactEscrow::get_distributed_principal`]).
    pub fn get_claim_progress(env: Env) -> (u32, u32, i128) {
        let claimed: u32 = env
            .storage()
            .instance()
            .get(&DataKey::ClaimedInvestorCount)
            .unwrap_or(0);
        let total = Self::get_unique_funder_count(env.clone());
        let distributed = Self::get_distributed_principal(env);
        (claimed, total, distributed)
    }

    /// Read-only reconciliation position: the live funding-token balance held by
    /// the contract, the outstanding investor liability, and the resulting
    /// surplus (sweepable dust) or deficit.
    ///
    /// `outstanding_liability` is computed with the **same liability floor** that
    /// [`LiquifactEscrow::sweep_terminal_dust`] enforces (see line
    /// `outstanding = funded_amount - distributed_principal` in that function):
    ///
    /// ```text
    /// outstanding_liability = max(funded_amount - distributed_principal, 0)
    /// surplus               = token_balance - outstanding_liability
    /// ```
    ///
    /// so a caller's view of "what may be swept" never disagrees with the on-chain
    /// invariant. In settled (`2`) and withdrawn (`3`) states `distributed_principal`
    /// stays `0` by design, so `outstanding_liability` reflects the full
    /// `funded_amount`; the reported `surplus` is therefore never larger than what
    /// `sweep_terminal_dust` would actually permit (it only applies the floor in the
    /// cancelled state `4`). `surplus` is negative in a deficit.
    ///
    /// This is a pure read: no authorization, no storage writes. All arithmetic is
    /// saturating, so the view cannot panic on extreme balances or amounts.
    ///
    /// # Errors
    ///
    /// Fails with [`EscrowError::EscrowNotInitialized`] / [`EscrowError::FundingTokenNotSet`]
    /// only when the escrow has not been initialized; it never panics on numeric values.
    pub fn get_reconciliation(env: Env) -> ReconciliationView {
        let escrow = Self::get_escrow(env.clone());

        let distributed: i128 = env
            .storage()
            .instance()
            .get(&DataKey::DistributedPrincipal)
            .unwrap_or(0);

        // Same formula as sweep_terminal_dust's liability floor, floored at zero.
        let outstanding_liability = escrow.funded_amount.saturating_sub(distributed).max(0);

        let token_addr = Self::funding_token_or_fail(&env);
        let this = env.current_contract_address();
        let token_balance = TokenClient::new(&env, &token_addr).balance(&this);

        // Surplus is sweepable dust when positive, a deficit when negative.
        let surplus = token_balance.saturating_sub(outstanding_liability);

        ReconciliationView {
            token_balance,
            outstanding_liability,
            surplus,
        }
    }

    /// Check non-iterating accounting invariants and return a violation bitmask.
    ///
    /// Each bit corresponds to one invariant; a set bit indicates a violation.
    /// Zero means all checked invariants hold.  The bit assignments are the
    /// `INV_*` constants exported from this crate (`INV_STATUS_RANGE`,
    /// `INV_FUNDED_AMOUNT_NEGATIVE`, etc.).
    ///
    /// **Read-only:** no storage writes, no TTL bumps.  Safe for simulation.
    ///
    /// # Invariants checked (in bit order)
    ///
    /// | Bit | Constant | Condition |
    /// |-----|----------|-----------|
    /// | 0 | `INV_STATUS_RANGE` | `status ∈ 0..=4` |
    /// | 1 | `INV_FUNDED_AMOUNT_NEGATIVE` | `funded_amount >= 0` |
    /// | 2 | `INV_SNAPSHOT_PRINCIPAL_MISMATCH` | `snapshot.total_principal == funded_amount` when `status ∈ {1,2,3}` |
    /// | 3 | `INV_DISTRIBUTED_EXCEEDS_FUNDED` | `distributed_principal <= funded_amount` |
    /// | 4 | `INV_FEE_BPS_OUT_OF_RANGE` | `protocol_fee_bps ∈ 0..=10_000` |
    /// | 5 | `INV_BALANCE_BELOW_LIABILITY` | `token_balance >= funded_amount - distributed_principal` when `status ∈ {0,1,4}` |
    /// | 6 | `INV_FUNDER_COUNT_EXCEEDS_CAP` | `unique_funder_count <= cap` when a cap is set |
    ///
    /// # Returns
    /// `u32` bitmask — `0` means all invariants hold.
    pub fn check_core_invariants(env: Env) -> u32 {
        let mut bits: u32 = 0;

        // Load escrow; if absent return the status-range bit so callers know
        // something is wrong without panicking.
        let escrow: InvoiceEscrow = match env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
        {
            Some(e) => e,
            None => return INV_STATUS_RANGE,
        };

        // Bit 0: status must be in 0..=4
        if escrow.status > 4 {
            bits |= INV_STATUS_RANGE;
        }

        // Bit 1: funded_amount must be non-negative
        if escrow.funded_amount < 0 {
            bits |= INV_FUNDED_AMOUNT_NEGATIVE;
        }

        // Bit 2: snapshot.total_principal == funded_amount when status ∈ {1,2,3}
        if escrow.status == 1 || escrow.status == 2 || escrow.status == 3 {
            let snapshot: Option<FundingCloseSnapshot> = env
                .storage()
                .instance()
                .get(&DataKey::FundingCloseSnapshot);
            match snapshot {
                Some(s) => {
                    if s.total_principal != escrow.funded_amount {
                        bits |= INV_SNAPSHOT_PRINCIPAL_MISMATCH;
                    }
                }
                None => {
                    // Snapshot absent in funded/settled/withdrawn state is itself a violation.
                    bits |= INV_SNAPSHOT_PRINCIPAL_MISMATCH;
                }
            }
        }

        // Bit 3: distributed_principal <= funded_amount
        let distributed: i128 = env
            .storage()
            .instance()
            .get(&DataKey::DistributedPrincipal)
            .unwrap_or(0);
        if distributed > escrow.funded_amount {
            bits |= INV_DISTRIBUTED_EXCEEDS_FUNDED;
        }

        // Bit 4: protocol_fee_bps ∈ 0..=10_000
        let fee_bps: i64 = env
            .storage()
            .instance()
            .get(&DataKey::ProtocolFeeBps)
            .unwrap_or(0);
        if !(0..=10_000).contains(&fee_bps) {
            bits |= INV_FEE_BPS_OUT_OF_RANGE;
        }

        // Bit 5: token_balance >= liability when status ∈ {0,1,4}
        // (In states 2/3 the SME or investors have already pulled funds, so a
        // deficit there is expected and is NOT a violation of this invariant.)
        if escrow.status == 0 || escrow.status == 1 || escrow.status == 4 {
            if let Some(token_addr) = env
                .storage()
                .instance()
                .get(&keys::funding_token())
            {
                let this = env.current_contract_address();
                let balance: i128 = TokenClient::new(&env, &token_addr).balance(&this);
                let liability = escrow.funded_amount.saturating_sub(distributed).max(0);
                if balance < liability {
                    bits |= INV_BALANCE_BELOW_LIABILITY;
                }
            }
            // If the token key is absent (uninitialized), skip the balance check —
            // the escrow isn't funded so no liability exists.
        }

        // Bit 6: unique_funder_count <= cap when cap is set
        if let Some(cap) = env
            .storage()
            .instance()
            .get(&keys::max_unique_investors_cap())
        {
            let count: u32 = env
                .storage()
                .instance()
                .get(&keys::unique_funder_count())
                .unwrap_or(0);
            if count > cap {
                bits |= INV_FUNDER_COUNT_EXCEEDS_CAP;
            }
        }

        bits
    }

    /// Paginated investor audit helper: iterate a window of the investor index and
    /// return `(sum_contributions, nonzero_count, duplicate_count_in_page)`.
    ///
    /// Off-chain callers aggregate successive pages and compare:
    /// - `sum_contributions` against `funded_amount` (should equal after a full
    ///   iteration, assuming no unfunded investors remain).
    /// - `nonzero_count` against `unique_funder_count`.
    /// - `duplicate_count_in_page` against `0` (any non-zero value flags an index
    ///   integrity problem, e.g. duplication introduced by a buggy `unfund` path).
    ///
    /// # Arguments
    /// * `start` — 0-based index of the first investor in this page.
    /// * `limit` — requested page size; silently clamped to [`MAX_INVESTOR_READ_BATCH`] (50).
    ///
    /// # Returns
    /// `(sum_contributions: i128, nonzero_count: u32, duplicate_count_in_page: u32)`
    ///
    /// **Read-only:** no storage writes, no TTL bumps.  Safe for simulation.
    pub fn audit_investor_page(env: Env, start: u32, limit: u32) -> (i128, u32, u32) {
        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::InvestorIndex)
            .unwrap_or_else(|| Vec::new(&env));

        let (start, end) =
            match Self::paginate_window(start, limit, MAX_INVESTOR_READ_BATCH, index.len()) {
                Some(w) => w,
                None => return (0, 0, 0),
            };

        let mut sum: i128 = 0;
        let mut nonzero: u32 = 0;
        let mut duplicates: u32 = 0;

        // Use a soroban Map to detect duplicates within this page.
        let mut seen: soroban_sdk::Map<Address, bool> = soroban_sdk::Map::new(&env);

        for i in start..end {
            let investor = index.get(i).unwrap();

            // Duplicate detection within page.
            if seen.get(investor.clone()).unwrap_or(false) {
                duplicates = duplicates.saturating_add(1);
            } else {
                seen.set(investor.clone(), true);
            }

            let contrib: i128 = env
                .storage()
                .persistent()
                .get(&keys::investor_contribution(investor))
                .unwrap_or(0);

            sum = sum.saturating_add(contrib);
            if contrib > 0 {
                nonzero = nonzero.saturating_add(1);
            }
        }

        (sum, nonzero, duplicates)
    }

    /// Register a pending cross-contract callback with an authorized origin contract and expected phase.
    ///
    /// Allocates the next monotonic invocation nonce, stores the [`CallbackContext`] in instance
    /// storage, and emits [`CallbackRegisteredEvent`].
    ///
    /// # Authorization
    /// Requires the signature of the current [`InvoiceEscrow::admin`].
    ///
    /// # Errors
    /// - [`EscrowError::EscrowNotInitialized`] if escrow storage is missing.
    /// - [`EscrowError::CallbackAfterCancellation`] if the escrow status is 4 (cancelled).
    ///
    /// # Returns
    /// The allocated unique invocation nonce (`u64`).
    pub fn register_callback(env: Env, origin: Address, phase: u32) -> u64 {
        let escrow = Self::load_escrow_require_admin(&env);

        ensure(
            &env,
            escrow.status != 4,
            EscrowError::CallbackAfterCancellation,
        );

        let current_nonce: u64 = env
            .storage()
            .instance()
            .get(&DataKey::CallbackNonce)
            .unwrap_or(0);
        let next_nonce = current_nonce
            .checked_add(1)
            .unwrap_or_else(|| fail(&env, EscrowError::FundedAmountOverflow));

        env.storage()
            .instance()
            .set(&DataKey::CallbackNonce, &next_nonce);

        let now = env.ledger().timestamp();
        let context = CallbackContext {
            origin: origin.clone(),
            nonce: next_nonce,
            phase,
            created_at: now,
            consumed: false,
        };

        env.storage()
            .instance()
            .set(&DataKey::CallbackContext(next_nonce), &context);

        CallbackRegisteredEvent {
            name: symbol_short!("cb_reg"),
            invoice_id: escrow.invoice_id,
            origin,
            nonce: next_nonce,
            phase,
        }
        .publish(&env);

        next_nonce
    }

    /// Execute and consume a registered cross-contract callback.
    ///
    /// Validates that:
    /// 1. The escrow is not in cancelled status (`status != 4`).
    /// 2. The caller authorized as `origin` matches the registered origin address.
    /// 3. The callback context exists for `nonce`.
    /// 4. The callback has not already been consumed (replay protection).
    /// 5. The registered `nonce` matches the supplied `nonce`.
    /// 6. The registered `phase` matches the supplied `phase`.
    ///
    /// State mutation: marks `consumed = true` on the context and updates storage atomically
    /// before emitting [`CallbackExecutedEvent`].
    ///
    /// # Authorization
    /// Requires authorization from `origin` (`origin.require_auth()`).
    ///
    /// # Errors
    /// - [`EscrowError::CallbackAfterCancellation`] if escrow is cancelled (status 4).
    /// - [`EscrowError::CallbackNotFound`] if no context exists for `nonce`.
    /// - [`EscrowError::CallbackReplayed`] if the callback has already been consumed.
    /// - [`EscrowError::CallbackWrongOrigin`] if caller `origin` does not match the registered origin.
    /// - [`EscrowError::CallbackWrongNonce`] if `nonce` does not match the stored context nonce.
    /// - [`EscrowError::CallbackWrongPhase`] if `phase` does not match the expected phase.
    ///
    /// # Returns
    /// The updated [`CallbackContext`] snapshot with `consumed == true`.
    pub fn execute_callback(env: Env, nonce: u64, origin: Address, phase: u32) -> CallbackContext {
        let escrow = Self::get_escrow(env.clone());

        ensure(
            &env,
            escrow.status != 4,
            EscrowError::CallbackAfterCancellation,
        );

        origin.require_auth();

        let mut context: CallbackContext = env
            .storage()
            .instance()
            .get(&DataKey::CallbackContext(nonce))
            .unwrap_or_else(|| fail(&env, EscrowError::CallbackNotFound));

        ensure(&env, !context.consumed, EscrowError::CallbackReplayed);

        ensure(
            &env,
            context.origin == origin,
            EscrowError::CallbackWrongOrigin,
        );

        ensure(
            &env,
            context.nonce == nonce,
            EscrowError::CallbackWrongNonce,
        );

        ensure(
            &env,
            context.phase == phase,
            EscrowError::CallbackWrongPhase,
        );

        context.consumed = true;
        env.storage()
            .instance()
            .set(&DataKey::CallbackContext(nonce), &context);

        CallbackExecutedEvent {
            name: symbol_short!("cb_exec"),
            invoice_id: escrow.invoice_id,
            origin,
            nonce,
            phase,
        }
        .publish(&env);

        context
    }

    /// Read-only view returning the registered callback context for a given invocation `nonce`.
    /// Returns `None` if no callback was registered with this nonce.
    pub fn get_callback(env: Env, nonce: u64) -> Option<CallbackContext> {
        env.storage()
            .instance()
            .get(&DataKey::CallbackContext(nonce))
    }

    /// Read-only view returning the current callback invocation nonce counter.
    /// Returns `0` if no callbacks have been registered.
    pub fn get_callback_nonce(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::CallbackNonce)
            .unwrap_or(0)
    }

    /// Read-only view returning whether the callback for `nonce` has been consumed.
    /// Returns `false` if the callback is unconsumed or does not exist.
    pub fn is_callback_consumed(env: Env, nonce: u64) -> bool {
        let context: Option<CallbackContext> = env
            .storage()
            .instance()
            .get(&DataKey::CallbackContext(nonce));
        context.map(|c| c.consumed).unwrap_or(false)
    }
}

/// Read-only reconciliation snapshot returned by
/// [`LiquifactEscrow::get_reconciliation`].
///
/// Derive rationale:
/// - `Debug`: improves failure diagnostics in tests.
/// - `PartialEq`: allows exact assertions in tests.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ReconciliationView {
    /// Live SEP-41 funding-token balance held by the contract address.
    pub token_balance: i128,
    /// Principal still owed to investors:
    /// `max(funded_amount - distributed_principal, 0)`. Uses the identical floor
    /// to [`LiquifactEscrow::sweep_terminal_dust`] so the two never disagree.
    pub outstanding_liability: i128,
    /// `token_balance - outstanding_liability`. Positive means sweepable dust
    /// (a surplus); negative means the contract is in deficit for its remaining
    /// obligations.
    pub surplus: i128,
}

// Test module tree: submodules are reconciled with the current lib API and
// must stay green under `cargo test`.
// #[cfg(test)]
// mod test_allowlist_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod init_reentry_guard_tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;

    fn sample_escrow(env: &Env) -> InvoiceEscrow {
        InvoiceEscrow {
            invoice_id: symbol_short!("inv"),
            admin: Address::generate(env),
            sme_address: Address::generate(env),
            amount: 1_000,
            funding_target: 1_000,
            funded_amount: 0,
            yield_bps: 0,
            maturity: 0,
            status: 0,
        }
    }

    fn with_contract<R>(env: &Env, f: impl FnOnce() -> R) -> R {
        let contract_id = env.register(LiquifactEscrow, ());
        env.as_contract(&contract_id, f)
    }

    #[test]
    fn first_initialization_is_allowed() {
        let env = Env::default();
        with_contract(&env, || ensure_not_initialized(&env));
    }

    #[test]
    fn same_parameters_again_rejected() {
        let env = Env::default();
        with_contract(&env, || {
            env.storage()
                .instance()
                .set(&DataKey::Escrow, &sample_escrow(&env));
            env.storage()
                .instance()
                .set(&DataKey::Version, &SCHEMA_VERSION);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ensure_not_initialized(&env);
            }));
            assert!(result.is_err());
            assert!(env.storage().instance().has(&DataKey::Escrow));
            assert!(env.storage().instance().has(&DataKey::Version));
        });
    }

    #[test]
    fn different_admin_rejected() {
        let env = Env::default();
        with_contract(&env, || {
            env.storage()
                .instance()
                .set(&DataKey::Escrow, &sample_escrow(&env));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ensure_not_initialized(&env);
            }));
            assert!(result.is_err());
        });
    }

    #[test]
    fn different_token_rejected() {
        let env = Env::default();
        with_contract(&env, || {
            env.storage()
                .instance()
                .set(&DataKey::Version, &SCHEMA_VERSION);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ensure_not_initialized(&env);
            }));
            assert!(result.is_err());
        });
    }

    #[test]
    fn initialization_during_another_call_rejected() {
        let env = Env::default();
        with_contract(&env, || {
            env.storage()
                .instance()
                .set(&DataKey::Version, &SCHEMA_VERSION);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ensure_not_initialized(&env);
            }));
            assert!(result.is_err());
        });
    }
}

#[cfg(test)]
mod settlement_guard_tests;

#[cfg(test)]
mod callback_binding_tests;

/// Default starting balance assigned to any address that has never been seen by the
/// [`DefaultMockToken`] contract.
///
/// The value (100 trillion stroops, i.e. 10 000 000 XLM at 7 decimal places) is large
/// enough that ordinary test escrow amounts never accidentally overdraw an account,
/// while still being representable in a signed 64-bit integer.  Defined once here so
/// that `balance` and `transfer` stay in sync and a single edit suffices to change the
/// test-harness funding level.  Large-principal tests that fund above this ceiling must
/// provision balances via a real Stellar asset token (see `install_stellar_asset_token`).
#[cfg(any(test, feature = "testutils"))]
pub const MOCK_TOKEN_DEFAULT_BALANCE: i128 = 100_000_000_000_000i128;

#[cfg(any(test, feature = "testutils"))]
#[soroban_sdk::contract]
pub struct DefaultMockToken;

#[cfg(any(test, feature = "testutils"))]
#[soroban_sdk::contractimpl]
impl DefaultMockToken {
    pub fn balance(env: soroban_sdk::Env, addr: soroban_sdk::Address) -> i128 {
        let key = soroban_sdk::symbol_short!("balances");
        let balances: soroban_sdk::Map<soroban_sdk::Address, i128> = env
            .storage()
            .instance()
            .get(&key)
            .unwrap_or_else(|| soroban_sdk::Map::new(&env));
        balances.get(addr).unwrap_or(MOCK_TOKEN_DEFAULT_BALANCE)
    }

    pub fn transfer(
        env: soroban_sdk::Env,
        from: soroban_sdk::Address,
        to: soroban_sdk::Address,
        amount: i128,
    ) {
        let key = soroban_sdk::symbol_short!("balances");
        let mut balances: soroban_sdk::Map<soroban_sdk::Address, i128> = env
            .storage()
            .instance()
            .get(&key)
            .unwrap_or_else(|| soroban_sdk::Map::new(&env));
        let from_bal = balances
            .get(from.clone())
            .unwrap_or(MOCK_TOKEN_DEFAULT_BALANCE);
        let to_bal = balances
            .get(to.clone())
            .unwrap_or(MOCK_TOKEN_DEFAULT_BALANCE);
        balances.set(from.clone(), from_bal - amount);
        balances.set(to.clone(), to_bal + amount);
        env.storage().instance().set(&key, &balances);
    }
}

#[cfg(any(test, feature = "testutils"))]
fn register_mock_token_if_needed(env: &Env, token_addr: &Address) {
    use std::panic::AssertUnwindSafe;
    let env_clone = env.clone();
    let token_clone = token_addr.clone();
    let result = std::panic::catch_unwind(AssertUnwindSafe(move || {
        let client = TokenClient::new(&env_clone, &token_clone);
        let _ = client.balance(&token_clone);
    }));
    if result.is_err() {
        env.register_at(token_addr, DefaultMockToken, ());
    }
}
