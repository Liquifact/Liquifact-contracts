# Escrow Read API

Complete catalog of all public read-only views on `LiquifactEscrow`. All functions are pure reads:
no state mutation, no authorization required unless specified otherwise.

**Integrator note:** Return types, defaults, and absent-key behavior documented for each view match
the on-chain implementation exactly. Off-chain tooling should use these views rather than
re-implementing storage reads to guarantee identical semantics.

---

## Index

**Core Escrow State:**
- [get_escrow](#get_escrow--invoiceescrow)
- [get_version](#get_version--u32)
- [get_escrow_summary](#get_escrow_summary--escrowsummary)
- [get_beneficiary](#get_beneficiary--optionaddress)

**Immutable Bindings:**
- [get_funding_token](#get_funding_token--address)
- [get_treasury](#get_treasury--address)
- [get_registry_ref](#get_registry_ref--optionaddress)

**Admin & Governance:**
- [get_pending_admin](#get_pending_admin--optionaddress)
- [get_pending_admin_expiry](#get_pending_admin_expiry--optionu64)
- [get_pending_admin_remaining_secs](#get_pending_admin_remaining_secs--optionu64)
- [get_legal_hold](#get_legal_hold--bool)
- [get_legal_hold_clear_delay](#get_legal_hold_clear_delay--u64)
- [get_legal_hold_clearable_at](#get_legal_hold_clearable_at--optionu64)

**Funding Constraints:**
- [get_funding_deadline](#get_funding_deadline--optionu64)
- [is_funding_expired](#is_funding_expired--bool)
- [get_min_contribution_floor](#get_min_contribution_floor--i128)
- [get_max_unique_investors_cap](#get_max_unique_investors_cap--optionu32)
- [get_remaining_investor_slots](#get_remaining_investor_slots--optionu32)
- [get_max_per_investor_cap](#get_max_per_investor_cap--optioni128)
- [get_funding_progress_bps](#get_funding_progress_bps--u32)
- [get_funding_deadline_extensions](#get_funding_deadline_extensions--u32-optionu64)

**Maturity & Settlement:**
- [has_maturity_lock](#has_maturity_lock--bool)
- [get_funding_close_snapshot](#get_funding_close_snapshot--optionfundingclosesnapshot)
- [get_maturity_max_horizon](#get_maturity_max_horizon--u64)

**Tier Lookup:**
- [preview_yield_tier](#preview_yield_tieramount-i128-lock-u64--yieldresolution)

**Per-Investor State:**
- [get_contribution](#get_contributioninvestor-address--i128)
- [get_unique_funder_count](#get_unique_funder_count--u32)
- [get_investor_yield_bps](#get_investor_yield_bpsinvestor-address--i64)
- [get_investor_claim_not_before](#get_investor_claim_not_beforeinvestor-address--u64)
- [is_investor_claimed](#is_investor_claimedinvestor-address--bool)
- [is_investor_refunded](#is_investor_refundedinvestor-address--bool)
- [compute_investor_payout](#compute_investor_payoutinvestor-address--i128)
- [get_claimable_payout](#get_claimable_payoutinvestor-address--i128)
- [get_settlement_pool](#get_settlement_pool--i128)
- [get_investor_position](#get_investor_positioninvestor-address--investorposition)
- [get_investor_positions](#get_investor_positionsstart-u32-limit-u32--vecinvestorposition)
- [get_investor_share_bps](#get_investor_share_bpsinvestor-address--u32)
- [get_investor_freeze](#get_investor_freezeinvestor-address--bool-u32)
- [get_reference_owner](#get_reference_ownerreference-bytesn32--optionaddress)

**Attestations:**
- [get_primary_attestation_hash](#get_primary_attestation_hash--optionbytesn32)
- [get_attestation_append_log](#get_attestation_append_log--vecbytesn32)
- [get_attestation_log_stats](#get_attestation_log_stats--u32-u32)
- [is_attestation_revoked](#is_attestation_revokedindex-u32--bool)

**Collateral Metadata:**
- [get_sme_collateral_commitment](#get_sme_collateral_commitment--optionsmecollateralcommitment)
- [get_collateral_state](#get_collateral_state--collateralstate)

**Allowlist:**
- [is_allowlist_active](#is_allowlist_active--bool)
- [is_investor_allowlisted](#is_investor_allowlistedinvestor-address--bool)
- [get_allowlisted_investors](#get_allowlisted_investorsstart-u32-limit-u32--vecaddress)
- [get_allowlisted_investors_count](#get_allowlisted_investors_count--u32)
- [get_investor_allowlist_expiry](#get_investor_allowlist_expiryinvestor-address--u64)
- [is_investor_allowlist_valid](#is_investor_allowlist_validinvestor-address--bool)

**Distributed Principal:**
- [get_distributed_principal](#get_distributed_principal--i128)
- [get_reconciliation](#get_reconciliation--reconciliationview)

---

## Core Escrow State

### `get_escrow() → InvoiceEscrow`

**Storage key:** `DataKey::Escrow`  
**Signature:** `pub fn get_escrow(env: Env) -> InvoiceEscrow`

Returns the full escrow snapshot containing all core state fields.

**Requires initialization:** Yes — emits [`EscrowError::EscrowNotInitialized`] (code 20) if called before `init`.

**Return value:**
- `InvoiceEscrow` struct with fields: `invoice_id`, `admin`, `sme_address`, `amount`, `funding_target`, `funded_amount`, `yield_bps`, `maturity`, `status`.

---

### `get_version() → u32`

**Storage key:** `DataKey::Version`  
**Signature:** `pub fn get_version(env: Env) -> u32`

Returns the stored schema version written by `init` (see `SCHEMA_VERSION`).

**Requires initialization:** No  
**Default when absent:** `0`

**Return value:**
- `u32` schema version (current production: `6`).
- Returns `0` if called before `init`.

---

### `get_escrow_summary() → EscrowSummary`

**Signature:** `pub fn get_escrow_summary(env: Env) -> EscrowSummary`

Bundles multiple read-only values in a single host invocation, optimizing read latency and gas efficiency for off-chain indexers and frontend rendering.

**Requires initialization:** Yes — panics via `get_escrow` if escrow is not initialized.

**Return value:** `EscrowSummary` struct containing:
- `escrow: InvoiceEscrow` — Full escrow snapshot.
- `has_maturity_lock: bool` — True when `escrow.maturity > 0`.
- `legal_hold: bool` — True if compliance hold is active.
- `funding_close_snapshot: EscrowCloseSnapshot` — Custom option-like enum (`None` or `Some(FundingCloseSnapshot)`).
- `unique_funder_count: u32` — Distinct address count.
- `is_allowlist_active: bool` — Allowlist gate status.
- `schema_version: u32` — Contract schema version.
- `sme_collateral_commitment: CollateralCommitmentSnapshot` — Custom option-like enum (`None` or `Some(SmeCollateralCommitment)`).
- `has_primary_attestation: bool` — Primary attestation binding status.
- `attestation_log_length: u32` — Number of append-log entries.
- `paused: bool` — Operational pause flag; mirrors `is_paused()`. Reads `false` for instances that have never been paused.
- `protocol_fee_bps: i64` — Configured protocol fee in basis points; mirrors `get_protocol_fee_bps()`. Reads `0` for pre-fee instances.

The `paused` and `protocol_fee_bps` fields are read from the same storage keys (`DataKey::Paused`, `DataKey::ProtocolFeeBps`) as their standalone getters, so the summary can never drift from `is_paused()` / `get_protocol_fee_bps()`.

---

### `get_beneficiary() → Option<Address>`

**Storage key:** `DataKey::Escrow` (instance storage, reads `InvoiceEscrow::sme_address`)  
**Signature:** `pub fn get_beneficiary(env: Env) -> Option<Address>`

Returns the current beneficiary (SME) address that receives funded principal on `withdraw`, or `None` when the escrow has not been initialized.

**Requires initialization:** No — returns `None` instead of failing before `init`.  
**Default when absent:** `None` (no `DataKey::Escrow` entry; additive-key read per ADR-007)  
**Authorization:** None — pure read; no `require_auth`, no storage mutation.

**Return value:**
- `None` — escrow not yet initialized.
- `Some(addr)` — the current beneficiary; updated by `rotate_beneficiary`.

---

## Immutable Bindings

### `get_funding_token() → Address`

**Storage key:** `DataKey::FundingToken`  
**Signature:** `pub fn get_funding_token(env: Env) -> Address`

Returns the SEP-41 token contract address bound to this escrow instance at `init`.

**Immutable:** Set once at `init`; cannot change after deploy.  
**Requires initialization:** Yes — emits [`EscrowError::FundingTokenNotSet`] (code 21) if called before `init`.

**Return value:**
- `Address` of the funding token contract.
- This is the only token that `sweep_terminal_dust` may transfer to the treasury.

---

### `get_treasury() → Address`

**Storage key:** `DataKey::Treasury`  
**Signature:** `pub fn get_treasury(env: Env) -> Address`

Returns the protocol treasury address that receives terminal dust sweeps.

**Immutable:** Set once at `init`; cannot change after deploy.  
**Requires initialization:** Yes — emits [`EscrowError::TreasuryNotSet`] (code 22) if called before `init`.

**Return value:**
- `Address` of the treasury.
- The treasury must authorize `sweep_terminal_dust`; the admin cannot sweep unless it is also the treasury.

---

### `get_registry_ref() → Option<Address>`

**Storage key:** `DataKey::RegistryRef`  
**Signature:** `pub fn get_registry_ref(env: Env) -> Option<Address>`

Returns the optional registry contract address supplied at `init`, or `None` when absent.

**Immutable:** Set once at `init`; cannot change after deploy.  
**Requires initialization:** No  
**Default when absent:** `None`

**Non-authority model:**
- `RegistryRef` is a **read-only discoverability hint** for off-chain indexers only.
- No on-chain logic in this contract reads or calls this address.
- Its presence **does not** prove registry membership; call the registry contract directly to verify.
- The key is omitted from instance storage entirely when `registry = None` at `init`.

**Return value:**
- `Some(Address)` when a registry was configured.
- `None` otherwise.

---

## Admin & Governance

### `get_pending_admin() → Option<Address>`

**Storage key:** `DataKey::PendingAdmin`  
**Signature:** `pub fn get_pending_admin(env: Env) -> Option<Address>`

Returns the proposed successor admin waiting for `accept_admin`, or `None` when no handover is in progress.

**Requires initialization:** No  
**Default when absent:** `None`

**Return value:**
- `Some(Address)` when a handover is pending.
- `None` when no `propose_admin` has been issued, or after a successful `accept_admin`.

### `get_pending_admin_expiry() → Option<u64>`

**Storage key:** `DataKey::PendingAdminExpiry`

**Signature:** `pub fn get_pending_admin_expiry(env: Env) -> Option<u64>`

Returns the absolute ledger timestamp recorded by `propose_admin`, or `None` when no expiry has been recorded.

**Requires initialization:** No

**Default when absent:** `None`

**Return value:**
- `Some(timestamp)` when a handover proposal with an expiry exists.
- `None` before `propose_admin`, after `accept_admin`, after `cancel_pending_admin`, or when no expiry key is present.

### `get_pending_admin_remaining_secs() → Option<u64>`

**Storage keys:** `DataKey::PendingAdmin`, `DataKey::PendingAdminExpiry`

**Signature:** `pub fn get_pending_admin_remaining_secs(env: Env) -> Option<u64>`

Returns the pending-admin proposal's remaining validity window computed against `Env::ledger().timestamp()`.

**Requires initialization:** No

**Default when absent:** `None`

**Return value:**
- `None` when no pending admin proposal is active.
- `Some(expiry - now)` while `now < expiry`.
- `Some(0)` when `now >= expiry`, using saturating arithmetic.

**Boundary parity with `accept_admin`:**
- At `now == expiry`, this view returns `Some(0)` and `accept_admin` still accepts the proposal.
- At `now > expiry`, this view still returns `Some(0)` and `accept_admin` rejects with `AdminProposalExpired`.
- Pure read: no authorization, no storage writes, no TTL bump.

---

## `get_remaining_funding_capacity() → i128`

**Storage key:** `DataKey::Escrow`

Returns the remaining funding capacity before the funding target is reached.

- **Calculation**: `funding_target.saturating_sub(funded_amount)` clamped at `0` (via `.max(0)`) so it never goes negative when over-funded.
- **Informational only**: This view is for frontend guidance. The `fund` method may still accept deposits that over-fund past the target while the escrow status is `0` (Open).
- **No authorization**: Pure read; no auth or signature required.
- **Complexity**:
  - Time Complexity: $O(1)$ read from storage.
  - Space Complexity: $O(1)$ in-memory calculation.
- Panics with `"Escrow not initialized"` before `init`.

---

## `get_version() → u32`

**Storage key:** `DataKey::LegalHold`  
**Signature:** `pub fn get_legal_hold(env: Env) -> bool`

Returns `true` when a compliance hold is active; blocks `settle`, `withdraw`, `claim_investor_payout`, `fund`, and `sweep_terminal_dust`.

**Requires initialization:** No  
**Default when absent:** `false`

---

## `is_fully_funded() → bool`

**Derived from:** `DataKey::Escrow` (`funded_amount`, `funding_target`)

Returns `true` when `funded_amount >= funding_target`.

### Purpose

Exposes the contract's authoritative funding-completion predicate as a pure read view so
frontends no longer need to reimplement the funding logic client-side. Frontends and
indexers should call this view instead of reading `get_escrow()` and comparing fields
manually, because this view exactly mirrors the predicate used internally by the funding
transition logic and is therefore guaranteed to stay in sync with any future changes.

### Return value

| Condition | Returns |
|-----------|---------|
| `funded_amount < funding_target` | `false` |
| `funded_amount == funding_target` | `true` |
| `funded_amount > funding_target` | `true` |

### Exact predicate

```text
funded_amount >= funding_target
```

This is identical to the condition in `fund_impl` that transitions `status` from `0`
(open) to `1` (funded).

### Atomicity note

A `true` result before the funded status transition cannot occur because the transition
is atomic: `funded_amount` is updated and `status` is set to `1` in the same storage
write within `fund_impl`. Consequently `is_fully_funded() == true` implies `status == 1`.

### Authorization

None — pure read; no auth required, no state mutation, no side effects.

---

## `get_legal_hold() → bool`

**Storage key:** `DataKey::LegalHoldClearDelay`  
**Signature:** `pub fn get_legal_hold_clear_delay(env: Env) -> u64`

Returns the configured minimum delay (in seconds) between `request_clear_legal_hold` and `set_legal_hold(false)`.

**Requires initialization:** No  
**Default when absent:** `0` (no delay enforced; hold can be cleared immediately)

---

### `get_legal_hold_clearable_at() → Option<u64>`

**Storage key:** `DataKey::LegalHoldClearableAt`  
**Signature:** `pub fn get_legal_hold_clearable_at(env: Env) -> Option<u64>`

Returns the earliest ledger timestamp at which a pending legal-hold clear may be applied, or `None` when no clear request has been recorded.

**Requires initialization:** No  
**Default when absent:** `None`

**Return value:**
- `Some(timestamp)` after `request_clear_legal_hold` is called.
- `None` when no request is pending (or after a successful clear removes the key).

---

## Funding Constraints

### `get_funding_deadline() → Option<u64>`

**Storage key:** `DataKey::FundingDeadline`  
**Signature:** `pub fn get_funding_deadline(env: Env) -> Option<u64>`

Returns the optional funding deadline (ledger timestamp). After this timestamp passes, `fund` calls are rejected.

**Requires initialization:** No  
**Default when absent:** `None` (no deadline — funding is open indefinitely)

**Return value:**
- `Some(timestamp)` when configured at `init`.
- `None` when no deadline was set.

---

### `is_funding_expired() → bool`

**Signature:** `pub fn is_funding_expired(env: Env) -> bool`

Returns `true` when a funding deadline is set **and** `Env::ledger().timestamp() > deadline`.

**Requires initialization:** No  
**Default when absent:** `false` (no deadline set → never expired)

**Logic:**
```
if FundingDeadline exists:
    return ledger.timestamp() > deadline
else:
    return false
```

---

### `get_min_contribution_floor() → i128`

**Storage key:** `DataKey::MinContributionFloor`  
**Signature:** `pub fn get_min_contribution_floor(env: Env) -> i128`

Returns the minimum per-call funding amount in token base units. Applies to every `fund` / `fund_with_commitment` call.

**Requires initialization:** No (but written as `0` at `init`)  
**Default when absent:** `0` (no extra floor beyond "amount must be positive")

**Notes:**
- The floor applies to **each individual deposit**, not to cumulative principal.
- Written as `0` even when unconfigured at `init`, so reads always succeed post-init.

---

### `get_max_unique_investors_cap() → Option<u32>`

**Storage key:** `DataKey::MaxUniqueInvestorsCap`  
**Signature:** `pub fn get_max_unique_investors_cap(env: Env) -> Option<u32>`

Returns the optional cap on distinct investor addresses. Reflects the current stored cap, including any reduction via `lower_max_unique_investors`.

**Requires initialization:** No  
**Default when absent:** `None` (unlimited investors)

**Return value:**
- `Some(u32)` when configured.
- `None` when no cap was set at `init`.

---

### `get_remaining_investor_slots() -> Option<u32>`

**Signature:** `pub fn get_remaining_investor_slots(env: Env) -> Option<u32>`

Returns the number of remaining investor slots before the `MaxUniqueInvestorsCap` is reached. This safely resolves the gap between the cap and the `get_unique_funder_count`. 

**Requires initialization:** No  
**Default when absent:** `None` (unlimited investors)

**Return value:**
- `None` when no cap is configured (i.e., the escrow accepts unlimited distinct investors).
- `Some(u32)` indicating the exact remaining capacity of new distinct investors. Calculated as `cap - unique_funder_count`. Floored at zero (saturating subtraction) ensuring it stays completely consistent and safe even if the cap is reduced via `lower_max_unique_investors`.

---

### `get_max_per_investor_cap() → Option<i128>`

**Storage key:** `DataKey::MaxPerInvestorCap`  
**Signature:** `pub fn get_max_per_investor_cap(env: Env) -> Option<i128>`

Returns the optional immutable cap on cumulative principal for a single investor address.

**Requires initialization:** No  
**Default when absent:** `None` (unlimited per-investor)

**Return value:**
- `Some(i128)` when configured at `init`.
- `None` when unconfigured.

---

### `get_funding_progress_bps() → u32`

**Storage key:** `DataKey::Escrow` (instance storage; reads `funded_amount` and `funding_target`)  
**Signature:** `pub fn get_funding_progress_bps(env: Env) -> u32`

Returns funding progress in basis points (`0..=10_000`), computed as:

```text
min(10_000, floor(funded_amount * 10_000 / funding_target))
```

**Requires initialization:** Yes — calls `get_escrow`, emitting `EscrowError::EscrowNotInitialized` (code 20) if called before `init`.  
**Default when absent:** No default — `DataKey::Escrow` absent fails with `EscrowNotInitialized`.  
**Authorization:** None — pure read; no storage mutation.

**Rounding:** floor (truncating integer division toward zero; all operands are non-negative).

**Return value:**
- `0` when `funded_amount <= 0` or `funding_target <= 0`, or when progress is below 1 bps.
- Capped at `10_000` (100.00%) when `funded_amount >= funding_target`.
- Multiplication and division use checked `i128` arithmetic; overflow emits `EscrowError::FundingProgressArithmeticOverflow` (code 316).

---

### `get_funding_deadline_extensions() → (u32, Option<u64>)`

**Storage keys:** `DataKey::FundingDeadlineExtensionCount`, `DataKey::OriginalFundingDeadline` (instance storage)  
**Signature:** `pub fn get_funding_deadline_extensions(env: Env) -> (u32, Option<u64>)`

Returns `(count, original)` where `count` is the number of accepted funding-deadline extensions and `original` is the deadline value that was current when the first extension was accepted.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `(0, None)` — no extensions have been accepted.  
**Authorization:** None — pure read; no storage mutation.

**Return value:**
- `count` — extensions accepted so far (`0` if none).
- `original` — `Some(deadline)` once at least one extension has been accepted; `None` otherwise.

**Notes:** At most `MAX_FUNDING_DEADLINE_EXTENSIONS` (3) extensions may be accepted per escrow instance, with cumulative extension time capped by `MAX_FUNDING_DEADLINE_TOTAL_EXTENSION_SECS` (2,592,000 seconds / 30 days).

---

## Maturity & Settlement

### `has_maturity_lock() → bool`

**Derived from:** `DataKey::Escrow.maturity`  
**Signature:** `pub fn has_maturity_lock(env: Env) -> bool`

Returns `true` when `InvoiceEscrow::maturity > 0` and `settle()` is gated by ledger time.

**Requires initialization:** Yes — calls `get_escrow` internally.

**Logic:**
```
return get_escrow().maturity > 0
```

**Return value:**
- `true` — settlement requires `Env::ledger().timestamp() >= maturity`.
- `false` — `maturity == 0`; no time lock, funded escrow can settle immediately.

---

### `get_funding_close_snapshot() → Option<FundingCloseSnapshot>`

**Storage key:** `DataKey::FundingCloseSnapshot`  
**Signature:** `pub fn get_funding_close_snapshot(env: Env) -> Option<FundingCloseSnapshot>`

Returns the pro-rata denominator snapshot captured exactly once when the escrow first transitioned from open (0) to funded (1).

**Requires initialization:** No  
**Default when absent:** `None` (escrow has not yet reached funded status)

**Immutable once written:** the snapshot is never updated after the status-0-to-1 transition.

**Return value:**
- `None` until the escrow reaches `status == 1`.
- `Some(FundingCloseSnapshot)` with fields:
  - `total_principal: i128` — `funded_amount` at close (includes over-funding past target).
  - `funding_target: i128` — Snapshot of target at close time.
  - `closed_at_ledger_timestamp: u64` — Ledger timestamp of the funding transition.
  - `closed_at_ledger_sequence: u32` — Ledger sequence at transition.

---

### `get_maturity_max_horizon() → u64`

**Storage key:** `DataKey::MaturityMaxHorizon` (instance storage)  
**Signature:** `pub fn get_maturity_max_horizon(env: Env) -> u64`

Returns the currently configured maximum maturity horizon in seconds from ledger time. Updated by `update_maturity_max_horizon`.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `DEFAULT_MATURITY_MAX_HORIZON_SECS` = `157_680_000` (~5 years; returned when the key is absent, additive-key read per ADR-007).  
**Authorization:** None — pure read; no storage mutation.

**Notes:** Configurable updates are bounded to `MIN_MATURITY_MAX_HORIZON_SECS` (86,400) ..= `MAX_MATURITY_MAX_HORIZON_SECS` (315,360,000).

Historical alias of [`get_effective_yield_bps`](#get_effective_yield_bpsinvestor-address--i64) —
same return value, documented around the per-investor storage slot.

---

## `get_effective_yield_bps(investor: Address) → i64`

**Storage key:** `DataKey::InvestorEffectiveYield(investor)`, falling back to `DataKey::Escrow.yield_bps`

Returns the **resolved effective yield (bps)** the investor would receive at settlement — exactly the
rate `compute_investor_payout` applies when computing the coupon. The resolution is identical to the
payout math:

```text
effective_yield_bps = InvestorEffectiveYield(investor)   // tier locked at first deposit
                      .unwrap_or(escrow.yield_bps)        // else the escrow base yield
```

| Investor state | Returns |
| --- | --- |
| Tiered (funded via `fund_with_commitment`) | the tier `yield_bps` selected at first deposit |
| Base-only / non-tiered | the escrow base `yield_bps` |
| Unknown (never funded) | the escrow base `yield_bps` |

### Stored vs resolved

`DataKey::InvestorEffectiveYield` is the **stored** per-investor slot: present only after a tiered
first deposit, absent otherwise. This view returns the **resolved** value — the stored slot when
present, otherwise the base-yield fallback — so integrators read the same number the payout math uses
without re-implementing the `unwrap_or` fallback themselves.

`get_investor_yield_bps` returns the same value; prefer `get_effective_yield_bps` when the intent is
"the rate `compute_investor_payout` will actually apply."

---

## Tier Lookup

### `preview_yield_tier(amount: i128, lock: u64) → YieldResolution`

**Signature:** `pub fn preview_yield_tier(env: Env, amount: i128, lock: u64) -> YieldResolution`

Pure read — no auth, no storage writes, safe for simulation.

Returns a [`YieldResolution`](#yieldresolution) for a hypothetical first deposit of `amount`
with `lock` seconds of commitment, using the **exact same tier-selection rule** applied by
`fund_with_commitment`. This lets a prospective investor see which tier they would receive before
depositing, without re-implementing the selection logic.

The `amount` parameter mirrors the `fund_with_commitment` signature. In the current release, tier
selection is lock-only; `amount` is accepted for API parity and forward-compatibility.

**Return fields (`YieldResolution`):**

| Condition | `effective_yield_bps` | `matched_lock_secs` |
|---|---|---|
| No `YieldTierTable` configured | escrow base `yield_bps` | `0` |
| `lock == 0` | escrow base `yield_bps` | `0` |
| `lock` below every tier threshold | escrow base `yield_bps` | `0` |
| `lock >= min_lock_secs` of a tier | highest qualifying tier's `yield_bps` | that tier's `min_lock_secs` |

> **Note:** this preview reflects the rule applied at **first deposit only**. A follow-on
> `fund` call does not re-select a tier.

**Security note:** the preview is guaranteed to agree with `fund_with_commitment` because it delegates
to the same internal `effective_yield_for_commitment` helper — there is no separate selection path.

---

### `YieldResolution`

Named return type for [`preview_yield_tier`](#preview_yield_tieramount-i128-lock-u64--yieldresolution)
and the internal `effective_yield_for_commitment` helper.

| Field | Type | Description |
|---|---|---|
| `effective_yield_bps` | `i64` | Resolved yield in basis points. Equals the escrow base yield when no tier matched, or the highest qualifying tier's `yield_bps` otherwise. |
| `matched_lock_secs` | `u64` | `min_lock_secs` of the matched tier, or `0` when base yield applies (no tier table, empty table, zero-lock, or no qualifying tier). |

---

## Per-Investor State

### `get_contribution(investor: Address) → i128`

**Storage key:** `DataKey::InvestorContribution(investor)` (persistent)  
**Signature:** `pub fn get_contribution(env: Env, investor: Address) -> i128`

Returns the cumulative principal contributed by `investor` in token base units.

**Requires initialization:** No  
**Default when absent:** `0` (never contributed)  
**Storage type:** Persistent (independent TTL per address; see ADR-007)

---

### `get_contributions(investors: Vec<Address>) → Vec<i128>`

**Storage key:** `DataKey::InvestorContribution(investor)` (persistent, one read per input)
**Signature:** `pub fn get_contributions(env: Env, investors: Vec<Address>) -> Vec<i128>`

Returns one contribution amount per supplied address, preserving input order. Unknown addresses
return `0`, matching `get_contribution`.

**Requires initialization:** No
**Default when absent:** `0` per address
**Batch bound:** `investors.len() <= MAX_INVESTOR_READ_BATCH` (50)
**Error:** `EscrowError::ContributionReadBatchTooLarge` when the input exceeds the bound
**Security note:** Pure read-only; performs no authorization, storage writes, or TTL extension.

---

### `get_unique_funder_count() → u32`

**Storage key:** `DataKey::UniqueFunderCount`  
**Signature:** `pub fn get_unique_funder_count(env: Env) -> u32`

Returns the count of distinct investor addresses with non-zero contributions. Initialized to `0` at `init`.

**Requires initialization:** No (but written as `0` at `init`)  
**Default when absent:** `0`

**Notes:** counts distinct chain accounts, not real-world persons (Sybil resistance is not a goal of this counter).

---

### `get_investor_yield_bps(investor: Address) → i64`

**Storage key:** `DataKey::InvestorEffectiveYield(investor)` (persistent)  
**Signature:** `pub fn get_investor_yield_bps(env: Env, investor: Address) -> i64`

Returns the effective annualized yield in basis points locked in at the investor's first deposit.

**Requires initialization:** Yes — reads `get_escrow()` for the base yield fallback.  
**Default when absent:** falls back to `InvoiceEscrow::yield_bps` (base yield for legacy / simple `fund` positions)  
**Storage type:** Persistent

**Return value:**
- Investor's tier-selected `yield_bps` when set via `fund_with_commitment`.
- Base `InvoiceEscrow::yield_bps` for simple `fund` deposits or pre-v2 positions.

---

### `get_investor_share_bps(investor: Address) → u32`

**Storage keys:** `DataKey::InvestorContribution(investor)` (persistent), `DataKey::Escrow` (instance storage; reads `funded_amount`)  
**Signature:** `pub fn get_investor_share_bps(env: Env, investor: Address) -> u32`

Returns the investor's read-only pro-rata share of the **current** funded total in basis points, computed as:

```text
min(10_000, floor(contribution * 10_000 / funded_amount))
```

**Requires initialization:** Yes — calls `get_escrow`, emitting `EscrowError::EscrowNotInitialized` (code 20) if called before `init`.  
**Default when absent:** `0` when `DataKey::InvestorContribution(investor)` is absent, `funded_amount <= 0`, or the recorded contribution is `<= 0`.  
**Authorization:** None — pure read; no storage mutation.

**Rounding:** floor (truncating integer division toward zero; all operands are non-negative).

**Return value:**
- `0` when there is no funded amount or the investor has no positive recorded contribution.
- Otherwise the capped basis-point share (`0..=10_000`). Checked `i128` multiplication/division failures also fall back to `0`.

**Notes:** This is a live funding view using the current `funded_amount`; payout calculations use the immutable `DataKey::FundingCloseSnapshot` denominator instead.

---

### `get_investor_freeze(investor: Address) → (bool, u32)`

**Storage key:** `DataKey::InvestorFrozen(investor)` (persistent)  
**Signature:** `pub fn get_investor_freeze(env: Env, investor: Address) -> (bool, u32)`

Returns the freeze status `(frozen, reason_code)` for an investor.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `(false, 0)` — not frozen, preserving additive-key semantics (ADR-007).  
**Authorization:** None — pure read; no storage mutation.

---

### `get_reference_owner(reference: BytesN<32>) → Option<Address>`

**Storage key:** `DataKey::ContributionReference(reference)` (persistent)  
**Signature:** `pub fn get_reference_owner(env: Env, reference: BytesN<32>) -> Option<Address>`

Returns the investor address that used `reference` via `fund_with_reference`, or `None` if the reference has never been used.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `None` (reference never used; additive-key read per ADR-007)  
**Authorization:** None — pure read; no storage mutation.

---

## `get_distributed_principal() → i128`

**Storage key:** `DataKey::DistributedPrincipal`

Returns the total principal already returned to investors via [`LiquifactEscrow::refund`].

- Used by [`LiquifactEscrow::sweep_terminal_dust`] to compute outstanding liabilities.
- Absent ⇒ `0` (no refunds have occurred).

---

## `get_token_balance() → i128`

**Storage key:** None (reads [`DataKey::FundingToken`] and queries token contract)

Returns the contract's current funding-token balance for on-chain custody reconciliation.

- Emits [`EscrowError::FundingTokenNotSet`] if called before `init`.
- **Pure read** — no authorization required, no state mutation.

### Reconciliation relationship

Auditors can reconcile on-chain custody against recorded liabilities:

```
balance = get_token_balance()
funded_amount = get_escrow().funded_amount
distributed_principal = get_distributed_principal()

outstanding_liability = funded_amount - distributed_principal
excess_balance = balance - outstanding_liability  // tokens available for sweep

// After the cancelled escrow's liability is fully discharged (all refunds complete):
// balance == distributed_principal == funded_amount  (or less if partial sweep occurred)
```

This view surfaces the balance already consulted internally by [`LiquifactEscrow::sweep_terminal_dust`]
and [`LiquifactEscrow::withdraw`] for liability-floor enforcement.

---

## `get_reconciliation() → ReconciliationView`

**Storage keys:** reads `DataKey::Escrow`, `DataKey::DistributedPrincipal`, and
`DataKey::FundingToken` (then queries the token contract for the live balance).

Returns the contract's full reconciliation position in a single call, so operators
no longer have to fetch the balance, funded amount, distributed principal, and
settlement state separately and re-implement the liability arithmetic off-chain
(see the [Reconciliation relationship](#reconciliation-relationship) above).

```text
outstanding_liability = max(funded_amount - distributed_principal, 0)
surplus               = token_balance - outstanding_liability
```

`outstanding_liability` uses the **identical floor** that
[`LiquifactEscrow::sweep_terminal_dust`] enforces, so the view and the sweep guard
can never disagree. `surplus` is the sweepable dust when positive and a deficit
when negative.

### `ReconciliationView` fields

| Field | Type | Description |
|-------|------|-------------|
| `token_balance` | `i128` | Live SEP-41 funding-token balance held by the contract. |
| `outstanding_liability` | `i128` | Principal still owed to investors: `max(funded_amount - distributed_principal, 0)`. |
| `surplus` | `i128` | `token_balance - outstanding_liability`. Positive = sweepable surplus; negative = deficit. |

- **Pure read** — no authorization required, no state mutation.
- **Never panics on values** — all arithmetic is saturating.
- Emits [`EscrowError::EscrowNotInitialized`] / [`EscrowError::FundingTokenNotSet`]
  only when the escrow has not been initialized.

**Security note:** in settled (`2`) and withdrawn (`3`) states `distributed_principal`
is `0` by design, so `outstanding_liability` reflects the full `funded_amount` and the
reported `surplus` is never larger than what `sweep_terminal_dust` would actually
permit (that guard only applies the floor in the cancelled state `4`). The view is
therefore conservative and can never over-report sweepable funds.

---

### `is_investor_claimed(investor: Address) → bool`

**Storage key:** `DataKey::InvestorClaimed(investor)` (persistent)  
**Signature:** `pub fn is_investor_claimed(env: Env, investor: Address) -> bool`

Returns `true` when the investor has exercised `claim_investor_payout` after settlement.

**Requires initialization:** No  
**Default when absent:** `false`  
**Storage type:** Persistent

**Notes:** written once and never unset. A second `claim_investor_payout` call is a no-op (idempotent) rather than an error.

---

### `is_investor_refunded(investor: Address) → bool`

**Storage key:** `DataKey::InvestorRefunded(investor)`  
**Signature:** `pub fn is_investor_refunded(env: Env, investor: Address) -> bool`

Returns `true` when an investor's principal has been returned via `refund` in a cancelled (status 4) escrow.

**Requires initialization:** No  
**Default when absent:** `false`

**Notes:** written once; prevents double-refund. After `refund` succeeds, `get_contribution` for the same address returns `0`.

---

### `compute_investor_payout(investor: Address) → i128`

**Signature:** `pub fn compute_investor_payout(env: Env, investor: Address) → i128`

- `None` — Escrow is not yet funded; no close snapshot exists.
- `Some(FundingCloseSnapshot)` — The pro-rata denominator snapshot captured when the escrow first transitioned to **funded**.

---

### `get_settlement_pool() → i128`

**Storage keys:** `DataKey::FundingCloseSnapshot`, `DataKey::Escrow`  
**Signature:** `pub fn get_settlement_pool(env: Env) -> i128`

Returns the **total settlement pool** owed by the SME — the aggregate principal plus base-yield
coupon the SME must repay to fully satisfy all investors. Avoids rounding divergence that arises
when off-chain tooling re-derives the formula from raw snapshot fields.

#### Formula (floor / truncating integer division)

```text
coupon       = total_principal × yield_bps / 10_000  (floor)
settle_pool  = total_principal + coupon
```

Where `total_principal` is from `DataKey::FundingCloseSnapshot` and `yield_bps` is the
escrow base yield from `InvoiceEscrow::yield_bps`.

#### Yield note

Uses the escrow **base yield** only. Per-investor effective yields from `fund_with_commitment`
tier selection are reflected individually in `compute_investor_payout` but are **not** aggregated
here.

#### Return values

| Condition | Returns |
|-----------|---------|
| `DataKey::FundingCloseSnapshot` absent (escrow not yet funded) | `0` |
| `total_principal <= 0` (degenerate snapshot) | `0` |
| Normal funded state | `total_principal + floor(total_principal × yield_bps / 10_000)` |

#### Overflow safety

All multiplications use `i128::checked_mul`; all divisions use `i128::checked_div`. Emits
`EscrowError::ComputePayoutArithmeticOverflow` (code 129) on overflow.

#### Rounding invariant

Sum of all per-investor `compute_investor_payout` values is guaranteed ≤ `get_settlement_pool()`.
Any fractional residue is swept by `sweep_terminal_dust`.

#### Authorization

None — pure read; no auth required and no state mutation.

---

## `get_yield_tiers() → Vec<YieldTier>`

**Storage key:** `DataKey::YieldTierTable`

Returns the yield-tier ladder configured at `init`, or an empty `Vec` when no tiers were configured (base yield applies to all investors).

- **Immutable** — set once at `init`; the contract never mutates this key after initialization.
- **Order** — returned order matches the validated non-decreasing ordering enforced at `init`: `min_lock_secs` strictly increasing, `yield_bps` non-decreasing.
- **Empty vec** — returned for both "no tiers passed at init" and "legacy instance predating tier support"; callers must not treat an empty result as an error.
- **Pure read** — no auth required, no state mutation.

## `get_yield_tiers_page(start, limit) → Vec<YieldTier>`

Returns a read-only paginated view of the configured yield-tier ladder using the same `start`/`limit` contract as the existing investor and allowlist read views.

- **Start beyond the end** — returns an empty page.
- **Limit zero** — returns an empty page.
- **Limit above the pagination ceiling** — clamps to the shared pagination ceiling (`MAX_INVESTOR_READ_BATCH`).
- **Ordering** — preserves the immutable tier-table order established at `init`.

### `YieldTier` fields

| Field | Type | Description |
|-------|------|-------------|
| `min_lock_secs` | `u64` | Minimum `committed_lock_secs` an investor must pass to qualify for this tier |
| `yield_bps` | `i64` | Effective annualized yield in basis points for qualifying investors |

## `get_collateral_state() → CollateralState`

**Storage keys:** `DataKey::SmeCollateralPledge`, `DataKey::CollateralLimit`

Single O(1) read view of the current collateral state, so callers never have to reconstruct it from `get_sme_collateral_commitment()` + `get_collateral_limit()`.

- **Pure read** — no auth required, no state mutation; safe for simulation.
- **Never panics** — an unset commitment returns the default row below instead of trapping, and the view works before `init`.
- **No recomputation** — values are read straight from storage through `get_collateral_config()`, so this view can never drift from `get_collateral_config()` / `get_collateral_limit()` / `get_sme_collateral_commitment()`.
- **Record-only** — the same metadata caveat as `record_sme_collateral_commitment` applies: this is reported collateral, not proof of custody, lien, or token movement.

### `CollateralState` fields

| Field | Type | Description | Value when unset |
|-------|------|-------------|------------------|
| `is_set` | `bool` | Whether an SME collateral commitment is currently recorded | `false` |
| `asset` | `Symbol` | Reported asset symbol | empty `Symbol` |
| `amount` | `i128` | Reported collateral amount | `0` |
| `recorded_at` | `u64` | Ledger timestamp the commitment was written | `0` |
| `collateral_limit` | `i128` | Admin-configured ceiling on `record_sme_collateral_commitment` | `MAX_INVOICE_AMOUNT` |

Note that `collateral_limit` is independent of `is_set`: it reflects the stored limit (or the `MAX_INVOICE_AMOUNT` default) even when no commitment exists.

---

## `get_investor_position(investor: Address) → InvestorPosition`

**Signature:** `pub fn get_investor_position(env: Env, investor: Address) -> InvestorPosition`

Composite read-only view that aggregates all six per-investor storage reads into a single call.
Indexers and frontends previously had to call `get_contribution`, `get_investor_yield_bps`,
`get_investor_claim_not_before`, `is_investor_claimed`, `is_investor_refunded`, and
`get_claimable_payout` separately. This view makes one call sufficient.

**Authorization:** None — pure read; no state mutation; no TTL bumps.

### `InvestorPosition` fields

| Field | Type | Description |
|-------|------|-------------|
| `investor` | `Address` | The investor's address (echoed back for convenience) |
| `contribution` | `i128` | Cumulative principal contributed (base units of the funding token). `0` after a full refund |
| `effective_yield_bps` | `i64` | Per-investor yield selected at first deposit. Falls back to the escrow base `yield_bps` for legacy / non-tiered positions |
| `claim_not_before` | `u64` | Earliest ledger timestamp at which the investor may claim. `0` = no extra gate |
| `claimed` | `bool` | Whether the investor has already claimed their payout |
| `refunded` | `bool` | Whether the investor's principal has been refunded (cancelled escrow) |
| `claimable_payout` | `i128` | Current claimable payout — identical to `get_claimable_payout`. `0` when any gate is closed |

### Behaviour for unknown addresses

All per-investor storage keys default gracefully:
- `contribution` → `0`
- `effective_yield_bps` → escrow `yield_bps` (or `0` if escrow not initialized)
- `claim_not_before` → `0`
- `claimed` → `false`
- `refunded` → `false`
- `claimable_payout` → `0`

---

## `get_investor_positions(start: u32, limit: u32) → Vec<InvestorPosition>`

**Signature:** `pub fn get_investor_positions(env: Env, start: u32, limit: u32) -> Vec<InvestorPosition>`

Paginated view over the investor index. Iterates `DataKey::InvestorIndex` (the same backing list
used by `get_investors` and `get_funding_records`) and returns one `InvestorPosition` per entry.

**Authorization:** None — pure read; no state mutation; no TTL bumps.

**Page size cap:** `MAX_POSITION_READ_PAGE = 20`. Requests above this are silently clamped.

### Pagination contract

| Condition | Result |
|-----------|--------|
| Empty investor index | Empty `Vec` |
| `start >= len` | Empty `Vec` |
| `limit == 0` | Empty `Vec` |
| `limit > 20` | Clamped to `20` |
| Final partial page | `Vec` shorter than `limit` |

### Overflow safety

Uses `paginate_window` (saturating arithmetic) — calling with `start = u32::MAX - 1` and any
`limit` returns an empty page without panicking, even when the index is non-empty.

### Iteration pattern

```
start = 0
loop:
  page = get_investor_positions(start, 20)
  if page.is_empty(): break
  process(page)
  start += page.len()
```

---

## Allowlist

### `get_allowlisted_investors(start: u32, limit: u32) → Vec<Address>`

**Storage keys:** `DataKey::AllowlistSlot(slot_index)` (persistent), `DataKey::AllowlistCount` (instance storage); lazily migrates legacy `DataKey::AllowlistIndex`  
**Signature:** `pub fn get_allowlisted_investors(env: Env, start: u32, limit: u32) -> Vec<Address>`

Returns a paginated slice of currently allowlisted investor addresses from dense slot storage.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `DataKey::AllowlistCount` absent is treated as `0`, so the view returns an empty `Vec`.  
**Authorization:** None — no auth required; no TTL bumps.

**Pagination contract:**
- `limit` is capped at `MAX_INVESTOR_READ_BATCH` (`50`); larger values are silently clamped.
- `limit == 0` or `start >= count` returns an empty `Vec`.
- The window end is `min(start.saturating_add(min(limit, 50)), count)`; arithmetic is saturating.
- Entries are dense-packed via swap-remove on revocation, so ordering is not preserved.
- Missing slot entries within the window are skipped.

**Notes:** Like every allowlist read/write, this view first calls `migrate_allowlist_index_if_needed`, which may migrate up to `MAX_INVESTOR_ALLOWLIST_BATCH` legacy entries per call into persistent slots (a storage write on legacy instances).

---

### `get_allowlisted_investors_count() → u32`

**Storage key:** `DataKey::AllowlistCount` (instance storage)  
**Signature:** `pub fn get_allowlisted_investors_count(env: Env) -> u32`

Returns the total number of currently allowlisted addresses from the O(1) instance-storage counter.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `0` (additive-key read per ADR-007).  
**Authorization:** None — no auth required; no TTL bumps.

**Notes:** Lazily migrates the legacy `DataKey::AllowlistIndex` first, as described for `get_allowlisted_investors`.

---

### `get_investor_allowlist_expiry(investor: Address) → u64`

**Storage key:** `DataKey::InvestorAllowlistExpiry(investor)` (persistent)  
**Signature:** `pub fn get_investor_allowlist_expiry(env: Env, investor: Address) -> u64`

Returns the investor-specific allowlist expiry ledger timestamp.

**Requires initialization:** No — works before `init`.  
**Default when absent:** `0` — no expiry; the expiry check is disabled for that investor.  
**Authorization:** None — pure read; no storage mutation.

---

### `is_investor_allowlist_valid(investor: Address) → bool`

**Storage keys:** `DataKey::AllowlistSlotOf(investor)` (persistent, with fallback `DataKey::InvestorAllowlisted(investor)`), `DataKey::InvestorAllowlistExpiry(investor)` (persistent)  
**Signature:** `pub fn is_investor_allowlist_valid(env: Env, investor: Address) -> bool`

Returns `true` when the investor is allowlisted and their allowlist entry has not expired:

```text
allowlisted && (expiry == 0 || ledger.timestamp() < expiry)
```

**Requires initialization:** No — works before `init`.  
**Default when absent:** `false` if the investor is not allowlisted; absent expiry is treated as `0` (no expiry), so an allowlisted investor with no expiry is valid.  
**Authorization:** None — pure read; no storage mutation.

**Boundary:** The comparison is strict `<`; once `ledger.timestamp() >= expiry`, the view returns `false`.

**Notes:** This view checks membership plus expiry only; it does not consult `is_allowlist_active()`.
