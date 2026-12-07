//! Storage keys and typed accessors. Source: `docs/ARCHITECTURE.md` §4.2, §4.7.
//!
//! Rules: typed keys only; no unbounded collections; no per-user lists (enumeration comes
//! from events). TTL for a lock is extended to `expires_at + TTL_GRACE_SECS` on create.
//!
//! Long-lived entries (config, attesters, tokens, payees) are extended to the network's max
//! TTL. Extensions are always capped at `max_ttl()`: behavior above it is not relied on.

use crate::constants::{APPROX_LEDGER_CLOSE_SECS, STORAGE_VERSION, TTL_REFRESH_WINDOW_SECS};
use crate::errors::Error;
use crate::types::{Config, Lock, Payee};
use soroban_sdk::{contracttype, Address, BytesN, Env};

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    /// Instance storage -> Config.
    Config,
    /// Persistent -> bool. Attester roster.
    Attester(Address),
    /// Persistent -> bool. Token allowlist; gates creation only.
    Token(Address),
    /// Persistent: payee_id -> Payee.
    Payee(BytesN<32>),
    /// Persistent: lock_id -> Lock.
    Lock(u64),
    /// Instance -> u32. Storage layout version (`constants::STORAGE_VERSION`).
    StorageVersion,
    /// Instance -> BytesN<32>. A proposed upgrade waiting out its timelock.
    PendingUpgradeHash,
    /// Instance -> u64. Ledger timestamp from which the pending upgrade may run.
    PendingUpgradeReadyAt,
    /// Persistent -> u64. Ledger timestamp until which a rotated-out attester remains accepted.
    AttesterGraceUntil(Address),
}

/// Approximate number of ledgers in `secs`, saturating at `u32::MAX`.
pub fn secs_to_ledgers(secs: u64) -> u32 {
    u32::try_from(secs / APPROX_LEDGER_CLOSE_SECS).unwrap_or(u32::MAX)
}

/// `(threshold, extend_to)` that keeps an entry near the network's max TTL.
fn max_ttl_window(env: &Env) -> (u32, u32) {
    let max = env.storage().max_ttl();
    let threshold = max.saturating_sub(secs_to_ledgers(TTL_REFRESH_WINDOW_SECS));
    (threshold, max)
}

pub fn extend_instance_ttl(env: &Env) {
    let (threshold, extend_to) = max_ttl_window(env);
    env.storage().instance().extend_ttl(threshold, extend_to);
}

fn extend_persistent_to_max(env: &Env, key: &DataKey) {
    let (threshold, extend_to) = max_ttl_window(env);
    env.storage()
        .persistent()
        .extend_ttl(key, threshold, extend_to);
}

pub fn write_storage_version(env: &Env) {
    env.storage()
        .instance()
        .set(&DataKey::StorageVersion, &STORAGE_VERSION);
}

pub fn read_storage_version(env: &Env) -> Option<u32> {
    env.storage().instance().get(&DataKey::StorageVersion)
}

/// Keeps a persistent entry alive at least until ledger time `until` (seconds).
/// Fails with `LockTtlTooLong` rather than silently capping when the network's max TTL
/// can't cover it: a lock that could be archived while holding funds must not be created.
fn extend_persistent_until(env: &Env, key: &DataKey, until: u64) -> Result<(), Error> {
    let remaining = until.saturating_sub(env.ledger().timestamp());
    let ledgers = secs_to_ledgers(remaining).saturating_add(1);
    if ledgers > env.storage().max_ttl() {
        return Err(Error::LockTtlTooLong);
    }
    env.storage().persistent().extend_ttl(key, ledgers, ledgers);
    Ok(())
}

pub fn extend_lock_ttl_until(env: &Env, lock_id: u64, until: u64) -> Result<(), Error> {
    extend_persistent_until(env, &DataKey::Lock(lock_id), until)
}

/// Release and refund read the payee, so it must live at least as long as its locks.
pub fn extend_payee_ttl_until(env: &Env, payee_id: &BytesN<32>, until: u64) -> Result<(), Error> {
    extend_persistent_until(env, &DataKey::Payee(payee_id.clone()), until)
}

/// The pending upgrade's hash and the time it becomes applicable, if one is waiting.
pub fn read_pending_upgrade(env: &Env) -> Option<(BytesN<32>, u64)> {
    let hash = env.storage().instance().get(&DataKey::PendingUpgradeHash)?;
    let ready_at = env
        .storage()
        .instance()
        .get(&DataKey::PendingUpgradeReadyAt)?;
    Some((hash, ready_at))
}

pub fn write_pending_upgrade(env: &Env, hash: &BytesN<32>, ready_at: u64) {
    env.storage()
        .instance()
        .set(&DataKey::PendingUpgradeHash, hash);
    env.storage()
        .instance()
        .set(&DataKey::PendingUpgradeReadyAt, &ready_at);
}

pub fn clear_pending_upgrade(env: &Env) {
    env.storage()
        .instance()
        .remove(&DataKey::PendingUpgradeHash);
    env.storage()
        .instance()
        .remove(&DataKey::PendingUpgradeReadyAt);
}

pub fn read_config(env: &Env) -> Result<Config, Error> {
    env.storage()
        .instance()
        .get(&DataKey::Config)
        .ok_or(Error::NotInitialized)
}

pub fn write_config(env: &Env, config: &Config) {
    env.storage().instance().set(&DataKey::Config, config);
}

pub fn is_attester(env: &Env, who: &Address) -> bool {
    env.storage()
        .persistent()
        .get(&DataKey::Attester(who.clone()))
        .unwrap_or(false)
}

pub fn read_attester_grace(env: &Env, who: &Address) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::AttesterGraceUntil(who.clone()))
}

pub fn set_attester_grace(env: &Env, who: &Address, until: u64) {
    let key = DataKey::AttesterGraceUntil(who.clone());
    env.storage().persistent().set(&key, &until);
    extend_persistent_to_max(env, &key);
}

pub fn clear_attester_grace(env: &Env, who: &Address) {
    let key = DataKey::AttesterGraceUntil(who.clone());
    if env.storage().persistent().has(&key) {
        env.storage().persistent().remove(&key);
    }
}

/// Returns true if `who` is an active roster attester or still within an active rotation grace window.
pub fn is_authorized_attester(env: &Env, who: &Address) -> bool {
    if is_attester(env, who) {
        return true;
    }
    match read_attester_grace(env, who) {
        Some(until) => env.ledger().timestamp() <= until,
        None => false,
    }
}

/// Keeps an attester's roster (or grace) entry alive while it is being used, not only when written.
pub fn extend_attester_ttl(env: &Env, who: &Address) {
    let key = DataKey::Attester(who.clone());
    if env.storage().persistent().has(&key) {
        extend_persistent_to_max(env, &key);
    }
    let grace_key = DataKey::AttesterGraceUntil(who.clone());
    if env.storage().persistent().has(&grace_key) {
        extend_persistent_to_max(env, &grace_key);
    }
}

pub fn set_attester(env: &Env, who: &Address, enabled: bool) {
    let key = DataKey::Attester(who.clone());
    if enabled {
        env.storage().persistent().set(&key, &true);
        extend_persistent_to_max(env, &key);
    } else {
        env.storage().persistent().remove(&key);
    }
}

pub fn is_token_allowed(env: &Env, token: &Address) -> bool {
    env.storage()
        .persistent()
        .get(&DataKey::Token(token.clone()))
        .unwrap_or(false)
}

pub fn set_token_allowed(env: &Env, token: &Address, allowed: bool) {
    let key = DataKey::Token(token.clone());
    if allowed {
        env.storage().persistent().set(&key, &true);
        extend_persistent_to_max(env, &key);
    } else {
        env.storage().persistent().remove(&key);
    }
}

pub fn read_payee(env: &Env, payee_id: &BytesN<32>) -> Option<Payee> {
    env.storage()
        .persistent()
        .get(&DataKey::Payee(payee_id.clone()))
}

pub fn write_payee(env: &Env, payee_id: &BytesN<32>, payee: &Payee) {
    let key = DataKey::Payee(payee_id.clone());
    env.storage().persistent().set(&key, payee);
    extend_persistent_to_max(env, &key);
}

pub fn read_lock(env: &Env, lock_id: u64) -> Option<Lock> {
    env.storage().persistent().get(&DataKey::Lock(lock_id))
}

pub fn write_lock(env: &Env, lock: &Lock) {
    env.storage()
        .persistent()
        .set(&DataKey::Lock(lock.id), lock);
}
