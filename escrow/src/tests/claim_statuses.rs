use super::{assert_contract_error, deploy, deploy_with_id, install_stellar_asset_token};
use crate::{EscrowError, LiquifactEscrowClient, MAX_INVESTOR_READ_BATCH};
use soroban_sdk::{testutils::Address as _, Address, Env, String, Vec};

fn setup_settled_escrow<'a>(
    env: &'a Env,
    investor_count: usize,
    amount: i128,
) -> (LiquifactEscrowClient<'a>, Vec<Address>) {
    env.mock_all_auths();
    let token = install_stellar_asset_token(env);
    let (_contract_id, client) = deploy_with_id(env);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);
    let target = amount * investor_count as i128;

    client.init(
        &admin,
        &String::from_str(env, "CLAIM_BATCH"),
        &sme,
        &target,
        &0i64,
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

    let mut investors = Vec::new(env);
    for _ in 0..investor_count {
        let investor = Address::generate(env);
        token.stellar.mint(&investor, &amount);
        client.fund(&investor, &amount);
        investors.push_back(investor);
    }
    client.settle();

    (client, investors)
}

#[test]
fn get_investor_claim_statuses_empty_input_returns_empty_vec() {
    let env = Env::default();
    env.mock_all_auths();
    let client = deploy(&env);

    let batch: Vec<Address> = Vec::new(&env);
    let result = client.get_investor_claim_statuses(&batch);
    assert_eq!(result.len(), 0);
}

#[test]
fn get_investor_claim_statuses_mixed_claimed_unclaimed_unknown_preserves_order() {
    let env = Env::default();
    let (client, investors) = setup_settled_escrow(&env, 2, 1_000i128);
    let claimed = investors.get(0).unwrap();
    let unclaimed = investors.get(1).unwrap();
    let stranger = Address::generate(&env);

    client.claim_investor_payout(&claimed);

    let mut batch = Vec::new(&env);
    batch.push_back(unclaimed.clone());
    batch.push_back(claimed.clone());
    batch.push_back(stranger.clone());

    let result = client.get_investor_claim_statuses(&batch);
    assert_eq!(result.len(), 3);
    assert!(!result.get(0).unwrap());
    assert!(result.get(1).unwrap());
    assert!(!result.get(2).unwrap());
}

#[test]
fn get_investor_claim_statuses_exactly_max_batch_accepted() {
    let env = Env::default();
    env.mock_all_auths();
    let client = deploy(&env);

    let mut batch = Vec::new(&env);
    for _ in 0..MAX_INVESTOR_READ_BATCH {
        batch.push_back(Address::generate(&env));
    }

    let result = client.get_investor_claim_statuses(&batch);
    assert_eq!(result.len(), MAX_INVESTOR_READ_BATCH);
    for i in 0..MAX_INVESTOR_READ_BATCH {
        assert!(!result.get(i).unwrap());
    }
}

#[test]
fn get_investor_claim_statuses_one_over_max_batch_rejected() {
    let env = Env::default();
    env.mock_all_auths();
    let client = deploy(&env);

    let mut batch = Vec::new(&env);
    for _ in 0..=MAX_INVESTOR_READ_BATCH {
        batch.push_back(Address::generate(&env));
    }

    assert_contract_error(
        client.try_get_investor_claim_statuses(&batch),
        EscrowError::ClaimStatusReadBatchTooLarge,
    );
}

#[test]
fn get_investor_claim_statuses_matches_is_investor_claimed_after_claims() {
    let env = Env::default();
    let (client, investors) = setup_settled_escrow(&env, 3, 1_000i128);
    let inv_a = investors.get(0).unwrap();
    let inv_b = investors.get(1).unwrap();
    let inv_c = investors.get(2).unwrap();
    let stranger = Address::generate(&env);

    client.claim_investor_payout(&inv_a);
    client.claim_investor_payout(&inv_c);

    let mut batch = Vec::new(&env);
    batch.push_back(inv_a.clone());
    batch.push_back(inv_b.clone());
    batch.push_back(inv_c.clone());
    batch.push_back(stranger.clone());

    let result = client.get_investor_claim_statuses(&batch);
    assert_eq!(result.len(), 4);
    for i in 0..batch.len() {
        let investor = batch.get(i).unwrap();
        assert_eq!(result.get(i).unwrap(), client.is_investor_claimed(&investor));
    }
    assert!(result.get(0).unwrap());
    assert!(!result.get(1).unwrap());
    assert!(result.get(2).unwrap());
    assert!(!result.get(3).unwrap());
}
