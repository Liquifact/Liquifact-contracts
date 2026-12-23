//! Compliance legal-hold state machine (ADR-004).
//!
//! Extracted from `lib.rs` as a pure move: entrypoints, getters, events and
//! guards keep their names, signatures, storage keys, error codes and event
//! layouts identical. Everything is re-exported from the crate root.

use soroban_sdk::{contractevent, contractimpl, symbol_short, Env, Symbol};

use crate::{
    ensure, fail, DataKey, EscrowError, LiquifactEscrow, LiquifactEscrowArgs, LiquifactEscrowClient,
};

#[contractevent]
pub struct LegalHoldChanged {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    /// `1` = hold enabled, `0` = cleared.
    pub active: u32,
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
#[allow(dead_code)]
#[contractevent]
/// NOTE: Defined but never emitted — no `update_legal_hold_clear_delay` setter
/// exists yet.  Marked as dead code; remove or wire up when the feature is added.
pub struct LegalHoldClearDelayUpdated {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
    pub old_delay: u64,
    pub new_delay: u64,
}
#[contractevent]
pub struct LegalHoldClearCancelled {
    #[topic]
    pub name: Symbol,
    #[topic]
    pub invoice_id: Symbol,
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

#[contractimpl]
impl LiquifactEscrow {
    pub(crate) fn legal_hold_active(env: &Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::LegalHold)
            .unwrap_or(false)
    }

    /// Whether a compliance/legal hold is active (defaults to `false` if unset).
    pub fn get_legal_hold(env: Env) -> bool {
        Self::legal_hold_active(&env)
    }
    /// Configured minimum delay between [`LiquifactEscrow::request_clear_legal_hold`]
    /// and [`LiquifactEscrow::set_legal_hold(env, false)`]. Defaults to `0`.
    pub fn get_legal_hold_clear_delay(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::LegalHoldClearDelay)
            .unwrap_or(0)
    }
    /// Reserved minimum ledger timestamp at which a pending legal-hold clear may be applied.
    /// `None` means no request has been recorded.
    pub fn get_legal_hold_clearable_at(env: Env) -> Option<u64> {
        env.storage().instance().get(&DataKey::LegalHoldClearableAt)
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
}
