use super::{assert_contract_error, deploy_with_id, install_stellar_asset_token};
use crate::{EscrowError, LiquifactEscrowClient};
use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Events, Ledger as _},
    Address, Env, Event, String, Symbol, Vec as SorobanVec,
};

fn settled_escrow<'a>(
    env: &'a Env,
    contributions: &[(i128, u64)],
) -> (
    LiquifactEscrowClient<'a>,
    super::StellarTestToken<'a>,
    Address,
    std::vec::Vec<Address>,
) {
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);

    let token = install_stellar_asset_token(env);
    let (contract_id, client) = deploy_with_id(env);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);
    let target = contributions.iter().map(|(amount, _)| amount).sum();

    client.init(
        &admin,
        &String::from_str(env, "PAYBATCH"),
        &sme,
        &target,
        &400i64,
        &0u64,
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

    let mut investors = std::vec::Vec::new();
    let mut yield_total = 0i128;
    for (amount, lock_secs) in contributions {
        let investor = Address::generate(env);
        token.stellar.mint(&investor, amount);
        if *lock_secs == 0 {
            client.fund(&investor, amount);
        } else {
            client.fund_with_commitment(&investor, amount, lock_secs);
        }
        yield_total += *amount * 400 / 10_000;
        investors.push(investor);
    }

    token.stellar.mint(&contract_id, &yield_total);
    client.settle();

    (client, token, contract_id, investors)
}

/// Number of `InvestorPayoutClaimed` events emitted by the **last** contract invocation
/// for the given investors (soroban-sdk test events only cover the last invocation).
fn claim_event_count(
    env: &Env,
    client: &LiquifactEscrowClient<'_>,
    invoice_id: &Symbol,
    investors: &[Address],
) -> u32 {
    let events = env.events().all();
    investors
        .iter()
        .map(|investor| {
            let expected = crate::InvestorPayoutClaimed {
                name: symbol_short!("inv_claim"),
                investor: investor.clone(),
                invoice_id: invoice_id.clone(),
            }
            .to_xdr(env, &client.address);
            events.events().iter().filter(|e| **e == expected).count() as u32
        })
        .sum()
}

#[test]
fn push_pays_each_investor_and_is_idempotent() {
    let env = Env::default();
    let (client, token, _contract_id, investors) =
        settled_escrow(&env, &[(1_000, 0), (2_000, 0), (3_000, 0)]);
    let mut expected_total = 0i128;
    for investor in &investors {
        expected_total += client.compute_investor_payout(investor);
    }
    let batch = SorobanVec::from_array(
        &env,
        [
            investors[0].clone(),
            investors[1].clone(),
            investors[2].clone(),
        ],
    );

    let invoice_id = client.get_escrow().invoice_id;
    env.mock_auths(&[]);
    assert_eq!(client.push_investor_payouts(&batch), (3, expected_total));
    assert_eq!(claim_event_count(&env, &client, &invoice_id, &investors), 3);
    for investor in &investors {
        assert!(client.is_investor_claimed(investor));
        assert_eq!(
            token.token.balance(investor),
            client.compute_investor_payout(investor)
        );
    }

    // A second push is a no-op: nothing paid and no new claim events.
    assert_eq!(client.push_investor_payouts(&batch), (0, 0));
    assert_eq!(claim_event_count(&env, &client, &invoice_id, &investors), 0);
}

#[test]
fn push_skips_unexpired_commitment_then_pays_after_expiry() {
    let env = Env::default();
    let (client, token, _contract_id, investors) = settled_escrow(&env, &[(1_000, 100)]);
    let batch = SorobanVec::from_array(&env, [investors[0].clone()]);

    env.ledger().set_timestamp(1_099);
    assert_eq!(client.push_investor_payouts(&batch), (0, 0));
    assert_eq!(token.token.balance(&investors[0]), 0);
    assert!(!client.is_investor_claimed(&investors[0]));

    env.ledger().set_timestamp(1_100);
    let expected = client.compute_investor_payout(&investors[0]);
    assert_eq!(client.push_investor_payouts(&batch), (1, expected));
    assert_eq!(token.token.balance(&investors[0]), expected);
}

#[test]
fn push_rejects_duplicates_and_global_claim_gates() {
    let env = Env::default();
    let (client, _token, _contract_id, investors) =
        settled_escrow(&env, &[(1_000, 0)]);
    let duplicate_batch =
        SorobanVec::from_array(&env, [investors[0].clone(), investors[0].clone()]);
    assert_contract_error(
        client.try_push_investor_payouts(&duplicate_batch),
        EscrowError::ClaimPushBatchDuplicate,
    );

    let batch = SorobanVec::from_array(&env, [investors[0].clone()]);
    client.set_paused(
        &true,
        &crate::PauseScope::Claims,
        &crate::PauseReason::Incident,
    );
    assert_contract_error(
        client.try_push_investor_payouts(&batch),
        EscrowError::PausedBlocksInvestorClaims,
    );
    client.set_paused(
        &false,
        &crate::PauseScope::Claims,
        &crate::PauseReason::Incident,
    );

    client.set_legal_hold(&true);
    assert_contract_error(
        client.try_push_investor_payouts(&batch),
        EscrowError::LegalHoldBlocksInvestorClaims,
    );
}

#[test]
fn push_requires_settled_escrow() {
    let env = Env::default();
    env.mock_all_auths();
    let token = install_stellar_asset_token(&env);
    let (_contract_id, client) = deploy_with_id(&env);
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let investor = Address::generate(&env);
    let treasury = Address::generate(&env);
    client.init(
        &admin,
        &String::from_str(&env, "PAYOPEN"),
        &sme,
        &1_000i128,
        &400i64,
        &0u64,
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
    let batch = SorobanVec::from_array(&env, [investor]);
    assert_contract_error(
        client.try_push_investor_payouts(&batch),
        EscrowError::InvestorClaimNotSettled,
    );
}

#[test]
fn claim_progress_tracks_single_claim_and_idempotent_repeat() {
    let env = Env::default();
    let (client, _token, _contract_id, investors) =
        settled_escrow(&env, &[(1_000, 0), (2_000, 0)]);

    // Before any claims: 0 of 2 investors claimed, distributed principal matches view.
    assert_eq!(
        client.get_claim_progress(),
        (0, 2, client.get_distributed_principal())
    );

    // Single pull claim increments claimed count to 1.
    client.claim_investor_payout(&investors[0]);
    assert_eq!(
        client.get_claim_progress(),
        (1, 2, client.get_distributed_principal())
    );

    // Idempotent second pull claim must not double-increment the counter.
    client.claim_investor_payout(&investors[0]);
    assert_eq!(
        client.get_claim_progress(),
        (1, 2, client.get_distributed_principal())
    );
}

#[test]
fn claim_progress_tracks_push_batch_and_mixed_pull_push() {
    let env = Env::default();
    let (client, _token, _contract_id, investors) =
        settled_escrow(&env, &[(1_000, 0), (2_000, 0), (3_000, 0)]);

    assert_eq!(
        client.get_claim_progress(),
        (0, 3, client.get_distributed_principal())
    );

    // First investor claims via pull path.
    client.claim_investor_payout(&investors[0]);
    assert_eq!(
        client.get_claim_progress(),
        (1, 3, client.get_distributed_principal())
    );

    // Push batch covering all 3 investors skips investors[0] and pays the remaining 2.
    let batch = SorobanVec::from_array(
        &env,
        [
            investors[0].clone(),
            investors[1].clone(),
            investors[2].clone(),
        ],
    );
    let (paid_count, _total_paid) = client.push_investor_payouts(&batch);
    assert_eq!(paid_count, 2);
    assert_eq!(
        client.get_claim_progress(),
        (3, 3, client.get_distributed_principal())
    );

    // Repeat push batch is a no-op and must not increment the counter beyond 3.
    assert_eq!(client.push_investor_payouts(&batch), (0, 0));
    assert_eq!(
        client.get_claim_progress(),
        (3, 3, client.get_distributed_principal())
    );
}

// ── get_investor_claim_statuses tests ────────────────────────────────────────

#[test]
fn test_get_investor_claim_statuses_order_and_mix() {
    let env = Env::default();
    let (client, _token, _contract_id, investors) =
        settled_escrow(&env, &[(1_000, 0), (2_000, 0), (3_000, 0)]);

    let stranger = Address::generate(&env);

    // Initially all false
    let batch = SorobanVec::from_array(
        &env,
        [
            investors[0].clone(),
            investors[1].clone(),
            investors[2].clone(),
            stranger.clone(),
        ],
    );
    let statuses = client.get_investor_claim_statuses(&batch);
    assert_eq!(statuses.get(0).unwrap(), false);
    assert_eq!(statuses.get(1).unwrap(), false);
    assert_eq!(statuses.get(2).unwrap(), false);
    assert_eq!(statuses.get(3).unwrap(), false);

    // Investor 1 claims
    client.claim_investor_payout(&investors[1]);

    // Query in order: [investor 0, investor 1, investor 2, stranger]
    let statuses = client.get_investor_claim_statuses(&batch);
    assert_eq!(statuses.get(0).unwrap(), false);
    assert_eq!(statuses.get(1).unwrap(), true);
    assert_eq!(statuses.get(2).unwrap(), false);
    assert_eq!(statuses.get(3).unwrap(), false);

    // Query with reordered input: [investor 1, stranger, investor 0]
    let reordered = SorobanVec::from_array(
        &env,
        [
            investors[1].clone(),
            stranger.clone(),
            investors[0].clone(),
        ],
    );
    let statuses_reordered = client.get_investor_claim_statuses(&reordered);
    assert_eq!(statuses_reordered.get(0).unwrap(), true);
    assert_eq!(statuses_reordered.get(1).unwrap(), false);
    assert_eq!(statuses_reordered.get(2).unwrap(), false);
}

#[test]
fn test_get_investor_claim_statuses_limit_enforced() {
    let env = Env::default();
    let (client, _token, _contract_id, _investors) =
        settled_escrow(&env, &[(1_000, 0)]);

    // 50 addresses (MAX_INVESTOR_READ_BATCH) succeeds
    let mut batch_50 = SorobanVec::new(&env);
    for _ in 0..crate::MAX_INVESTOR_READ_BATCH {
        batch_50.push_back(Address::generate(&env));
    }
    let res = client.get_investor_claim_statuses(&batch_50);
    assert_eq!(res.len(), crate::MAX_INVESTOR_READ_BATCH);

    // 51 addresses exceeds MAX_INVESTOR_READ_BATCH and fails
    let mut batch_51 = batch_50.clone();
    batch_51.push_back(Address::generate(&env));
    let err = client.try_get_investor_claim_statuses(&batch_51);
    assert_contract_error(err, EscrowError::ClaimStatusReadBatchTooLarge);
}

