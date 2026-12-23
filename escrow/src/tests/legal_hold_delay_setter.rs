//! Tests for the admin-only `set_legal_hold_clear_delay` setter and the
//! `LegalHoldClearDelayUpdated` event.

use crate::tests::{assert_contract_error, setup};
use crate::{
    DataKey, EscrowError, LegalHoldClearDelayUpdated, MAX_LEGAL_HOLD_CLEAR_DELAY_SECS,
};
use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, Event, IntoVal, Vec as SorobanVec,
};

fn init_escrow(
    env: &Env,
    client: &crate::LiquifactEscrowClient<'_>,
    admin: &Address,
    sme: &Address,
    delay: Option<u64>,
) {
    let token = Address::generate(env);
    let treasury = Address::generate(env);
    client.init(
        admin,
        &soroban_sdk::String::from_str(env, "LHDELAY"),
        sme,
        &100_000_000i128,
        &800i64,
        &0u64,
        &token,
        &None,
        &treasury,
        &None,
        &None,
        &None,
        &None,
        &delay,
        &None,
        &None,
        &None,
        &None::<i64>,
    );
}

fn last_events(env: &Env) -> std::vec::Vec<soroban_sdk::xdr::ContractEvent> {
    env.events().all().events().iter().cloned().collect()
}

fn delay_updated(
    env: &Env,
    client: &crate::LiquifactEscrowClient<'_>,
    old_delay: u64,
    new_delay: u64,
) -> soroban_sdk::xdr::ContractEvent {
    LegalHoldClearDelayUpdated {
        name: symbol_short!("lh_delay"),
        invoice_id: client.get_escrow().invoice_id,
        old_delay,
        new_delay,
    }
    .to_xdr(env, &client.address)
}

fn advance_time(env: &Env, secs: u64) {
    let mut info = env.ledger().get();
    info.timestamp += secs;
    env.ledger().set(info);
}

#[test]
fn admin_can_set_change_and_zero_delay() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, None);
    assert_eq!(client.get_legal_hold_clear_delay(), 0);

    client.set_legal_hold_clear_delay(&3_600u64);
    assert_eq!(client.get_legal_hold_clear_delay(), 3_600);
    env.as_contract(&client.address, || {
        assert!(env
            .storage()
            .instance()
            .has(&DataKey::LegalHoldClearDelay));
    });

    client.set_legal_hold_clear_delay(&7_200u64);
    assert_eq!(client.get_legal_hold_clear_delay(), 7_200);

    client.set_legal_hold_clear_delay(&0u64);
    assert_eq!(client.get_legal_hold_clear_delay(), 0);
    env.as_contract(&client.address, || {
        assert!(!env
            .storage()
            .instance()
            .has(&DataKey::LegalHoldClearDelay));
    });
}

#[test]
fn admin_can_set_delay_at_max_bound() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, None);

    client.set_legal_hold_clear_delay(&MAX_LEGAL_HOLD_CLEAR_DELAY_SECS);
    assert_eq!(
        client.get_legal_hold_clear_delay(),
        MAX_LEGAL_HOLD_CLEAR_DELAY_SECS
    );
}

#[test]
fn non_admin_cannot_set_legal_hold_clear_delay() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, None);
    let non_admin = Address::generate(&env);

    env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &non_admin,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &client.address,
            fn_name: "set_legal_hold_clear_delay",
            args: SorobanVec::from_array(&env, [3_600u64.into_val(&env)]),
            sub_invokes: &[],
        },
    }]);

    let result = client.try_set_legal_hold_clear_delay(&3_600u64);
    assert!(result.is_err());
    assert_eq!(client.get_legal_hold_clear_delay(), 0);
}

#[test]
fn set_legal_hold_clear_delay_rejects_above_bound() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, None);

    assert_contract_error(
        client.try_set_legal_hold_clear_delay(&(MAX_LEGAL_HOLD_CLEAR_DELAY_SECS + 1)),
        EscrowError::LegalHoldClearDelayOutOfRange,
    );
    assert_contract_error(
        client.try_set_legal_hold_clear_delay(&u64::MAX),
        EscrowError::LegalHoldClearDelayOutOfRange,
    );
    assert_eq!(client.get_legal_hold_clear_delay(), 0);
}

#[test]
fn set_legal_hold_clear_delay_rejects_while_clear_pending() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, Some(100u64));

    client.set_legal_hold(&true);
    client.request_clear_legal_hold();
    assert!(client.get_legal_hold_clearable_at().is_some());

    assert_contract_error(
        client.try_set_legal_hold_clear_delay(&500u64),
        EscrowError::LegalHoldClearPending,
    );
    assert_eq!(client.get_legal_hold_clear_delay(), 100);
    assert!(client.get_legal_hold_clearable_at().is_some());
}

#[test]
fn set_legal_hold_clear_delay_emits_event_with_old_and_new() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, None);

    client.set_legal_hold_clear_delay(&600u64);
    assert!(last_events(&env).contains(&delay_updated(&env, &client, 0, 600)));

    client.set_legal_hold_clear_delay(&1_800u64);
    assert!(last_events(&env).contains(&delay_updated(&env, &client, 600, 1_800)));

    client.set_legal_hold_clear_delay(&0u64);
    assert!(last_events(&env).contains(&delay_updated(&env, &client, 1_800, 0)));
}

#[test]
fn set_legal_hold_clear_delay_no_op_emits_no_event() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, Some(600u64));

    client.set_legal_hold_clear_delay(&600u64);
    let events = last_events(&env);
    assert!(
        !events.contains(&delay_updated(&env, &client, 600, 600)),
        "no LegalHoldClearDelayUpdated event should be emitted on no-op"
    );

    client.set_legal_hold_clear_delay(&0u64);
    client.set_legal_hold_clear_delay(&0u64);
    let events = last_events(&env);
    assert!(
        !events.contains(&delay_updated(&env, &client, 0, 0)),
        "no LegalHoldClearDelayUpdated event should be emitted for zero no-op"
    );
}

#[test]
fn clear_after_delay_honours_updated_delay() {
    let env = Env::default();
    let (client, admin, sme) = setup(&env);
    init_escrow(&env, &client, &admin, &sme, Some(100u64));

    client.set_legal_hold_clear_delay(&500u64);
    assert_eq!(client.get_legal_hold_clear_delay(), 500);

    client.set_legal_hold(&true);
    let now = env.ledger().timestamp();
    client.request_clear_legal_hold();
    assert_eq!(client.get_legal_hold_clearable_at(), Some(now + 500));

    advance_time(&env, 499);
    assert_contract_error(
        client.try_clear_legal_hold_after_delay(),
        EscrowError::LegalHoldClearNotReady,
    );
    assert!(client.get_legal_hold());

    advance_time(&env, 1);
    client.clear_legal_hold_after_delay();
    assert!(!client.get_legal_hold());
}
