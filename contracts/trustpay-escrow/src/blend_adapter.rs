//! Cross-contract adapter for optional Soroban lending pools (Issue #404).
//!
//! A pool is configured per token by the admin through `set_blend_pool`.
//! When a pool is registered, the escrow supplies its `principal_blend` share
//! and withdraws principal on demand to cover milestone and refund payouts.
//! Any amount returned above the requested principal is realized yield.
use soroban_sdk::{
    contractclient, symbol_short, vec, Address, Env, IntoVal, Symbol, Val,
};

use crate::{DataKey, EscrowError};

/// Minimal pool interface supported by the adapter. Calls are made dynamically
/// so pools that expose `supply`, `supply_collateral`, or `submit` all work.
#[contractclient(name = "BlendPoolClientClient")]
pub trait BlendPoolClient {
    fn supply(env: Env, asset: Address, from: Address, amount: i128);
    fn supply_collateral(env: Env, asset: Address, from: Address, amount: i128);
    fn submit(env: Env, asset: Address, from: Address, amount: i128);
    fn withdraw(env: Env, asset: Address, to: Address, amount: i128) -> i128;
}

pub(crate) fn set_blend_pool(
    env: &Env,
    token: Address,
    pool: Address,
) -> Result<(), EscrowError> {
    crate::require_admin(env)?.require_auth();
    env.storage()
        .instance()
        .set(&DataKey::BlendPool(token.clone()), &pool);
    crate::extend_instance_ttl(env);
    env.events()
        .publish((symbol_short!("blend"), symbol_short!("pool")), (token, pool));
    Ok(())
}

pub(crate) fn get_blend_pool(env: &Env, token: &Address) -> Option<Address> {
    env.storage()
        .instance()
        .get(&DataKey::BlendPool(token.clone()))
}

fn try_pool_call(env: &Env, pool: &Address, name: &str, args: soroban_sdk::Vec<Val>) -> bool {
    let func = Symbol::new(env, name);
    env.try_invoke_contract::<Val, soroban_sdk::Error>(pool, &func, args)
        .is_ok()
}

/// Supplies `amount` of `asset` from the escrow to the configured pool.
/// Returns `true` when the pool accepted the call, `false` when it failed.
pub(crate) fn supply(
    env: &Env,
    asset: &Address,
    pool: &Address,
    from: &Address,
    amount: i128,
) -> bool {
    if amount <= 0 {
        return true;
    }
    // Tie the escrow contract account to the root invocation so the pool can pull
    // the supplied principal through the token contract.
    from.require_auth();
    for name in ["supply", "supply_collateral", "submit"] {
        let args = vec![
            env,
            asset.clone().into_val(env),
            from.clone().into_val(env),
            amount.into_val(env),
        ];
        if try_pool_call(env, pool, name, args) {
            return true;
        }
        let alt_args = vec![
            env,
            from.clone().into_val(env),
            asset.clone().into_val(env),
            amount.into_val(env),
        ];
        if try_pool_call(env, pool, name, alt_args) {
            return true;
        }
    }
    false
}

/// Withdraws up to `amount` from the pool to `to` and returns the actual token
/// amount received by `to`, measured from the token balance delta.
/// Returns `None` when the pool call failed or transferred nothing.
pub(crate) fn withdraw(
    env: &Env,
    asset: &Address,
    pool: &Address,
    to: &Address,
    amount: i128,
) -> Option<i128> {
    if amount <= 0 {
        return Some(0);
    }
    let token_client = soroban_sdk::token::Client::new(env, asset);
    let before = token_client.balance(to);
    let args = vec![
        env,
        asset.clone().into_val(env),
        to.clone().into_val(env),
        amount.into_val(env),
    ];
    let mut called = try_pool_call(env, pool, "withdraw", args);
    if !called {
        let alt_args = vec![
            env,
            to.clone().into_val(env),
            asset.clone().into_val(env),
            amount.into_val(env),
        ];
        called = try_pool_call(env, pool, "withdraw", alt_args);
    }
    let after = token_client.balance(to);
    let received = after.checked_sub(before).unwrap_or(0);
    if called && received > 0 {
        Some(received)
    } else if called && amount == 0 {
        Some(0)
    } else {
        None
    }
}
