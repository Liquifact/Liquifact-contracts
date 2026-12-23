# Fee setters — Admin Fee Configuration

This document describes the admin-only fee setters implemented in `escrow/src/lib.rs`:
`set_protocol_fee_bps` and `set_performance_fee_bps`, plus their read-only getters.

---

## Motivation

`init` writes `protocol_fee_bps` once (default `0`) and `performance_fee_bps` is unset (default
`0`). The setters let the admin adjust rates without redeploying the contract, within hardcoded
basis-point bounds.

---

## Entrypoints

### `set_protocol_fee_bps(new_fee_bps: i64) -> i64`

`escrow/src/lib.rs:4507`.

| Field | Value |
|-------|-------|
| **Auth** | Admin only, via `load_escrow_require_admin` (`lib.rs:4290`): loads `DataKey::Escrow` (`EscrowNotInitialized` if absent) then calls `escrow.admin.require_auth()`. |
| **Parameter** | `new_fee_bps`: new protocol fee rate in basis points |
| **Status gate** | None beyond initialization — callable in any status |
| **Validation** | Must satisfy `0 ≤ new_fee_bps ≤ 10_000` |
| **Rejection** | Outside range → `EscrowError::ProtocolFeeBpsOutOfRange` (215) |
| **Effect** | Overwrites `DataKey::ProtocolFeeBps`; emits `ProtocolFeeUpdated` when the value changes. Equal-value calls return early with no write and no event. Returns the stored rate (`i64`). |

### `get_protocol_fee_bps() -> i64`

`escrow/src/lib.rs:4495`. Read-only, unauthenticated. Returns the stored protocol fee rate, or
`0` for legacy/unset instances.

### `set_performance_fee_bps(bps: u32) -> u32`

`escrow/src/lib.rs:4547`.

| Field | Value |
|-------|-------|
| **Auth** | Admin only, via `load_escrow_require_admin` (`lib.rs:4290`): loads `DataKey::Escrow` (`EscrowNotInitialized` if absent) then calls `escrow.admin.require_auth()`. |
| **Parameter** | `bps`: new performance fee rate in basis points |
| **Status gate** | `escrow.status == 0` and `escrow.funded_amount == 0`; otherwise `EscrowError::PerformanceFeeUpdateNotOpen` (302) |
| **Validation** | Must satisfy `bps ≤ 5_000` (`u32`, so no negative values) |
| **Rejection** | Above `5_000` → `EscrowError::PerformanceFeeBpsOutOfRange` (301) |
| **Effect** | Overwrites `DataKey::PerformanceFeeBps`; emits `PerformanceFeeUpdated` when the value changes. Equal-value calls return early with no write and no event. Returns the stored rate (`u32`). |

### `get_performance_fee_bps() -> u32`

`escrow/src/lib.rs:4589`. Read-only, unauthenticated. Returns the stored performance fee rate,
or `0` for legacy/unset instances.

---

## Guard ordering

### `set_protocol_fee_bps`

1. Escrow must be initialized and caller must be `escrow.admin` — `load_escrow_require_admin`
   loads `DataKey::Escrow` and calls `escrow.admin.require_auth()` (`lib.rs:4290`)
2. `ProtocolFeeBpsOutOfRange` (215) — `new_fee_bps < 0` or `new_fee_bps > 10_000`
3. No-op early return if the value equals the stored rate
4. Storage write: `DataKey::ProtocolFeeBps ← new_fee_bps`
5. Event emission: `ProtocolFeeUpdated { old_fee_bps, new_fee_bps }`

### `set_performance_fee_bps`

1. Escrow must be initialized and caller must be `escrow.admin` — `load_escrow_require_admin`
   loads `DataKey::Escrow` and calls `escrow.admin.require_auth()` (`lib.rs:4290`)
2. `PerformanceFeeUpdateNotOpen` (302) — `escrow.status != 0`
3. `PerformanceFeeUpdateNotOpen` (302) — `escrow.funded_amount != 0`
4. `PerformanceFeeBpsOutOfRange` (301) — `bps > 5_000`
5. No-op early return if the value equals the stored rate
6. Storage write: `DataKey::PerformanceFeeBps ← bps`
7. Event emission: `PerformanceFeeUpdated { old_fee_bps, new_fee_bps }`

---

## Events

### `ProtocolFeeUpdated`

Emitted by `set_protocol_fee_bps` when the stored fee changes (`lib.rs:2368`).

| Field | Type | Meaning |
|-------|------|---------|
| `name` (topic) | `Symbol` | `"fee_upd"` |
| `invoice_id` (topic) | `Symbol` | Escrow invoice identifier |
| `old_fee_bps` | `i64` | Fee rate before this update |
| `new_fee_bps` | `i64` | Fee rate after this update |

### `PerformanceFeeUpdated`

Emitted by `set_performance_fee_bps` when the stored fee changes (`lib.rs:2409`).

| Field | Type | Meaning |
|-------|------|---------|
| `name` (topic) | `Symbol` | `"perf_upd"` |
| `invoice_id` (topic) | `Symbol` | Escrow invoice identifier |
| `old_fee_bps` | `u32` | Fee rate before this update |
| `new_fee_bps` | `u32` | Fee rate after this update |

---

## Bounds model

Both ceilings are hardcoded constants in the contract; there is no separate ceiling-storage
setter.

```
Protocol fee:     0 ≤ set_protocol_fee_bps(new_fee_bps) ≤ 10_000   (any status)
Performance fee:  0 ≤ set_performance_fee_bps(bps)      ≤  5_000   (status == 0 and funded_amount == 0 only)
```

---

## Conservation invariant

The fee split computed at `withdraw` time uses the **stored** `DataKey::ProtocolFeeBps`
value at that moment, not the value at init. The conservation invariant
`fee + sme_net == funded_amount` continues to hold regardless of how many times
the fee rate was updated between `init` and `withdraw`.

---

## Cross-references

- [`docs/fees-auth.md`](fees-auth.md) — authorization rules for all fee entrypoints
- [`docs/fees-errors.md`](fees-errors.md) — error codes including `ProtocolFeeBpsOutOfRange` (215), `PerformanceFeeBpsOutOfRange` (301), and `PerformanceFeeUpdateNotOpen` (302)
- [`docs/fees-states.md`](fees-states.md) — state machine overview
- [`docs/escrow-fee-split-conservation.md`](escrow-fee-split-conservation.md) — conservation invariant proofs
