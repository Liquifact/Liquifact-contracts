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

**Pause & Pauser:**
- [get_pause_state](#get_pause_state--optionpausestate)
- [get_paused_at](#get_paused_at--optionu64)
- [get_pause_remaining_secs](#get_pause_remaining_secs--optionu64)
- [get_pause_max_duration](#get_pause_max_duration--u64)
- [get_pause_cooldown](#get_pause_cooldown--u64)
- [get_pause_rate_limit](#get_pause_rate_limit--u32-u64)
- [get_pauser](#get_pauser--optionaddress)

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
- [is_settleable](#is_settleable--bool)
- [get_settlement_readiness](#get_settlement_readiness--settlementreadiness)
- [get_settlement_config](#get_settlement_config--settlementconfig)
- [get_settlement_shortfall](#get_settlement_shortfall--i128)
- [get_repayment_status](#get_repayment_status--i128-i128)
- [get_settled_at](#get_settled_at--optionu64)
- [get_claim_progress](#get_claim_progress--u32-u32-i128)
- [get_partial_close_min_bps](#get_partial_close_min_bps--u32)

**Fee Schedules & Performance Fees:**
- [get_active_fee_schedule](#get_active_fee_schedule--optionfeeschedule)
- [get_pending_fee_schedule](#get_pending_fee_schedule--optionfeeschedule)
- [get_previous_fee_schedule](#get_previous_fee_schedule--optionfeeschedule)
- [get_performance_fee_bps](#get_performance_fee_bps--u32)
- [preview_claim_split](#preview_claim_splitinvestor-address--i128-i128)
- [get_maturity_max_horizon](#get_maturity_max_horizon--u64)

**Tier Lookup:**
- [preview_yield_tier](#preview_yield_tieramount-i128-lock-u64--yieldresolution)

**Per-Investor State:**
- [get_contribution](#get_contributioninvestor-address--i128)
- [get_unique_funder_count](#get_unique_funder_count--u32)
- [get_effective_yield_bps](#get_effective_yield_bpsinvestor-address--i64)
- [get_investor_yield_bps](#get_investor_yield_bpsinvestor-address--i64)
- [get_investor_claim_not_before](#get_investor_claim_not_beforeinvestor-address--u64)
- [is_investor_claimed](#is_investor_claimedinvestor-address--bool)
- [get_investor_claim_statuses](#get_investor_claim_statusesinvestors-vecaddress--vecbool)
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
- [get_attestation_config](#get_attestation_config--attestationconfig)
- [get_attestation_author](#get_attestation_authorindex-u32--optionaddress)
- [get_attestation_digest_at](#get_attestation_digest_atindex-u32--optionattestationdigestinfo)
- [get_attestation_digests](#get_attestation_digestsstart-u32-limit-u32--vecattestationdigestinfo)
- [get_revoked_attestation_digests](#get_revoked_attestation_digestsstart-u32-limit-u32--vecattestationdigestinfo)
- [get_attestation_limit](#get_attestation_limit--u32)
- [get_withdraw_requirements](#get_withdraw_requirements--bool-bool)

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

**Callback Binding:**
- [get_callback](#get_callbacknonce-u64--optioncallbackcontext)
- [get_callback_nonce](#get_callback_nonce--u64)
- [is_callback_consumed](#is_callback_consumednonce-u64--bool)

**Timelocked Upgrades:**
- [get_pending_upgrade](#get_pending_upgrade--optionbytesn32-u64)

**Storage, Schema & Yield Config:**
- [get_storage_limit](#get_storage_limit--u32)
- [get_collateral_version](#get_collateral_version--u32)
- [get_yield_tier_config](#get_yield_tier_config--yieldtierconfig)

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

**Storage key:** `DataKey::Escrow`  
**Signature:** `pub fn is_fully_funded(env: Env) -> bool`

Returns `true` when `funded_amount >= funding_target`.

**Requires initialization:** Yes — calls `get_escrow` internally and emits [`EscrowError::EscrowNotInitialized`] (code 20) if called before `init`.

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

### `get_investor_claim_statuses(investors: Vec<Address>) → Vec<bool>`

**Storage key:** `DataKey::InvestorClaimed(investor)` (persistent, one read per input)
**Signature:** `pub fn get_investor_claim_statuses(env: Env, investors: Vec<Address>) -> Vec<bool>`

Returns one claim status per supplied address, preserving input order. Unknown addresses
return `false`, matching `is_investor_claimed`.

**Requires initialization:** No
**Default when absent:** `false` per address
**Batch bound:** `investors.len() <= MAX_INVESTOR_READ_BATCH` (50)
**Error:** `EscrowError::ClaimStatusReadBatchTooLarge` when the input exceeds the bound
**Security note:** Pure read-only; performs no authorization, storage writes, or TTL extension.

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

## Fee Schedules & Performance Fees

Fee schedules are stored under `FeeScheduleStorageKey::{Active, Pending, Previous}` in instance storage (separate from `DataKey`).

### `FeeSchedule` fields

| Field | Type | Description |
|-------|------|-------------|
| `fee_bps` | `u32` | Actual fee in basis points. |
| `min_fee_bps` | `u32` | Named lower bound validated by `submit_fee_schedule` and exposed for off-chain audit. |
| `max_fee_bps` | `u32` | Named upper bound validated by `submit_fee_schedule` and exposed for off-chain audit. |
| `activation_ledger` | `u32` | Ledger sequence number at which the schedule becomes active. |

**Boundary activation semantics:** All three fee-schedule views compute boundary activations on the fly against `env.ledger().sequence()`. Once a pending schedule's `activation_ledger <= env.ledger().sequence()`, `get_active_fee_schedule` immediately reports that pending schedule as active, `get_pending_fee_schedule` returns `None`, and `get_previous_fee_schedule` reports the stored `Active` schedule — all **before** `activate_fee_schedule` is called to promote storage.

---

### `get_active_fee_schedule() → Option<FeeSchedule>`

**Storage keys:** `FeeScheduleStorageKey::Active`, `FeeScheduleStorageKey::Pending`  
**Signature:** `pub fn get_active_fee_schedule(env: Env) -> Option<FeeSchedule>`

Returns the active `FeeSchedule` for the current ledger, computing any not-yet-promoted boundary activation on the fly.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `None` if neither an active nor a matured pending schedule exists; does not require initialization or settlement.

**Boundary semantics:**
- If `Pending` is `Some(p)` and `p.activation_ledger <= env.ledger().sequence()`, returns `Some(p)` — even before `activate_fee_schedule` has been called.
- Otherwise, returns the stored `Active` schedule (`Some(active)` or `None`).

---

### `get_pending_fee_schedule() → Option<FeeSchedule>`

**Storage key:** `FeeScheduleStorageKey::Pending`  
**Signature:** `pub fn get_pending_fee_schedule(env: Env) -> Option<FeeSchedule>`

Returns the pending `FeeSchedule` that will activate at a future ledger.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `None` before any pending schedule is submitted; does not require initialization or settlement.

**Boundary semantics:**
- If `Pending` is `Some(p)` and `p.activation_ledger > env.ledger().sequence()`, returns `Some(p)`.
- Once `p.activation_ledger <= env.ledger().sequence()`, returns `None` (it is now reported by `get_active_fee_schedule` instead).

---

### `get_previous_fee_schedule() → Option<FeeSchedule>`

**Storage keys:** `FeeScheduleStorageKey::Active`, `FeeScheduleStorageKey::Pending`, `FeeScheduleStorageKey::Previous`  
**Signature:** `pub fn get_previous_fee_schedule(env: Env) -> Option<FeeSchedule>`

Returns the previously active `FeeSchedule` after a boundary activation.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `None` before any schedule replacement has occurred; does not require initialization or settlement.

**Boundary semantics:**
- If `Pending` is `Some(p)` and `p.activation_ledger <= env.ledger().sequence()`, returns the stored `Active` schedule (`Some(active)` or `None`), reflecting the pending boundary transition before `activate_fee_schedule` is called.
- Otherwise, reads `FeeScheduleStorageKey::Previous` as `Option<Option<FeeSchedule>>` and flattens it (returning `None` if unset or after the first activation when no prior schedule existed).

---

### `get_performance_fee_bps() → u32`

**Storage key:** `DataKey::PerformanceFeeBps`  
**Signature:** `pub fn get_performance_fee_bps(env: Env) -> u32`

Returns the current performance fee in basis points applied to investor coupon payouts.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `0` when absent (before initialization or when no performance fee has been configured).

---

### `preview_claim_split(investor: Address) → (i128, i128)`

**Storage keys:** Reads `compute_investor_payout`, `DataKey::InvestorContribution(investor)`, and `DataKey::PerformanceFeeBps`  
**Signature:** `pub fn preview_claim_split(env: Env, investor: Address) -> (i128, i128)`

Read-only preview of `(net, fee)` for an investor's claim payout, using the same `calculate_claim_split` helper as `claim_investor_payout`:

```text
coupon = max(payout - contribution, 0)
fee    = floor(coupon * performance_fee_bps / 10_000)
net    = payout - fee
```

**Requires initialization:** Yes — calls `compute_investor_payout`, which reads `DataKey::Escrow` and emits `EscrowError::EscrowNotInitialized` if called before `init`.  
**Pre-settlement behaviour:** Before the escrow is funded (no `FundingCloseSnapshot`), `compute_investor_payout` returns `0`, so `preview_claim_split` returns `(0, 0)`. Once funded (before or after settlement), it computes the projected `(net, fee)` from the investor's payout and contribution.

---

## Settlement Views

### `is_settleable() → bool`

**Storage keys:** `DataKey::LegalHold`, `DataKey::Escrow`  
**Signature:** `pub fn is_settleable(env: Env) -> bool`

Returns `true` when `settle()` would succeed for the current ledger state, using the internal `settleable_now` gate:
1. No active legal hold (`!legal_hold_active`).
2. Escrow is in funded status (`escrow.status == 1`).
3. Maturity is reached (`escrow.maturity == 0 || env.ledger().timestamp() >= escrow.maturity`).

**Requires initialization:** Yes — unless a legal hold is active (which short-circuits to `false`), calls `get_escrow` and emits `EscrowError::EscrowNotInitialized` if called before `init`.  
**Pre-settlement behaviour:** Returns `false` while open (`status == 0`), when on legal hold, or before maturity; returns `true` when funded (`status == 1`), matured, and not on legal hold; returns `false` again after settlement (`status == 2`) or in any other non-funded status.

---

### `get_settlement_readiness() → SettlementReadiness`

**Storage keys:** `DataKey::LegalHold`, `DataKey::Escrow`  
**Signature:** `pub fn get_settlement_readiness(env: Env) -> SettlementReadiness`

Bundles the settleable flag, legal-hold state, maturity-reached state, and derived `ready_now` boolean into a single read-only call, using the same `settleable_now` gate as `settle` and `partial_settle`.

**Requires initialization:** Yes — calls `get_escrow` unconditionally and emits `EscrowError::EscrowNotInitialized` if called before `init`.  
**Pre-settlement behaviour:** Reflects live `legal_hold_active` and `maturity_reached` flags; `is_settleable` and `ready_now` are `false` until funded (`status == 1`), matured, and free of legal hold.

#### `SettlementReadiness` fields

| Field | Type | Description |
|-------|------|-------------|
| `is_settleable` | `bool` | Mirrors `is_settleable()`: funded (`status == 1`), matured, and not on legal hold. |
| `legal_hold_active` | `bool` | `true` when a legal/compliance hold is currently active (blocks settlement). |
| `maturity_reached` | `bool` | `true` when `maturity == 0` or `env.ledger().timestamp() >= maturity`. |
| `ready_now` | `bool` | Single derived flag equal to `is_settleable`: `true` exactly when `settle` would succeed on the current ledger. |

---

### `get_settlement_config() → SettlementConfig`

**Storage keys:** `DataKey::Escrow`, `DataKey::ProtocolFeeBps`, `DataKey::YieldTierTable`, `DataKey::MaturityMaxHorizon`, `DataKey::FundingDeadline`, `DataKey::MinContributionFloor`, `DataKey::MaxUniqueInvestorsCap`, `DataKey::MaxPerInvestorCap`  
**Signature:** `pub fn get_settlement_config(env: Env) -> SettlementConfig`

Returns a read-only snapshot of all settlement-relevant configuration parameters in a single call.

**Requires initialization:** No — every storage key is read independently with safe defaults, so calling before `init` returns the pre-init defaults without panicking.  
**Pre-settlement behaviour:** Returns the configured values (immutable post-`init` except where governance mutators apply) regardless of lifecycle status.

#### `SettlementConfig` fields

| Field | Type | Description | Pre-init default |
|-------|------|-------------|------------------|
| `yield_bps` | `i64` | Base coupon yield in basis points (`0..=10_000`). | `0` |
| `maturity` | `u64` | Maturity timestamp (`0` means no maturity lock). | `0` |
| `protocol_fee_bps` | `i64` | Immutable protocol fee in basis points applied at `withdraw`. | `0` |
| `yield_tiers` | `Vec<YieldTier>` | Optional tier ladder for investor-specific yields. | Empty `Vec` |
| `maturity_max_horizon` | `u64` | Maximum allowed maturity horizon in seconds from current ledger time. | `DEFAULT_MATURITY_MAX_HORIZON_SECS` |
| `funding_deadline` | `Option<u64>` | Optional deadline after which new deposits are rejected. | `None` |
| `min_contribution_floor` | `i128` | Minimum per-deposit amount in token base units (`0` = no floor). | `0` |
| `max_unique_investors_cap` | `Option<u32>` | Optional cap on distinct investor addresses (`None` = unlimited). | `None` |
| `max_per_investor_cap` | `Option<i128>` | Optional cap on total principal per single investor (`None` = unlimited). | `None` |

---

### `get_settlement_shortfall() → i128`

**Storage keys:** `DataKey::Escrow`, `DataKey::FundingToken` (via `settlement_shortfall`)  
**Signature:** `pub fn get_settlement_shortfall(env: Env) -> i128`

Returns the amount the SME must transfer for `settle()` to pre-fund the full base-yield settlement pool, using the same `settle_amounts` and `settlement_shortfall` helpers as `settle()`.

**Requires initialization:** No — returns `0` if `DataKey::Escrow` is absent.  
**Pre-settlement behaviour:** Returns `0` for every status other than funded (`status == 1`), including open (`0`), settled (`2`), withdrawn (`3`), and cancelled (`4`). While funded (`status == 1`), returns the token shortfall required to cover `settle_pool`.

---

### `get_repayment_status() → (i128, i128)`

**Storage keys:** `DataKey::Escrow`, `DataKey::FundingCloseSnapshot`, `DataKey::RepaidAmount`  
**Signature:** `pub fn get_repayment_status(env: Env) -> (i128, i128)`

Returns `(repaid_total, outstanding)` where `outstanding = settle_pool.saturating_sub(repaid_total)` using the same `base_settle_pool` formula as `get_settlement_pool`.

**Requires initialization:** No — returns `(0, 0)` if `DataKey::Escrow` is absent.  
**Pre-settlement behaviour:** Returns `(0, 0)` in open (`0`), funded (`1`), and cancelled (`4`) states. Returns `(repaid_total, outstanding)` only in settled (`2`) or withdrawn (`3`) states.

---

### `get_settled_at() → Option<u64>`

**Storage key:** `DataKey::SettledAt`  
**Signature:** `pub fn get_settled_at(env: Env) -> Option<u64>`

Returns the ledger timestamp (seconds since Unix epoch) at which `settle()` transitioned status from `1 → 2`.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `None` before initialization, before settlement, or for legacy escrow instances settled before `DataKey::SettledAt` was introduced (ADR-007). Returns `Some(timestamp)` after `settle()`.

---

### `get_claim_progress() → (u32, u32, i128)`

**Storage keys:** `DataKey::ClaimedInvestorCount`, `DataKey::UniqueFunderCount`, `DataKey::DistributedPrincipal`  
**Signature:** `pub fn get_claim_progress(env: Env) -> (u32, u32, i128)`

Returns `(claimed, total_investors, distributed_principal)`:
- `claimed`: count of distinct investors whose settled payout has been claimed via `claim_investor_payout` or `push_investor_payouts` (`DataKey::ClaimedInvestorCount`, absent ⇒ `0`).
- `total_investors`: total distinct investors with a positive contribution (`get_unique_funder_count()`).
- `distributed_principal`: cumulative principal recorded in `DataKey::DistributedPrincipal` (`get_distributed_principal()`).

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `(0, 0, 0)` before initialization. Before settlement, `claimed` is `0`, `total_investors` reflects current distinct funders, and `distributed_principal` reflects any refunded principal (`0` unless cancelled and refunded).

---

### `get_partial_close_min_bps() → u32`

**Storage key:** `DataKey::PartialCloseMinBps`  
**Signature:** `pub fn get_partial_close_min_bps(env: Env) -> u32`

Returns the minimum funded basis-points threshold required before `partial_settle` may close funding early.

**Requires initialization:** No  
**Pre-init / pre-settlement behaviour:** Returns `0` when absent (before initialization or when no threshold has been configured).


## Callback Binding

### `get_callback(nonce: u64) → Option<CallbackContext>`

**Storage key:** `DataKey::CallbackContext(nonce)` (instance storage)
**Signature:** `pub fn get_callback(env: Env, nonce: u64) -> Option<CallbackContext>`

Returns the registered callback context for `nonce`.

**Requires initialization:** No
**Default when absent:** `None` (no callback registered for this nonce)

**Return value:**
- `Some(CallbackContext)` for a registered callback, whether consumed or not.
- `None` when no callback was registered with `nonce`.

**Related mutating entrypoints:**
- `register_callback(origin, phase)` allocates the next nonce and stores a new `CallbackContext` with `consumed = false`.
- `execute_callback(nonce, origin, phase)` validates the context and sets `consumed = true`.

### `CallbackContext` fields

| Field | Type | Description |
|---|---|---|
| `origin` | `Address` | External contract address authorized to execute this callback. |
| `nonce` | `u64` | Unique invocation nonce assigned when the callback was registered. |
| `phase` | `u32` | Expected lifecycle phase / flow identifier for this callback. |
| `created_at` | `u64` | Ledger timestamp when this callback was registered. |
| `consumed` | `bool` | Whether this callback has already been executed. |

---

### `get_callback_nonce() → u64`

**Storage key:** `DataKey::CallbackNonce`
**Signature:** `pub fn get_callback_nonce(env: Env) -> u64`

Returns the current callback invocation nonce counter.

**Requires initialization:** No
**Default when absent:** `0` (no callbacks registered)

**Return value:**
- `u64` counter of the last allocated callback nonce.
- `0` before any callback is registered.

**Related mutating entrypoint:** `register_callback(origin, phase)` reads this counter, adds `1` with checked arithmetic, stores the new value, and returns the allocated nonce. The first registered callback receives nonce `1`.

---

### `is_callback_consumed(nonce: u64) → bool`

**Storage key:** `DataKey::CallbackContext(nonce)` (instance storage)
**Signature:** `pub fn is_callback_consumed(env: Env, nonce: u64) -> bool`

Returns whether the callback for `nonce` has been consumed.

**Requires initialization:** No
**Default when absent:** `false` (unconsumed or non-existent callback)

**Return value:**
- `true` when a stored context exists and `context.consumed == true`.
- `false` when the context is unconsumed or no context exists for `nonce`.

**Related mutating entrypoints:** `register_callback(origin, phase)` stores `consumed = false`; `execute_callback(nonce, origin, phase)` sets `consumed = true` after validation.

---

## Timelocked Upgrades

### `get_pending_upgrade() → Option<(BytesN<32>, u64)>`

**Storage key:** `DataKey::PendingUpgrade` (instance storage)
**Signature:** `pub fn get_pending_upgrade(env: Env) -> Option<(BytesN<32>, u64)>`

Returns the current pending upgrade proposal, or `None` if no proposal is pending.

**Requires initialization:** No
**Default when absent:** `None`

**Return value:** `Option<(BytesN<32>, u64)>` where the tuple is:
- `BytesN<32>` — proposed new contract WASM hash.
- `u64` — earliest ledger timestamp `eta` at which `execute_upgrade` may run.

**Timelock and execution window constants:**
- `UPGRADE_TIMELOCK_SECS = 172_800` (48 hours). `propose_upgrade(new_wasm_hash)` sets `eta = now + UPGRADE_TIMELOCK_SECS`.
- `UPGRADE_EXECUTION_WINDOW_SECS = 604_800` (7 days). `execute_upgrade` requires `now >= eta` (else `EscrowError::UpgradeTimelockActive`) and `now <= eta + UPGRADE_EXECUTION_WINDOW_SECS` (else `EscrowError::UpgradeProposalExpired`).
- After the execution window, the proposal is expired and must be re-proposed.

**Related mutating entrypoints:**
- `propose_upgrade(new_wasm_hash)` stores `(new_wasm_hash, eta)` in `DataKey::PendingUpgrade` and replaces any earlier proposal.
- `cancel_upgrade()` removes `DataKey::PendingUpgrade`.
- `execute_upgrade()` removes `DataKey::PendingUpgrade` before calling `update_current_contract_wasm`.

---

## Storage, Schema & Yield Config

### `get_storage_limit() → u32`

**Storage key:** `DataKey::StorageLimit`
**Signature:** `pub fn get_storage_limit(env: Env) -> u32`

Returns the admin-configured storage TTL extension horizon in ledgers.

**Requires initialization:** No
**Default when absent:** `INSTANCE_TTL_MIN_EXTENSION_LEDGERS` = `60 * 60` (`3600`) ledgers

**Return value:**
- `u32` storage TTL extension horizon in ledgers.
- Falls back to `INSTANCE_TTL_MIN_EXTENSION_LEDGERS` when `DataKey::StorageLimit` is unset.

**Related mutating entrypoint:** `set_storage_limit(limit)` requires the current admin signature, checks that `limit` is in `MIN_STORAGE_LIMIT_LEDGERS` (`1`) through `MAX_STORAGE_LIMIT_LEDGERS` (`31_536_000`) inclusive, stores it under `DataKey::StorageLimit`, and returns the new limit. Out-of-range values fail with `EscrowError::StorageLimitOutOfRange`.

---

### `get_collateral_version() → u32`

**Storage key:** `DataKey::Version` (read through `get_version`)
**Signature:** `pub fn get_collateral_version(env: Env) -> u32`

Returns the schema version associated with collateral metadata. Delegates to `Self::get_version(env)`, so it always equals `get_version()`.

**Requires initialization:** No
**Default when absent:** `0` (before `init`)

**Return value:**
- `u32` schema version; matches `get_version()`.

**Related mutating entrypoint:** No dedicated mutator. `init` writes `DataKey::Version`; this view mirrors `get_version`.

---

### `get_yield_tier_config() → YieldTierConfig`

**Storage keys:** `DataKey::Escrow` (for `yield_bps`), `DataKey::YieldTierTable`
**Signature:** `pub fn get_yield_tier_config(env: Env) -> YieldTierConfig`

Returns the combined base yield and yield-tier table in a single read.

**Requires initialization:** No
**Default when absent:** `YieldTierConfig { base_yield_bps: 0, tiers: [] }` before `init`

**Return value (`YieldTierConfig` fields):**

| Field | Type | Description |
|---|---|---|
| `base_yield_bps` | `i64` | Escrow base annual yield in basis points. `0` before `init`. |
| `tiers` | `Vec<YieldTier>` | Configured yield-tier ladder. Empty before `init` or when no tiers were configured. |

After `init`, `base_yield_bps` matches `InvoiceEscrow::yield_bps` and `tiers` matches `get_yield_tiers()`.

**Related mutating entrypoint:** No post-init mutator. `init` writes the base yield and the immutable tier table.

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

---

## Pause & Pauser

Operational pause status and configuration views. All seven are **pure reads** — no
authorization, no storage mutation, no TTL bumps — and are never blocked by an active
pause. For the full pause model (who may pause, gated entrypoints, auto-expiry, cooldown,
and rate limiting), see [`docs/escrow-pause.md`](escrow-pause.md).

`PauseScope` selects which entrypoint family a pause blocks:

| `PauseScope` | Value | Blocks |
|--------------|-------|--------|
| `Funding` | `0` | `fund` / `fund_with_commitment` / `fund_batch` |
| `Settlement` | `1` | `settle` |
| `Withdrawal` | `2` | `withdraw` |
| `Claims` | `3` | `claim_investor_payout` |
| `All` | `4` | every gated entrypoint above |

### `get_pause_state() → Option<PauseState>`

**Storage key:** `DataKey::PauseState` (falls back to `DataKey::Paused` / `DataKey::PausedAt`)  
**Signature:** `pub fn get_pause_state(env: Env) -> Option<PauseState>`

Returns the typed, scoped pause state — which flows are blocked and why — for the currently
effective pause. Evaluates auto-expiry first (via the same `paused_active` predicate the
gates use), so an auto-expired pause reports as inactive.

**Requires initialization:** No  
**Default when no pause active:** `None`

**Return value:**
- `None` when no pause is effective: never paused, explicitly cleared, or auto-expired
  (`now >= PausedAt + PauseMaxDurationSecs` with a nonzero max duration).
- `Some(PauseState { scope, reason, activated_at })` when a pause is effective.
  - `scope`: the active `PauseScope` (`Funding`, `Settlement`, `Withdrawal`, `Claims`, or `All`).
  - `reason`: `PauseReason` (`Maintenance`, `Incident`, `Security`, or `TokenIntegration`).
  - `activated_at`: ledger timestamp of activation (the original `PausedAt`, never reset by a
    widening re-pause).
- **Legacy pause fallback:** if `DataKey::Paused` is set and effective but no `PauseState`
  key exists (an instance predating the typed feature), returns a synthesized state with
  `scope = All`, `reason = Incident`, and `activated_at = PausedAt` (or `0` if absent), so it
  stays consistent with `is_paused()`.

See [`docs/escrow-pause.md`](escrow-pause.md) for `PauseScope`/`PauseReason` semantics and
scope-widening rules.

---

### `get_paused_at() → Option<u64>`

**Storage key:** `DataKey::PausedAt`  
**Signature:** `pub fn get_paused_at(env: Env) -> Option<u64>`

Returns the ledger timestamp of the most recent `set_paused(true)` activation.

**Requires initialization:** No  
**Default when no pause active:** `None` (pause has never been activated)

**Return value:**
- `Some(timestamp)` once a pause has been activated. The value is the raw stored `PausedAt`
  and is **not** cleared by an explicit `set_paused(false)` unpause or by auto-expiry — it
  reflects the last activation clock and is preserved across a widening re-pause.
- `None` only when the pause has never been activated.

To determine whether a pause is *currently* effective (accounting for auto-expiry) use
[`get_pause_state`](#get_pause_state--optionpausestate) or [`get_pause_remaining_secs`](#get_pause_remaining_secs--optionu64)
rather than this raw timestamp. See [`docs/escrow-pause.md`](escrow-pause.md).

---

### `get_pause_remaining_secs() → Option<u64>`

**Storage keys:** `DataKey::Paused`, `DataKey::PausedAt`, `DataKey::PauseMaxDurationSecs`  
**Signature:** `pub fn get_pause_remaining_secs(env: Env) -> Option<u64>`

Returns the seconds remaining before the effective pause auto-expires, computed as
`PausedAt + PauseMaxDurationSecs - now` using saturating arithmetic.

**Requires initialization:** No  
**Default when no pause active:** `None`

**Return value:**
- `None` when any of:
  - no pause is effective (`paused_active` is false — never paused, explicitly cleared, or
    already auto-expired);
  - `max_duration == 0` (auto-expiry disabled / unlimited);
  - the pause is at or past its expiry boundary (`now >= PausedAt + PauseMaxDurationSecs`).
- `Some(remaining)` with `remaining > 0` while a bounded pause is still effective
  (`now < PausedAt + PauseMaxDurationSecs`).

**None vs Some(0):** at the expiry boundary `paused_active` already returns `false`, so this
view returns `None` (never `Some(0)`) at and after expiry. A caller treating "active"
strictly as `Some(_)` therefore stays in lockstep with the pause gates. See
[`docs/escrow-pause.md`](escrow-pause.md).

---

### `get_pause_max_duration() → u64`

**Storage key:** `DataKey::PauseMaxDurationSecs`  
**Signature:** `pub fn get_pause_max_duration(env: Env) -> u64`

Returns the configured auto-expiry duration (in ledger seconds) for a pause.

**Requires initialization:** No  
**Default when unset:** `0` (unlimited — pause does not auto-expire; legacy behaviour)

**Return value:**
- `0` — auto-expiry disabled; a pause stays effective until explicitly cleared.
- Nonzero value — bounded window in `[MIN_PAUSE_MAX_DURATION_SECS, MAX_PAUSE_MAX_DURATION_SECS]`
  (3 600 .. 7 776 000 seconds). After this many seconds from `PausedAt` the gate treats the
  pause as inactive. Does not itself record any scope; see [`docs/escrow-pause.md`](escrow-pause.md).

---

### `get_pause_cooldown() → u64`

**Storage key:** `DataKey::PauseCooldownSecs`  
**Signature:** `pub fn get_pause_cooldown(env: Env) -> u64`

Returns the configured cooldown (in ledger seconds) that must elapse after a pause
auto-expires before a new pause may be activated.

**Requires initialization:** No  
**Default when unset:** `0` (no cooldown)

**Return value:**
- `0` — no cooldown; a new pause may start immediately after expiry.
- Nonzero value — earliest re-activation is `PausedAt + max_duration + cooldown`. Has no
  effect on an explicit unpause or on widening an already-active pause. Bounded by
  `MAX_PAUSE_MAX_DURATION_SECS`. See [`docs/escrow-pause.md`](escrow-pause.md).

---

### `get_pause_rate_limit() → (u32, u64)`

**Storage keys:** `DataKey::PauseToggleLimit`, `DataKey::PauseToggleWindowSecs`  
**Signature:** `pub fn get_pause_rate_limit(env: Env) -> (u32, u64)`

Returns the configured pause-toggle rate limit as `(max_toggles, window_secs)`.

**Requires initialization:** No  
**Default when unset:** `(0, 0)` (rate limiting disabled / unlimited)

**Return value:**
- `(0, 0)` — unlimited; no restriction on how often the pause can be toggled.
- `(max_toggles, window_secs)` — at most `max_toggles` toggles (admin `set_paused` and
  `pause_as_pauser` combined) within a rolling `window_secs` window. The same tuple applies
  regardless of `PauseScope`. See [`docs/escrow-pause.md`](escrow-pause.md).

---

### `get_pauser() → Option<Address>`

**Storage key:** `DataKey::Pauser`  
**Signature:** `pub fn get_pauser(env: Env) -> Option<Address>`

Returns the configured emergency-pause key that may call `pause_as_pauser` to activate or
widen a pause.

**Requires initialization:** No  
**Default when unset:** `None` (no pauser role configured)

**Return value:**
- `None` when no pauser is configured (or after `set_pauser(None)` revokes it).
- `Some(Address)` when a pauser is configured. The pauser may only activate/widen a pause;
  it cannot unpause, change pause configuration, or extend past max duration. `get_pause_state`'s
  `PauseScope` is unaffected by who initiated the pause. See [`docs/escrow-pause.md`](escrow-pause.md).

---

## Attestations

### `get_attestation_config() → AttestationConfig`

**Storage keys:** `DataKey::PrimaryAttestationHash` (instance), `DataKey::AttestationAppendLog` (instance)  
**Signature:** `pub fn get_attestation_config(env: Env) -> AttestationConfig`

Returns a snapshot of compile-time attestation limits alongside live primary-hash and append-log state.

**Authorization:** None — pure read; no state mutation, no TTL bump.  
**Requires initialization:** No — safe to call before `init`; absent keys fall back to `primary_bound = false` and `append_log_length = 0`.

#### `AttestationConfig` fields

| Field | Type | Description |
|-------|------|-------------|
| `max_append_entries` | `u32` | Maximum entries allowed in the append log (`MAX_ATTESTATION_APPEND_ENTRIES = 32`). |
| `max_revoke_batch` | `u32` | Maximum indices accepted in a single batch revocation (`MAX_ATTESTATION_REVOKE_BATCH = 32`). |
| `max_append_batch` | `u32` | Maximum digests accepted in a single batch append (`MAX_ATTESTATION_APPEND_BATCH = 32`). |
| `max_read_page` | `u32` | Maximum entries returned per paginated attestation read (`MAX_ATTESTATION_READ_PAGE = 20`). |
| `primary_bound` | `bool` | `true` when `DataKey::PrimaryAttestationHash` is set. |
| `append_log_length` | `u32` | Current number of entries in `DataKey::AttestationAppendLog`. |

---

### `get_attestation_author(index: u32) → Option<Address>`

**Storage keys:** `DataKey::AttestationAppendLog` (instance), `DataKey::AttestationAuthor(index)` (persistent)  
**Signature:** `pub fn get_attestation_author(env: Env, index: u32) -> Option<Address>`

Returns the recorded author address for the append-log entry at `index`.

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — before `init`, `DataKey::AttestationAppendLog` defaults to an empty `Vec`, so any `index` satisfies `index >= log.len()` and returns `None`.

**Return value:**
- `Some(Address)` — Author address recorded when the entry at `index` was appended.
- `None` — `index >= log.len()`, or the entry is a legacy record without a stored author.

---

### `get_attestation_digest_at(index: u32) → Option<AttestationDigestInfo>`

**Storage keys:** `DataKey::AttestationAppendLog` (instance), `DataKey::AttestationRevoked(index)` (instance)  
**Signature:** `pub fn get_attestation_digest_at(env: Env, index: u32) -> Option<AttestationDigestInfo>`

Returns the 32-byte digest and live revocation status for the append-log entry at `index`.

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — before `init`, the append log is empty (`len == 0`), so any `index` returns `None`.

#### `AttestationDigestInfo` fields

| Field | Type | Description |
|-------|------|-------------|
| `digest` | `BytesN<32>` | The 32-byte digest stored at `index`. |
| `revoked` | `bool` | `true` if `DataKey::AttestationRevoked(index)` is `true`; defaults to `false` when absent. |

**Return value:** `None` when `index >= log.len()`, otherwise `Some(AttestationDigestInfo)`.

---

### `get_attestation_digests(start: u32, limit: u32) → Vec<AttestationDigestInfo>`

**Storage keys:** `DataKey::AttestationAppendLog` (instance), `DataKey::AttestationRevoked(i)` (instance, per index in page)  
**Signature:** `pub fn get_attestation_digests(env: Env, start: u32, limit: u32) -> Vec<AttestationDigestInfo>`

Returns a paginated slice of all append-log entries (both active and revoked) starting at 0-based log index `start`.

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — before `init`, the append log is empty and the view returns an empty `Vec`.

#### Pagination behaviour

- **Page size cap:** `MAX_ATTESTATION_READ_PAGE = 20`.
- **Clamping:** `limit > MAX_ATTESTATION_READ_PAGE` is silently clamped to `20` via `paginate_window` (does not emit an error).
- **Empty `Vec`:** Returned without panicking when `start >= log.len()`, `limit == 0`, or the log is empty.
- **Overflow safety:** Uses `saturating_add` in `paginate_window`.
- **Return element type:** `AttestationDigestInfo` (`digest: BytesN<32>`, `revoked: bool`).

---

### `get_revoked_attestation_digests(start: u32, limit: u32) → Vec<AttestationDigestInfo>`

**Storage keys:** `DataKey::AttestationAppendLog` (instance), `DataKey::AttestationRevoked(i)` (instance, per scanned index)  
**Signature:** `pub fn get_revoked_attestation_digests(env: Env, start: u32, limit: u32) -> Vec<AttestationDigestInfo>`

Scans the append log starting at 0-based index `start` and returns revoked entries as `AttestationDigestInfo` (with `revoked: true`).

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — after validating `limit`, reads an empty append log before `init` and returns an empty `Vec`.

#### Pagination limits and error behaviour

- **Page size cap:** `MAX_ATTESTATION_READ_PAGE = 20`.
- **Zero limit:** `limit == 0` emits [`EscrowError::AttestationReadLimitZero`] (code `57`).
- **Over-limit:** `limit > MAX_ATTESTATION_READ_PAGE` emits [`EscrowError::AttestationReadLimitTooLarge`] (code `58`) rather than silently clamping.
- **Empty `Vec`:** Returned when `limit` is in `1..=20` and `start >= log.len()`, the log is empty, or no entries in the scanned window `[start, min(start + limit, log.len()))` are revoked.
- **Return element type:** `AttestationDigestInfo` (`digest: BytesN<32>`, `revoked: true`).

---

### `get_attestation_limit() → u32`

**Storage key:** `DataKey::AttestationLimit` (instance)  
**Signature:** `pub fn get_attestation_limit(env: Env) -> u32`

Returns the configured maximum number of entries permitted in the attestation append log.

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — returns `DEFAULT_ATTESTATION_LIMIT` (`32`) when `DataKey::AttestationLimit` is absent.

**Return value:** `u32` limit in `[MIN_ATTESTATION_LIMIT, MAX_ATTESTATION_LIMIT]` (`[1, 32]`), defaulting to `32`.

---

### `get_withdraw_requirements() → (bool, bool)`

**Storage keys:** `DataKey::RequireAttestationForWithdraw` (instance), `DataKey::PrimaryAttestationHash` (instance)  
**Signature:** `pub fn get_withdraw_requirements(env: Env) -> (bool, bool)`

Returns the attestation withdrawal-gate configuration and whether a primary attestation hash is currently bound.

**Authorization:** None — pure read; no state mutation.  
**Requires initialization:** No — returns `(false, false)` before `init`.

**Return value:** `(attestation_required, attestation_bound)` where:
- `attestation_required` (`bool`) — `true` when `DataKey::RequireAttestationForWithdraw` is `true` (defaults to `false` when absent).
- `attestation_bound` (`bool`) — `true` when `DataKey::PrimaryAttestationHash` is present in instance storage.
