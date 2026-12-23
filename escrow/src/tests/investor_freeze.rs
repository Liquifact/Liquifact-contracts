use super::*;
use crate::MAX_INVESTOR_ALLOWLIST_BATCH;
use soroban_sdk::IntoVal;

// ── helpers ──────────────────────────────────────────────────────────────────

/// Set up two investors A and B, each funding `amount` into a fresh escrow.
/// Returns `(client, admin, investor_a, investor_b, token_id, escrow_id)`.
fn setup_two_investors(
    env: &Env,
    amount: i128,
) -> (
    LiquifactEscrowClient<'_>,
    Address,
    Address,
    Address,
    Address,
    Address,
) {
    env.mock_all_auths();

    let sac = env.register_stellar_asset_contract_v2(Address::generate(env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(env, &token_id);

    let escrow_id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(env, &escrow_id);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);

    client.init(
        &admin,
        &soroban_sdk::String::from_str(env, "INV-FREEZE"),
        &sme,
        &(amount * 2),
        &800i64,
        &0u64,
        &token_id,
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

    let investor_a = Address::generate(env);
    let investor_b = Address::generate(env);

    sac_admin.mint(&investor_a, &amount);
    sac_admin.mint(&investor_b, &amount);

    client.fund(&investor_a, &amount);
    client.fund(&investor_b, &amount);

    (client, admin, investor_a, investor_b, token_id, escrow_id)
}

// ── set_investor_frozen / get_investor_freeze ────────────────────────────────

#[test]
fn freeze_stores_and_view_returns_correct_values() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    // initially not frozen
    let (frozen, code) = client.get_investor_freeze(&investor_a);
    assert!(!frozen);
    assert_eq!(code, 0);

    // freeze with reason code 42
    client.set_investor_frozen(&investor_a, &true, &42u32);
    let (frozen, code) = client.get_investor_freeze(&investor_a);
    assert!(frozen);
    assert_eq!(code, 42);

    // unfreeze
    client.set_investor_frozen(&investor_a, &false, &0u32);
    let (frozen, code) = client.get_investor_freeze(&investor_a);
    assert!(!frozen);
    assert_eq!(code, 0);
}

#[test]
fn freeze_no_op_fails_with_unchanged_error() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    // freeze once, then try to freeze again — should fail
    client.set_investor_frozen(&investor_a, &true, &1u32);
    let result = client.try_set_investor_frozen(&investor_a, &true, &1u32);
    assert_contract_error(result, EscrowError::InvestorFreezeUnchanged);
}

#[test]
fn non_admin_cannot_freeze() {
    let env = Env::default();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    // only mock auths for investor_b (not the admin)
    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &investor_b,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &client.address,
            fn_name: "set_investor_frozen",
            args: (investor_a.clone(), true, 0u32).into_val(&env),
            sub_invokes: &[],
        },
    }]);

    let result = client.try_set_investor_frozen(&investor_a, &true, &0u32);
    // Should fail with auth error (not admin)
    assert!(result.is_err());
}

// ── freeze event payload ─────────────────────────────────────────────────────

#[test]
fn freeze_emits_correct_event() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    client.set_investor_frozen(&investor_a, &true, &99u32);

    // The freeze event is the last event emitted by the call.
    let all_events = env.events().all();
    assert_eq!(
        all_events.events().last().unwrap().clone(),
        InvestorFreezeChanged {
            name: symbol_short!("inv_frz"),
            investor: investor_a.clone(),
            invoice_id: client.get_escrow().invoice_id,
            frozen: 1u32,
            reason_code: 99u32,
        }
        .to_xdr(&env, &client.address)
    );
}

// ── claim_investor_payout blocked for frozen ──────────────────────────────────

#[test]
fn frozen_investor_cannot_claim_unfrozen_can() {
    let env = Env::default();
    env.mock_all_auths();

    let amount: i128 = 1_000_000;
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(&env, &token_id);
    let token = soroban_sdk::token::TokenClient::new(&env, &token_id);

    let escrow_id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(&env, &escrow_id);
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let treasury = Address::generate(&env);

    client.init(
        &admin,
        &soroban_sdk::String::from_str(&env, "INV-CLAIM-FREEZE"),
        &sme,
        &(amount * 2),
        &800i64,
        &0u64,
        &token_id,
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

    let investor_a = Address::generate(&env);
    let investor_b = Address::generate(&env);

    sac_admin.mint(&investor_a, &amount);
    sac_admin.mint(&investor_b, &amount);
    client.fund(&investor_a, &amount);
    client.fund(&investor_b, &amount);

    // mint payout tokens to the escrow so settle is pre-funded and transfers can succeed
    let total_payout = amount * 2 + (amount * 2 * 800 / 10_000);
    sac_admin.mint(&escrow_id, &total_payout);
    // settle
    client.settle();

    // freeze investor_a
    client.set_investor_frozen(&investor_a, &true, &1u32);

    // investor_a's claim fails
    let res = client.try_claim_investor_payout(&investor_a);
    assert_contract_error(res, EscrowError::InvestorFrozen);

    // record investor_b's balance before claim
    let b_before = token.balance(&investor_b);

    // investor_b's claim succeeds
    client.claim_investor_payout(&investor_b);
    let b_after = token.balance(&investor_b);
    assert!(b_after > b_before, "investor_b should have received payout");

    // unfreeze investor_a, then their claim succeeds
    client.set_investor_frozen(&investor_a, &false, &0u32);
    let a_before = token.balance(&investor_a);
    client.claim_investor_payout(&investor_a);
    let a_after = token.balance(&investor_a);
    assert!(
        a_after > a_before,
        "investor_a should receive payout after unfreeze"
    );
}

// ── fund blocked for frozen ──────────────────────────────────────────────────

#[test]
fn frozen_investor_cannot_fund_unfrozen_can() {
    let env = Env::default();
    env.mock_all_auths();

    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(&env, &token_id);

    let escrow_id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(&env, &escrow_id);
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let treasury = Address::generate(&env);

    client.init(
        &admin,
        &soroban_sdk::String::from_str(&env, "INV-FUND-FREEZE"),
        &sme,
        &10_000_000i128,
        &800i64,
        &0u64,
        &token_id,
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

    let investor_a = Address::generate(&env);
    sac_admin.mint(&investor_a, &5_000_000i128);

    // freeze before any funding
    client.set_investor_frozen(&investor_a, &true, &7u32);

    let res = client.try_fund(&investor_a, &1_000_000i128);
    assert_contract_error(res, EscrowError::InvestorFrozen);

    // unfreeze → funding works
    client.set_investor_frozen(&investor_a, &false, &0u32);
    client.fund(&investor_a, &1_000_000i128);
    let (frozen, _) = client.get_investor_freeze(&investor_a);
    assert!(!frozen);
}

// ── unfund blocked for frozen ────────────────────────────────────────────────

#[test]
fn frozen_investor_cannot_unfund_unfrozen_can() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    client.set_investor_frozen(&investor_a, &true, &3u32);

    let res = client.try_unfund(&investor_a, &500_000i128);
    assert_contract_error(res, EscrowError::InvestorFrozen);

    client.set_investor_frozen(&investor_a, &false, &0u32);
    // should succeed after unfreeze
    client.unfund(&investor_a, &500_000i128);
}

// ── refund blocked for frozen ────────────────────────────────────────────────

#[test]
fn frozen_investor_cannot_refund_unfrozen_can() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, _investor_b, _token_id, escrow_id) =
        setup_two_investors(&env, 1_000_000);

    // cancel the escrow
    client.cancel_funding();

    client.set_investor_frozen(&investor_a, &true, &5u32);

    let res = client.try_refund(&investor_a);
    assert_contract_error(res, EscrowError::InvestorFrozen);

    // unfreeze → refund works
    client.set_investor_frozen(&investor_a, &false, &0u32);
    client.refund(&investor_a);
}

// ── refund_batch skips frozen ────────────────────────────────────────────────

#[test]
fn refund_batch_skips_frozen_refunds_unfrozen() {
    let env = Env::default();
    env.mock_all_auths();

    let amount: i128 = 1_000_000;
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(&env, &token_id);
    let token = soroban_sdk::token::TokenClient::new(&env, &token_id);

    let escrow_id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(&env, &escrow_id);
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let treasury = Address::generate(&env);

    client.init(
        &admin,
        &soroban_sdk::String::from_str(&env, "BATCH-FREEZE"),
        &sme,
        &(amount * 2),
        &800i64,
        &0u64,
        &token_id,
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

    let investor_a = Address::generate(&env);
    let investor_b = Address::generate(&env);

    sac_admin.mint(&investor_a, &amount);
    sac_admin.mint(&investor_b, &amount);
    client.fund(&investor_a, &amount);
    client.fund(&investor_b, &amount);

    // cancel escrow
    client.cancel_funding();

    // freeze investor_a
    client.set_investor_frozen(&investor_a, &true, &9u32);

    let b_before = token.balance(&investor_b);
    let a_before = token.balance(&investor_a);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());
    batch.push_back(investor_b.clone());

    // batch should succeed (investor_a is silently skipped)
    client.refund_batch(&batch);

    // investor_b was refunded
    let b_after = token.balance(&investor_b);
    assert!(b_after > b_before, "investor_b should be refunded");

    // investor_a was NOT refunded (still frozen)
    let a_after = token.balance(&investor_a);
    assert_eq!(
        a_after, a_before,
        "investor_a should NOT be refunded while frozen"
    );
}

// ── set_investors_frozen (batch) ─────────────────────────────────────────────

#[test]
fn batch_freeze_and_unfreeze_updates_all_and_emits_event_per_address() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);
    let investor_c = Address::generate(&env);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());
    batch.push_back(investor_b.clone());
    batch.push_back(investor_c.clone());

    client.set_investors_frozen(&batch, &true, &77u32);

    assert_eq!(client.get_investor_freeze(&investor_a), (true, 77));
    assert_eq!(client.get_investor_freeze(&investor_b), (true, 77));
    assert_eq!(client.get_investor_freeze(&investor_c), (true, 77));

    let invoice_id = client.get_escrow().invoice_id;
    let all_events = env.events().all();
    let events = all_events.events();
    let len = events.len();
    assert!(len >= 3);
    for (offset, inv) in [investor_a.clone(), investor_b.clone(), investor_c.clone()]
        .iter()
        .enumerate()
    {
        assert_eq!(
            events[len - 3 + offset].clone(),
            InvestorFreezeChanged {
                name: symbol_short!("inv_frz"),
                investor: inv.clone(),
                invoice_id: invoice_id.clone(),
                frozen: 1u32,
                reason_code: 77u32,
            }
            .to_xdr(&env, &client.address)
        );
    }

    // Batch unfreeze
    client.set_investors_frozen(&batch, &false, &0u32);

    assert_eq!(client.get_investor_freeze(&investor_a), (false, 0));
    assert_eq!(client.get_investor_freeze(&investor_b), (false, 0));
    assert_eq!(client.get_investor_freeze(&investor_c), (false, 0));
}

#[test]
fn batch_freeze_rejects_empty_batch() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, _investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    let empty = soroban_sdk::Vec::<Address>::new(&env);
    let res = client.try_set_investors_frozen(&empty, &true, &1u32);
    assert_contract_error(res, EscrowError::InvestorBatchEmpty);
}

#[test]
fn batch_freeze_enforces_max_batch_bound() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, _investor_a, _investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    let mut oversized = soroban_sdk::Vec::new(&env);
    for _ in 0..=MAX_INVESTOR_ALLOWLIST_BATCH {
        oversized.push_back(Address::generate(&env));
    }
    let res = client.try_set_investors_frozen(&oversized, &true, &5u32);
    assert_contract_error(res, EscrowError::InvestorBatchTooLarge);

    // Exactly MAX_INVESTOR_ALLOWLIST_BATCH succeeds
    let mut max_batch = soroban_sdk::Vec::new(&env);
    for _ in 0..MAX_INVESTOR_ALLOWLIST_BATCH {
        max_batch.push_back(Address::generate(&env));
    }
    client.set_investors_frozen(&max_batch, &true, &5u32);
    for i in 0..max_batch.len() {
        let inv = max_batch.get(i).unwrap();
        assert_eq!(client.get_investor_freeze(&inv), (true, 5));
    }
}

#[test]
fn batch_freeze_rejects_duplicates_atomically() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());
    batch.push_back(investor_b.clone());
    batch.push_back(investor_a.clone());

    let res = client.try_set_investors_frozen(&batch, &true, &12u32);
    assert_contract_error(res, EscrowError::InvestorFreezeBatchDuplicate);

    // Neither address should have been modified
    assert_eq!(client.get_investor_freeze(&investor_a), (false, 0));
    assert_eq!(client.get_investor_freeze(&investor_b), (false, 0));
}

#[test]
fn batch_freeze_is_atomic_on_unchanged_entry() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    // Pre-freeze investor_b
    client.set_investor_frozen(&investor_b, &true, &1u32);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());
    batch.push_back(investor_b.clone());

    let res = client.try_set_investors_frozen(&batch, &true, &2u32);
    assert_contract_error(res, EscrowError::InvestorFreezeUnchanged);

    // investor_a must remain unfrozen due to atomic rollback
    assert_eq!(client.get_investor_freeze(&investor_a), (false, 0));
    assert_eq!(client.get_investor_freeze(&investor_b), (true, 1));
}

#[test]
fn non_admin_cannot_batch_freeze() {
    let env = Env::default();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &investor_b,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &client.address,
            fn_name: "set_investors_frozen",
            args: (batch.clone(), true, 0u32).into_val(&env),
            sub_invokes: &[],
        },
    }]);

    let result = client.try_set_investors_frozen(&batch, &true, &0u32);
    assert!(result.is_err());
}

#[test]
fn batch_freeze_matches_single_under_legal_hold() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, _admin, investor_a, investor_b, _token_id, _escrow_id) =
        setup_two_investors(&env, 1_000_000);

    client.set_legal_hold(&true);

    let mut batch = soroban_sdk::Vec::new(&env);
    batch.push_back(investor_a.clone());
    batch.push_back(investor_b.clone());

    client.set_investors_frozen(&batch, &true, &99u32);
    assert_eq!(client.get_investor_freeze(&investor_a), (true, 99));
    assert_eq!(client.get_investor_freeze(&investor_b), (true, 99));
}

// ── get_investor_freezes (batch view) ────────────────────────────────────────

fn setup_batch_freeze_view_investors(
    env: &Env,
    amount: i128,
) -> (
    LiquifactEscrowClient<'_>,
    Address,
    Address,
) {
    env.mock_all_auths();

    let sac = env.register_stellar_asset_contract_v2(Address::generate(env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(env, &token_id);

    let escrow_id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(env, &escrow_id);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);

    client.init(
        &admin,
        &soroban_sdk::String::from_str(env, "INVFREEZE"),
        &sme,
        &(amount * 2),
        &800i64,
        &0u64,
        &token_id,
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

    let investor_a = Address::generate(env);
    let investor_b = Address::generate(env);

    sac_admin.mint(&investor_a, &amount);
    sac_admin.mint(&investor_b, &amount);

    client.fund(&investor_a, &amount);
    client.fund(&investor_b, &amount);

    (client, investor_a, investor_b)
}

#[test]
fn get_investor_freezes_returns_statuses_in_input_order() {
    let env = Env::default();
    let (client, investor_a, investor_b) = setup_batch_freeze_view_investors(&env, 1_000_000);
    let unknown = Address::generate(&env);

    client.set_investor_frozen(&investor_a, &true, &12u32);

    let mut investors = soroban_sdk::Vec::new(&env);
    investors.push_back(investor_b.clone());
    investors.push_back(investor_a.clone());
    investors.push_back(unknown.clone());

    let freezes = client.get_investor_freezes(&investors);
    assert_eq!(freezes.len(), 3);
    assert_eq!(freezes.get(0).unwrap(), client.get_investor_freeze(&investor_b));
    assert_eq!(freezes.get(1).unwrap(), client.get_investor_freeze(&investor_a));
    assert_eq!(freezes.get(2).unwrap(), client.get_investor_freeze(&unknown));
    assert_eq!(freezes.get(0).unwrap(), (false, 0));
    assert_eq!(freezes.get(1).unwrap(), (true, 12));
    assert_eq!(freezes.get(2).unwrap(), (false, 0));
}

#[test]
fn get_investor_freezes_empty_input_returns_empty_vec() {
    let env = Env::default();
    let (client, _investor_a, _investor_b) = setup_batch_freeze_view_investors(&env, 1_000_000);

    let empty = soroban_sdk::Vec::new(&env);
    let freezes = client.get_investor_freezes(&empty);
    assert_eq!(freezes.len(), 0);
}

#[test]
fn get_investor_freezes_oversize_batch_returns_typed_error() {
    let env = Env::default();
    let (client, _investor_a, _investor_b) = setup_batch_freeze_view_investors(&env, 1_000_000);

    let mut oversize = soroban_sdk::Vec::new(&env);
    for _ in 0..=crate::MAX_INVESTOR_READ_BATCH {
        oversize.push_back(Address::generate(&env));
    }

    let result = client.try_get_investor_freezes(&oversize);
    assert_contract_error(result, EscrowError::ContributionReadBatchTooLarge);
}
