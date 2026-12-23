# Fees: authorization and access rules

> **Compatibility contract:** The behavior documented in this file is a public
> compatibility surface. Entrypoint names, error codes, event shapes, and field
> semantics are preserved across upgrades. Any change to them requires a tested
> migration path.

Documents **who** may configure or realize the fees, **when**, and **what happens on
rejection** — for auditors, integrators, and reviewers. Verified directly against
`escrow/src/lib.rs` (line references below); this is not a design proposal.

> **Scope:** "fees" in this contract means the `protocol_fee_bps` split applied to
> the SME's principal at [`LiquifactEscrow::withdraw`], and the
> `performance_fee_bps` rate stored on the escrow. `protocol_fee_bps` is set at
> `init` and can be updated afterwards by the admin via `set_protocol_fee_bps`;
> `performance_fee_bps` can be set only before funding begins via
> `set_performance_fee_bps` — see [Fee update path](#fee-update-path-admin-authorized) below.

---

## Roles

| Role | Fee-related capability |
|------|------------------------|
| **Admin** | Sets `protocol_fee_bps` at `init`; may update it at any time via `set_protocol_fee_bps`; may set `performance_fee_bps` via `set_performance_fee_bps` only while `status == 0` and `funded_amount == 0`. |
| **SME** (`sme_address`) | Triggers fee *realization* by calling `withdraw`. Does not choose the fee rate; the stored rate at withdrawal time is used. |
| **Treasury** | Passive recipient of the fee transfer inside `withdraw`. **Does not authorize anything on this path** — see [Treasury is not authorized here](#treasury-is-not-authorized-on-the-withdraw-path). |
| **Investor** | No interaction with fees at all. Settlement (`settle`), claims (`claim_investor_payout`), and refunds (`refund`) never apply or reference `protocol_fee_bps`. |

**Invariant (roles):** Only `admin` may write `DataKey::ProtocolFeeBps` (at
`init` or via `set_protocol_fee_bps`) or `DataKey::PerformanceFeeBps` (via
`set_performance_fee_bps`), and only `sme_address` may trigger a fee
realization via `withdraw`. Treasury and investor never appear as authorizers on
any fee path.

---

## Entrypoints

### `init` — configures the fee (admin-authorized)

`escrow/src/lib.rs:3670` (`pub fn init`), fee handling at `3722`–`3727`, `3778`–`3781`.

- **Auth:** `admin.require_auth()` (`lib.rs:3691`) — the same single authorization that gates the
  entire `init` call; there is no fee-specific auth check separate from this.
- **Parameter:** `protocol_fee_bps: Option<i64>`. `None` defaults to `0` (no fee).
- **Validation:** must satisfy `0..=10_000` (basis points), the same envelope as `yield_bps`.
  `10_000` is a legal value — it routes the entire `funded_amount` to the treasury.
- **Rejection:** value outside `0..=10_000` → `EscrowError::ProtocolFeeBpsOutOfRange` (**215**),
  before any storage write. A caller that isn't `admin` fails Soroban's host-level authorization
  check (`Error(Auth, InvalidAction)`) — **not** a typed `EscrowError` — and no part of `init`
  (including the fee write) executes; see [ADR-002](adr/ADR-002-auth-boundaries.md) on why typed
  errors and auth failures are distinct failure classes.
- **Effect:** `protocol_fee_bps` (or `0`) is written to `DataKey::ProtocolFeeBps`; it may later be
  overwritten by `set_protocol_fee_bps`.

**Invariant (init):** The fee write is atomic with the rest of `init` — either
the entire escrow is created with a validated `protocol_fee_bps` in `0..=10_000`,
or no state (including `DataKey::ProtocolFeeBps`) is written. A rejected `init`
must not leave a partially-initialized escrow that later reads a stale or
default fee.

### `withdraw` — realizes the fee (SME-authorized)

`escrow/src/lib.rs:9005` (`pub fn withdraw`). The fee split reads the current
`DataKey::ProtocolFeeBps` value at withdrawal time (`lib.rs:9048`–`9052`), so any admin update
made via `set_protocol_fee_bps` before `withdraw` applies.

- **Auth:** `escrow.sme_address.require_auth()`, via the shared helper `load_escrow_require_sme`
  (`lib.rs:4304`). Admin, investor, and treasury cannot call `withdraw`.
- **Guard order** (read-only checks before auth, storage writes only after all checks pass):

  | # | Check | On failure |
  |---|-------|------------|
  | 1 | Operational pause inactive | `PausedBlocksWithdrawal` (212) |
  | 2 | Legal hold inactive | `LegalHoldBlocksWithdrawal` (123) |
  | 3 | **`sme_address.require_auth()`** | host-level auth failure (not a typed code) |
  | 4 | `status == 1` (funded) | `WithdrawalNotFunded` (124) |
  | 5 | Contract token balance `>= funded_amount` | `InsufficientContractBalance` (165) |
  | 6 | `fee = funded_amount * fee_bps / 10_000` (checked, floor) | `WithdrawFeeArithmeticOverflow` (216) |
  | 7 | `net = funded_amount - fee` (checked) | `WithdrawNetArithmeticUnderflow` (217) — see note below |

  Checks 1–2 are read-only and run **before** the SME authorization call, so an unauthorized
  caller cannot even learn whether the escrow is paused/held from this call's failure mode
  ordering advantage — but note check 3 itself still fails independently of 4–7 regardless of
  fee configuration.

  **Note on 217 (`WithdrawNetArithmeticUnderflow`):** with `fee_bps` validated to `0..=10_000` at
  `init`, `fee` can never exceed `funded_amount`, so this underflow is **unreachable in practice**
  today. It exists as a defensive guard (checked arithmetic on principle, not because a live input
  can trigger it) rather than a reachable rejection path — do not design integration tests
  expecting to hit it under normal configuration.

**Invariant (withdraw):** On any rejection in checks 1–7, no storage write and
no token transfer occurs; `status`, `DistributedPrincipal`, and balances are
unchanged. On success, `net + fee == funded_amount` exactly, `status` becomes
terminal `3`, and `DistributedPrincipal` increases by the full gross
`funded_amount`. Concurrent or retried `withdraw` calls cannot double-realize
the fee because the funded→withdrawn transition is terminal and gated on
`status == 1`.

- **Effect on success:** `status` → `3` (withdrawn, terminal); `DistributedPrincipal` increases by
  the **full gross** `funded_amount` (fee + net combined) so liability accounting stays correct
  regardless of the split; `fee` transfers to treasury (skipped entirely when `fee == 0` — no
  transfer call is made, preserving the pre-fee gas profile); `net` transfers to `sme_address`.
  Emits [`SmeWithdrew`](#event-smewithdrew).

### `get_protocol_fee_bps` — reads the configured rate (unauthenticated)

`escrow/src/lib.rs:4495`.

- **Auth:** none — pure read, callable by anyone, no state mutation.
- **Returns:** `0` for escrows created before this field existed (additive-key default per
  [ADR-007](adr/ADR-007-storage-key-evolution.md)) or for escrows where `protocol_fee_bps` was
  never supplied at `init`.

**Compatibility contract:** `get_protocol_fee_bps` is a pure read with no auth
and no state mutation. Its return type (`i64`), units (basis points), and
default (`0` for unset/legacy escrows) are stable. Callers may rely on the
returned value being in `0..=10_000` for any escrow created by a version of
this contract that validated the parameter at `init`.

### `set_protocol_fee_bps(new_fee_bps: i64)` — updates the protocol fee (admin-authorized)

`escrow/src/lib.rs:4507`.

| Field | Value |
|-------|-------|
| **Auth** | Admin only, via `load_escrow_require_admin` (`lib.rs:4290`): loads `DataKey::Escrow` (`EscrowNotInitialized` if absent) then calls `escrow.admin.require_auth()`. |
| **Bounds** | `new_fee_bps` must satisfy `0..=10_000`. Out of range → `EscrowError::ProtocolFeeBpsOutOfRange` (215), checked before any storage write. |
| **Status gate** | None beyond initialization — callable in any escrow status. |
| **Event** | `ProtocolFeeUpdated { name: "fee_upd", invoice_id, old_fee_bps, new_fee_bps }` (`lib.rs:2368`), emitted only when the value actually changes. |
| **Effect** | Overwrites `DataKey::ProtocolFeeBps`. If `new_fee_bps` equals the stored value (default `0` if absent), returns immediately with no write and no event. Returns the stored fee rate (`i64`). |

### `get_performance_fee_bps` — reads the configured performance fee (unauthenticated)

`escrow/src/lib.rs:4589`.

- **Auth:** none — pure read, callable by anyone, no state mutation.
- **Returns:** stored `DataKey::PerformanceFeeBps` (`u32`), default `0` if unset.

### `set_performance_fee_bps(bps: u32)` — sets the performance fee (admin-authorized)

`escrow/src/lib.rs:4547`.

| Field | Value |
|-------|-------|
| **Auth** | Admin only, via `load_escrow_require_admin` (`lib.rs:4290`): loads `DataKey::Escrow` (`EscrowNotInitialized` if absent) then calls `escrow.admin.require_auth()`. |
| **Status gate** | `escrow.status == 0` (`PerformanceFeeUpdateNotOpen`, 302) **and** `escrow.funded_amount == 0` (`PerformanceFeeUpdateNotOpen`, 302). Checked after admin auth, before bounds. |
| **Bounds** | `bps <= 5_000` (type `u32` makes negative values unrepresentable). Above 5_000 → `EscrowError::PerformanceFeeBpsOutOfRange` (301). |
| **Event** | `PerformanceFeeUpdated { name: "perf_upd", invoice_id, old_fee_bps, new_fee_bps }` (`lib.rs:2409`), emitted only when the value actually changes. |
| **Effect** | Overwrites `DataKey::PerformanceFeeBps`. If `bps` equals the stored value (default `0` if absent), returns immediately with no write and no event. Returns the stored fee rate (`u32`). |

---

## Fee update path (admin-authorized)

Both fee rates have admin-only setters after `init`:

- `set_protocol_fee_bps` has **no status gate** and is bounded by the hardcoded
  `0..=10_000` envelope. It can be called before, during, or after funding and even after
  withdrawal; only subsequent withdrawals are affected.
- `set_performance_fee_bps` is gated to the pre-funding window (`status == 0` and
  `funded_amount == 0`) and bounded by the hardcoded `0..=5_000` ceiling. Once any principal is
  committed or the escrow leaves `status == 0`, the performance fee is fixed
  (`PerformanceFeeUpdateNotOpen`, 302).

Neither setter requires a prior `init` value other than the escrow itself existing; both return
early without writing or emitting when the requested rate equals the stored rate.

**Compatibility contract:** The setter names, admin-only authorization, bounds
(`0..=10_000` for protocol, `0..=5_000` for performance), status gate on the performance
setter, error codes (`215`, `301`, `302`), and event shapes (`fee_upd`, `perf_upd`) are stable.
No other role can invoke either setter; unauthorized calls fail Soroban's host-level
authorization check, not a typed `EscrowError`.

## Treasury is not authorized on the withdraw path

The treasury address only appears in `withdraw` as a **payment destination** —
`Self::treasury_or_fail(&env)` (`lib.rs:3487`) reads the stored address with no `require_auth()`
call attached. This is intentional and matches normal payment semantics (a recipient doesn't need
to authorize receiving funds), but it is easy to conflate with
[`sweep_terminal_dust`](escrow-token-safety.md), a *different* entrypoint where the treasury **is**
the caller and **does** authorize (`treasury.require_auth()`). Do not assume "treasury involved" ⇒
"treasury authorized" — check the specific entrypoint.

## Event: `SmeWithdrew`

`escrow/src/lib.rs:2706` (`pub struct SmeWithdrew`). Emitted exactly once per successful `withdraw`, after both transfers
complete.

| Field | Type | Meaning |
|-------|------|---------|
| `name` (topic) | `Symbol` | `"sme_wd"` |
| `invoice_id` (topic) | `Symbol` | The escrow's invoice identifier |
| `amount` | `i128` | **Net** amount transferred to the SME (`funded_amount - fee`) — not the gross `funded_amount` |
| `recipient` | `Address` | The `sme_address` that received `amount` |
| `fee` | `i128` | Protocol fee transferred to treasury (`0` when `protocol_fee_bps == 0`) |

Indexers reconstructing gross principal must compute `amount + fee`, not read `amount` alone.

**Compatibility contract:** The `SmeWithdrew` event name (`"sme_wd"`), topic
layout (`invoice_id`), and field set (`amount`, `recipient`, `fee`) are stable.
`amount` is always net and `fee` is always the protocol fee; the sum equals the
gross `funded_amount`. Indexers may rely on exactly one emission per successful
`withdraw` and on no emission for rejected calls.

---

## Worked example

Escrow created with `funded_amount = 1,000,000` (base units) at withdrawal time.

| `protocol_fee_bps` | `fee` (`funded × bps ÷ 10 000`, floor) | `net` to SME | Treasury transfer made? |
|---|---|---|---|
| `0` (default / unset) | `0` | `1,000,000` | No — zero-fee path skips the treasury call entirely |
| `250` (2.5%) | `25,000` | `975,000` | Yes |
| `10,000` (100%) | `1,000,000` | `0` | Yes — SME transfer is skipped (`net == 0`), only treasury is paid |

**Rounding example** showing the floor favors the SME: `funded_amount = 1,000`, `protocol_fee_bps =
333` (3.33%): `fee = 1000 × 333 ÷ 10 000 = 33.3 → 33` (floored). `net = 967`. The `0.3` unit of
sub-basis-point residue stays with the SME; the treasury is never over-charged by rounding.

**Conservation invariant** (holds for every successful `withdraw`, verified by
`checked_add`/`checked_sub` at every step): `net + fee == funded_amount`, exactly, with no principal
created or destroyed by the split.

**Boundary cases covered by this contract:**

- `protocol_fee_bps = 0` (default/unset): `fee = 0`, treasury transfer skipped, SME receives gross.
- `protocol_fee_bps = 10_000` (max): `fee = funded_amount`, `net = 0`, SME transfer skipped.
- Rounding: floor division always favors the SME; treasury is never over-charged.
- Invalid input (`< 0` or `> 10_000`): rejected at `init` with
  `EscrowError::ProtocolFeeBpsOutOfRange` (215) before any storage write.

---

## Cross-references

- [ADR-002: Authorization Boundaries](adr/ADR-002-auth-boundaries.md) — the general
  canonical-sequence rule (`guard_not_legal_hold` → `require_auth` → writes) that `withdraw`
  follows; this document is the fee-specific instance of that pattern.
- [ADR-007: Storage Key Evolution](adr/ADR-007-storage-key-evolution.md) — why
  `get_protocol_fee_bps` defaults to `0` for pre-existing escrow instances.
- [`docs/escrow-token-safety.md`](escrow-token-safety.md) — the balance-delta-checked transfer
  wrapper both the fee and net legs of `withdraw` use.

## Compatibility test coverage

The invariants above are exercised by `escrow/src/tests/fees.rs`. That suite is
the executable contract for this document: success paths, rejection paths
(out-of-range `init`, unauthorized `withdraw`, unfunded `withdraw`), boundary
values (`0`, `10_000`, rounding), and regression cases for the zero-fee gas
profile and the `SmeWithdrew` event shape. Any change to fee behavior must
update both this document and that suite together.
