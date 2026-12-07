# Kinlock Vault Invariants

This specification documents the formal safety and conservation invariants enforced by the `kinlock-soroban-vault` contract (see also `docs/ARCHITECTURE.md` §4.6 and `contracts/kinlock/tests/properties.rs`).

## Core Vault & Registry Invariants (1–10)

1. **Conservation of Lock Value:** For every lock, `released + returned <= total`. When a lock enters any terminal state (`Completed`, `Refunded`, or `Declined`), `released + returned == total`.
2. **Tranche Integrity:** Every lock's `tranches` list is non-empty (`1..=MAX_TRANCHES`), every tranche has `amount > 0`, the sum of tranche amounts equals `lock.total`, and every tranche satisfies `unlock_at <= expires_at` with monotonic `unlock_at` timestamps.
3. **Closed Exit Paths:** Funds custodied by the contract can leave only to `lock.payout` (via `release`) or `lock.sender` (via `refund` or `decline`). Admin, attester, pause, and token allowlist actions never redirect custodied funds.
4. **Single-Release Tranches:** Each tranche at index `idx` can transition from `released == false` to `released == true` at most once, and `lock.released` always equals the sum of released tranche amounts.
5. **Release Preconditions:** `release` succeeds if and only if the lock is `Open`, `tranche.released == false`, `unlock_at <= now < expires_at`, the payee (if registered) has `PayeeStatus::Active`, and `lock.payout` authorizes the invocation.
6. **Refund Preconditions:** `refund` succeeds if and only if the lock is `Open`, `lock.sender` authorizes the invocation, and at least one condition holds: `now >= expires_at`, payee status is `Revoked`, or payee status is `Suspended` past `SUSPENSION_REFUND_GRACE_SECS`.
7. **Immutable Payout Snapshot:** `lock.payout` is snapshotted at `create_lock` time and never changes, even if the payee's payout address is updated later via `update_payout`.
8. **Liveness Under Governance Actions:** Changing admin, rotating/removing attesters, pausing `create_lock`, or removing a token from the allowlist never blocks `release`, `refund`, or `decline` on existing locks.
9. **Global Locked Accounting:** `config.total_locked` always equals the sum of `(total - released - returned)` across all `Open` locks.
10. **Atomic Failure:** Failed contract calls never mutate contract storage or token balances.

## Derivative Invariant (11)

11. **Bounded Attester Rotation Grace Authority:** Calling `rotate_attester_with_grace(old_attester, new_attester, grace_secs)` grants `old_attester` temporary attestation validity strictly bounded by `now <= grace_until` (`T_rotate + grace_secs`). Once `now > grace_until` or `remove_attester(old_attester)` is invoked, `old_attester` immediately loses all attestation authority while `new_attester` remains active.
