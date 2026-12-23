use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    token::StellarAssetClient,
    vec, Address, Env, String, Vec,
};

use crate::{EscrowError, LiquifactEscrow, LiquifactEscrowClient, MAX_INVESTOR_READ_BATCH};

fn setup_env() -> Env {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| {
        l.timestamp = 1_000;
        l.sequence_number = 100;
    });
    env
}

fn setup_open_escrow(env: &Env, target: i128) -> (LiquifactEscrowClient<'_>, Address) {
    let id = env.register(LiquifactEscrow, ());
    let client = LiquifactEscrowClient::new(env, &id);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);
    let token_admin = Address::generate(env);
    let sac = env.register_stellar_asset_contract_v2(token_admin.clone());
    let token_id = sac.address();

    client.init(
        &admin,
        &String::from_str(env, "INV-CLAIM-STATUS"),
        &sme,
        &target,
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
        &None,
    );

    (client, token_id)
}

fn mint_and_fund(env: &Env, client: &LiquifactEscrowClient<'_>, token_id: &Address, investor: &Address, amount: i128) {
    let sac = StellarAssetClient::new(env, token_id);
    sac.mint(investor, &amount);
    client.fund(investor, &amount);
}

#[test]
fn test_get_investor_claim_statuses_empty_input_returns_empty_vec() {
    let env = setup_env();
    let (client, _token_id) = setup_open_escrow(&env, 10_000);

    let result = client.get_investor_claim_statuses(&Vec::new(&env));
    assert_eq!(result.len(), 0);
}

#[test]
fn test_get_investor_claim_statuses_preserves_order_and_mixed_values() {
    let env = setup_env();
    let (client, token_id) = setup_open_escrow(&env, 10_000);

    let claimed = Address::generate(&env);
    let unclaimed = Address::generate(&env);
    let unknown = Address::generate(&env);

    mint_and_fund(&env, &client, &token_id, &claimed, 3_000);
    mint_and_fund(&env, &client, &token_id, &unclaimed, 3_000);

    // Fund remaining to reach target (status becomes funded) then settle.
    let filler = Address::generate(&env);
    mint_and_fund(&env, &client, &token_id, &filler, 4_000);
    assert_eq!(client.get_escrow().status, 1);
    client.settle();

    // Claim only the first investor.
    client.claim_investor_payout(&claimed);

    let input = vec![&env, claimed.clone(), unknown.clone(), unclaimed.clone(), claimed.clone()];
    let statuses = client.get_investor_claim_statuses(&input);

    assert_eq!(statuses.len(), 4);
    assert_eq!(statuses.get(0).unwrap(), true);
    assert_eq!(statuses.get(1).unwrap(), false); // unknown address
    assert_eq!(statuses.get(2).unwrap(), false); // funded but not claimed
    assert_eq!(statuses.get(3).unwrap(), true);  // duplicate preserves order
}

#[test]
fn test_get_investor_claim_statuses_matches_is_investor_claimed_after_real_claims() {
    let env = setup_env();
    let (client, token_id) = setup_open_escrow(&env, 10_000);

    let a = Address::generate(&env);
    let b = Address::generate(&env);
    let c = Address::generate(&env); // unknown
    mint_and_fund(&env, &client, &token_id, &a, 4_000);
    mint_and_fund(&env, &client, &token_id, &b, 6_000);
    client.settle();

    // Claim b only.
    client.claim_investor_payout(&b);

    let investors = vec![&env, a.clone(), b.clone(), c.clone()];
    let statuses = client.get_investor_claim_statuses(&investors);
    for i in 0..investors.len() {
        let addr = investors.get(i).unwrap();
        let expected = client.is_investor_claimed(&addr);
        assert_eq!(statuses.get(i).unwrap(), expected, "mismatch at index {i}");
    }
}

#[test]
fn test_get_investor_claim_statuses_accepts_max_batch_size() {
    let env = setup_env();
    let (client, _token_id) = setup_open_escrow(&env, 10_000);

    let mut investors: Vec<Address> = Vec::new(&env);
    for _ in 0..MAX_INVESTOR_READ_BATCH {
        investors.push_back(Address::generate(&env));
    }

    let statuses = client.get_investor_claim_statuses(&investors);
    assert_eq!(statuses.len(), MAX_INVESTOR_READ_BATCH);
    for i in 0..statuses.len() {
        assert_eq!(statuses.get(i).unwrap(), false);
    }
}

#[test]
fn test_get_investor_claim_statuses_rejects_batch_too_large() {
    let env = setup_env();
    let (client, _token_id) = setup_open_escrow(&env, 10_000);

    let mut investors: Vec<Address> = Vec::new(&env);
    for _ in 0..(MAX_INVESTOR_READ_BATCH + 1) {
        investors.push_back(Address::generate(&env));
    }

    let result = client.try_get_investor_claim_statuses(&investors);
    assert_eq!(result, Err(Ok(EscrowError::ClaimStatusReadBatchTooLarge)));
}
