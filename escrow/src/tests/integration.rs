//! End-to-end escrow lifecycle coverage against the current `LiquifactEscrowClient` API.
//!
//! These tests deliberately use Stellar Asset Contract tokens rather than mocks so funding,
//! claims, withdrawals, refunds, and terminal dust all exercise the same token boundary used by
//! production. Contract logic is out of scope for this module.

use super::*;
use crate::{LegalHoldChanged, LiquifactEscrow};
use soroban_sdk::{testutils::Events, Address, String, Vec as SorobanVec};

fn init_real_escrow<'a>(
    env: &'a Env,
    invoice_id: &str,
    target: i128,
    yield_bps: i64,
    maturity: u64,
) -> (
    LiquifactEscrowClient<'a>,
    StellarTestToken<'a>,
    Address,
    Address,
    Address,
) {
    env.mock_all_auths();
    let token = install_stellar_asset_token(env);
    let (escrow_id, client) = deploy_with_id(env);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);
    client.init(
        &admin,
        &String::from_str(env, invoice_id),
        &sme,
        &target,
        &yield_bps,
        &maturity,
        &token.id,
        &None,
        &treasury,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None::<i64>,
    );
    (client, token, escrow_id, admin, sme)
}

fn mint_and_fund(
    client: &LiquifactEscrowClient<'_>,
    token: &StellarTestToken<'_>,
    investor: &Address,
    amount: i128,
) {
    token.stellar.mint(investor, &amount);
    client.fund(investor, &amount);
}

#[test]
fn lifecycle_open_fund_overfund_snapshot_settle_and_claim() {
    let env = Env::default();
    let (client, token, _escrow_id, _admin, _sme) =
        init_real_escrow(&env, "LIFECYCLE", 100, 1_200, 0);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    assert_eq!(client.get_escrow().status, 0);
    mint_and_fund(&client, &token, &alice, 60);
    assert_eq!(client.get_escrow().status, 0);
    mint_and_fund(&client, &token, &bob, 60);

    let snapshot = client
        .get_funding_close_snapshot()
        .expect("funding snapshot");
    assert_eq!(snapshot.total_principal, 120);
    assert_eq!(snapshot.funding_target, 100);
    assert_eq!(client.get_contribution(&alice), 60);
    assert_eq!(client.get_contribution(&bob), 60);

    // The SAC balance already contains principal; add the deterministic yield pool.
    token.stellar.mint(&client.address, &14);
    let settled = client.settle();
    assert_eq!(settled.escrow.status, 2);
    client.claim_investor_payout(&alice);
    client.claim_investor_payout(&bob);
    assert!(client.is_investor_claimed(&alice));
    assert!(client.is_investor_claimed(&bob));
}

#[test]
fn tiered_yield_commitment_locks_and_claims() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let tiers = SorobanVec::from_array(
        &env,
        [
            YieldTier {
                min_lock_secs: 10,
                yield_bps: 1_000,
            },
            YieldTier {
                min_lock_secs: 20,
                yield_bps: 1_200,
            },
        ],
    );
    // Reinitialize is intentionally impossible; initialize a dedicated tiered instance instead.
    let (client, token, _escrow_id, _admin, _sme) = {
        let token = install_stellar_asset_token(&env);
        let (id, client) = deploy_with_id(&env);
        client.init(
            &admin,
            &String::from_str(&env, "TIERS2"),
            &sme,
            &100,
            &800,
            &0,
            &token.id,
            &None,
            &Address::generate(&env),
            &Some(tiers),
            &None,
            &None,
            &None,
            &None,
            &None,
            &None,
            &None,
            &None::<i64>,
        );
        (client, token, id, admin, sme)
    };
    let base = Address::generate(&env);
    let locked = Address::generate(&env);
    mint_and_fund(&client, &token, &base, 40);
    token.stellar.mint(&locked, &60);
    client.fund_with_commitment(&locked, &60, &20);
    assert_eq!(client.get_investor_yield_bps(&base), 800);
    assert_eq!(client.get_investor_yield_bps(&locked), 1_200);
    assert!(client.get_investor_claim_not_before(&locked) > env.ledger().timestamp());
    token.stellar.mint(&client.address, &12);
    client.settle();
    client.claim_investor_payout(&base);
    env.ledger().set_timestamp(21);
    client.claim_investor_payout(&locked);
    assert!(client.is_investor_claimed(&locked));
}

#[test]
fn legal_hold_blocks_and_resumes_with_ordered_events() {
    let env = Env::default();
    let (client, token, _escrow_id, _admin, _sme) = init_real_escrow(&env, "HOLD", 100, 0, 0);
    let investor = Address::generate(&env);
    mint_and_fund(&client, &token, &investor, 40);
    client.set_legal_hold(&true);
    let hold_on = env.events().all();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        client.fund(&investor, &60);
    }))
    .is_err());
    client.set_legal_hold(&false);
    let hold_off = env.events().all();
    assert_eq!(
        hold_on.events().last().unwrap().clone(),
        LegalHoldChanged {
            name: symbol_short!("legalhld"),
            invoice_id: client.get_escrow().invoice_id.clone(),
            active: 1,
        }
        .to_xdr(&env, &client.address)
    );
    assert_eq!(
        hold_off.events().last().unwrap().clone(),
        LegalHoldChanged {
            name: symbol_short!("legalhld"),
            invoice_id: client.get_escrow().invoice_id,
            active: 0,
        }
        .to_xdr(&env, &client.address)
    );
    mint_and_fund(&client, &token, &investor, 60);
    assert_eq!(client.settle().escrow.status, 2);
}

#[test]
fn withdraw_transfers_real_tokens_and_distributes_principal() {
    let env = Env::default();
    let (client, token, escrow_id, _admin, sme) = init_real_escrow(&env, "WITHDRAW", 100, 0, 0);
    let investor = Address::generate(&env);
    mint_and_fund(&client, &token, &investor, 100);
    assert_eq!(token.token.balance(&escrow_id), 100);
    let before = token.token.balance(&sme);
    client.withdraw();
    assert_eq!(token.token.balance(&sme) - before, 100);
    assert_eq!(token.token.balance(&escrow_id), 0);
    assert_eq!(client.get_escrow().status, 3);
    assert_eq!(client.get_distributed_principal(), 100);
}

#[test]
fn cancellation_refund_and_terminal_dust_preserve_liabilities() {
    let env = Env::default();
    let (client, token, escrow_id, _admin, _sme) = init_real_escrow(&env, "CANCEL", 100, 0, 0);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    mint_and_fund(&client, &token, &alice, 40);
    mint_and_fund(&client, &token, &bob, 30);
    token.stellar.mint(&escrow_id, &5);
    client.cancel_funding();
    assert_eq!(client.get_escrow().status, 4);
    assert_contract_error(
        client.try_sweep_terminal_dust(&6),
        EscrowError::SweepExceedsLiabilityFloor,
    );
    assert_eq!(client.sweep_terminal_dust(&5), 5);
    client.refund(&alice);
    assert_eq!(client.get_distributed_principal(), 40);
    client.refund(&bob);
    assert_eq!(client.get_distributed_principal(), 70);
}

#[test]
fn refund_batch_matches_individual_refund_accounting() {
    let env = Env::default();
    let (client, token, _escrow_id, _admin, _sme) = init_real_escrow(&env, "RBATCH", 200, 0, 0);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    mint_and_fund(&client, &token, &alice, 30);
    mint_and_fund(&client, &token, &bob, 70);
    client.cancel_funding();
    let mut investors = SorobanVec::new(&env);
    investors.push_back(alice.clone());
    investors.push_back(bob.clone());
    let result = client.refund_batch(&investors);
    assert_eq!(result.0, 2);
    assert_eq!(result.1, 100);
    assert_eq!(client.get_distributed_principal(), 100);
    assert_eq!(client.get_contribution(&alice), 0);
    assert_eq!(client.get_contribution(&bob), 0);
}

#[test]
fn admin_handover_uses_current_two_step_api() {
    let env = Env::default();
    let (client, _token, _escrow_id, _admin, _sme) = init_real_escrow(&env, "ADMIN", 1, 0, 0);
    let candidate = Address::generate(&env);
    client.propose_admin(&candidate, &None);
    assert_eq!(client.get_pending_admin(), Some(candidate.clone()));
    client.accept_admin();
    assert_eq!(client.get_escrow().admin, candidate);
    assert_eq!(client.get_pending_admin(), None);
}

#[test]
fn admin_recovery_requires_expired_proposal_timelock() {
    let env = Env::default();
    let (client, _token, _escrow_id, admin, _sme) = init_real_escrow(&env, "RECOVER", 1, 0, 0);
    let candidate = Address::generate(&env);
    client.propose_admin(&candidate, &Some(crate::MIN_ADMIN_PROPOSAL_VALIDITY_SECS));
    let reason = String::from_str(&env, "unreachable successor");
    assert_contract_error(
        client.try_recover_admin(&reason),
        EscrowError::AdminRecoveryNotExpired,
    );
    let expiry = client.get_pending_admin_expiry().unwrap();
    env.ledger().set_timestamp(expiry + 1);
    assert_eq!(client.recover_admin(&reason), candidate);
    assert_eq!(client.get_pending_admin(), None);
    assert_eq!(client.get_escrow().admin, admin);
}

// Legacy tests intentionally dropped from this port:
// - finalize_close success/guard/concurrency/auth tests: finalize_close and close metadata were
//   removed; current terminal paths are settle, withdraw, claim_investor_payout, and dust sweep.
// - old admin-transfer proposal metadata tests: replaced by propose_admin/accept_admin/recover_admin
//   and the current pending-admin views above.
