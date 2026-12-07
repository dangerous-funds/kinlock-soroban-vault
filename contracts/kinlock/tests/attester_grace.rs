//! Integration tests for bounded-grace attester rotation (`rotate_attester_with_grace`).

use kinlock::errors::Error;
use kinlock::types::{Category, PayeeStatus};
use kinlock::{Kinlock, KinlockClient};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, BytesN, Env};

const T0: u64 = 1_000_000;
const NETWORK_MAX_ENTRY_TTL: u32 = 3_110_400;

fn setup() -> (Env, KinlockClient<'static>, Address) {
    let env = Env::default();
    env.ledger().set_timestamp(T0);
    env.ledger().set_max_entry_ttl(NETWORK_MAX_ENTRY_TTL);
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(Kinlock, (admin.clone(),));
    let client = KinlockClient::new(&env, &contract_id);
    (env, client, admin)
}

#[test]
fn rotate_attester_with_grace_allows_old_until_deadline_then_revokes() {
    let (env, client, _admin) = setup();
    let old_attester = Address::generate(&env);
    let new_attester = Address::generate(&env);

    client.add_attester(&old_attester);
    let grace_until = client.rotate_attester_with_grace(&old_attester, &new_attester, &3_600);
    assert_eq!(grace_until, T0 + 3_600);
    assert_eq!(client.get_attester_grace_until(&old_attester), Some(T0 + 3_600));
    assert_eq!(client.get_attester_grace_until(&new_attester), None);

    // At T0 + 1800 (inside grace window), both old and new attesters can register payees.
    env.ledger().set_timestamp(T0 + 1_800);
    let payee_by_old = BytesN::from_array(&env, &[11u8; 32]);
    let payout_1 = Address::generate(&env);
    let meta_1 = BytesN::from_array(&env, &[21u8; 32]);
    client.register_payee(
        &old_attester,
        &payee_by_old,
        &payout_1,
        &Category::School,
        &meta_1,
    );

    let payee_by_new = BytesN::from_array(&env, &[12u8; 32]);
    let payout_2 = Address::generate(&env);
    let meta_2 = BytesN::from_array(&env, &[22u8; 32]);
    client.register_payee(
        &new_attester,
        &payee_by_new,
        &payout_2,
        &Category::Rent,
        &meta_2,
    );

    // At exact boundary T0 + 3600, old_attester can still update its own payee payout.
    env.ledger().set_timestamp(T0 + 3_600);
    let updated_payout = Address::generate(&env);
    client.update_payout(&old_attester, &payee_by_old, &updated_payout);
    assert_eq!(client.get_payee(&payee_by_old).payout, updated_payout);

    // Past T0 + 3600, old_attester is rejected while new_attester remains active.
    env.ledger().set_timestamp(T0 + 3_601);
    let payee_after = BytesN::from_array(&env, &[13u8; 32]);
    let payout_3 = Address::generate(&env);
    let meta_3 = BytesN::from_array(&env, &[23u8; 32]);
    assert_eq!(
        client.try_register_payee(
            &old_attester,
            &payee_after,
            &payout_3,
            &Category::School,
            &meta_3,
        ),
        Err(Ok(Error::NotAttester))
    );
    assert_eq!(
        client.try_set_status(&old_attester, &payee_by_old, &PayeeStatus::Suspended),
        Err(Ok(Error::NotVouchingAttester))
    );

    client.register_payee(
        &new_attester,
        &payee_after,
        &payout_3,
        &Category::School,
        &meta_3,
    );
    assert_eq!(client.get_payee(&payee_after).attester, new_attester);
}

#[test]
fn remove_attester_revokes_active_grace_immediately() {
    let (env, client, _admin) = setup();
    let old_attester = Address::generate(&env);
    let new_attester = Address::generate(&env);

    client.add_attester(&old_attester);
    client.rotate_attester_with_grace(&old_attester, &new_attester, &3_600);
    client.remove_attester(&old_attester);
    assert_eq!(client.get_attester_grace_until(&old_attester), None);

    let payee_id = BytesN::from_array(&env, &[44u8; 32]);
    let payout = Address::generate(&env);
    let meta = BytesN::from_array(&env, &[45u8; 32]);
    assert_eq!(
        client.try_register_payee(&old_attester, &payee_id, &payout, &Category::Rent, &meta),
        Err(Ok(Error::NotAttester))
    );
}

#[test]
fn rotate_unknown_attester_fails() {
    let (env, client, _admin) = setup();
    let unknown = Address::generate(&env);
    let next = Address::generate(&env);

    assert_eq!(
        client.try_rotate_attester_with_grace(&unknown, &next, &600),
        Err(Ok(Error::NotAttester))
    );
}
