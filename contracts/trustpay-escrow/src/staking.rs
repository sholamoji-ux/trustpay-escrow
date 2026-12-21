use soroban_sdk::{contracttype, symbol_short, token, Address, Env, Vec};

use crate::{
    add_locked_liability, assert_token_solvency, sub_locked_liability,
    transfer_in_and_verify_delta, treasury_recipient, DataKey, Project,
};

pub const UNBONDING_COOLDOWN_SECS: u64 = 7 * 24 * 60 * 60; // 7 days (604,800s)
pub const SLASH_BPS_DENOMINATOR: u32 = 10_000;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArbiterStakingConfig {
    pub stake_token: Address,
    pub min_arbiter_stake: i128,
    pub inactivity_slash_bps: u32,
    pub unbonding_period: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArbiterBond {
    pub staked_amount: i128,
    pub active_disputes_count: u32,
    pub unstake_unlock_at: u64,
    pub rulings_completed: u32,
    pub slashed_total: i128,
}

pub(crate) fn configure_arbiter_staking(
    env: &Env,
    stake_token: Address,
    min_arbiter_stake: i128,
    inactivity_slash_bps: u32,
) {
    let admin = crate::require_admin(env)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    admin.require_auth();

    assert!(
        min_arbiter_stake > 0,
        "Minimum arbiter stake must be positive"
    );
    assert!(
        inactivity_slash_bps <= SLASH_BPS_DENOMINATOR,
        "Inactivity slash bps cannot exceed 10000"
    );

    let config = ArbiterStakingConfig {
        stake_token: stake_token.clone(),
        min_arbiter_stake,
        inactivity_slash_bps,
        unbonding_period: UNBONDING_COOLDOWN_SECS,
    };
    env.storage()
        .persistent()
        .set(&DataKey::ArbiterStakingConfig, &config);

    env.events().publish(
        (symbol_short!("arbiter"), symbol_short!("cfg")),
        (stake_token, min_arbiter_stake, inactivity_slash_bps),
    );
}

pub(crate) fn get_arbiter_staking_config(env: &Env) -> Option<ArbiterStakingConfig> {
    env.storage()
        .persistent()
        .get(&DataKey::ArbiterStakingConfig)
}

pub(crate) fn get_arbiter_info(env: &Env, arbiter: &Address) -> Option<ArbiterBond> {
    env.storage()
        .persistent()
        .get(&DataKey::ArbiterBond(arbiter.clone()))
}

pub(crate) fn stake_arbiter(env: &Env, arbiter: Address, amount: i128) {
    arbiter.require_auth();
    assert!(amount > 0, "Stake amount must be positive");

    let config: ArbiterStakingConfig =
        get_arbiter_staking_config(env).expect("Arbiter staking not configured");

    let mut bond: ArbiterBond = get_arbiter_info(env, &arbiter).unwrap_or(ArbiterBond {
        staked_amount: 0,
        active_disputes_count: 0,
        unstake_unlock_at: 0,
        rulings_completed: 0,
        slashed_total: 0,
    });

    assert!(
        bond.unstake_unlock_at == 0,
        "Cannot stake while unbonding cooldown is active"
    );

    let new_staked = bond
        .staked_amount
        .checked_add(amount)
        .expect("Stake amount overflow");
    assert!(
        new_staked >= config.min_arbiter_stake,
        "Stake below minimum arbiter requirement"
    );

    transfer_in_and_verify_delta(env, &config.stake_token, &arbiter, amount);
    add_locked_liability(env, &config.stake_token, amount)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    assert_token_solvency(env, &config.stake_token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    bond.staked_amount = new_staked;
    env.storage()
        .persistent()
        .set(&DataKey::ArbiterBond(arbiter.clone()), &bond);

    add_to_approved_arbiters(env, &arbiter);

    env.events().publish(
        (symbol_short!("arbiter"), symbol_short!("staked")),
        (arbiter, amount, new_staked),
    );
}

pub(crate) fn request_unstake(env: &Env, arbiter: Address) {
    arbiter.require_auth();

    let config: ArbiterStakingConfig =
        get_arbiter_staking_config(env).expect("Arbiter staking not configured");
    let mut bond: ArbiterBond = get_arbiter_info(env, &arbiter).expect("Arbiter bond not found");

    assert!(bond.staked_amount > 0, "No staked balance to unstake");
    assert!(
        bond.active_disputes_count == 0,
        "Cannot unstake while assigned to active disputes"
    );
    assert!(bond.unstake_unlock_at == 0, "Unstake already requested");

    let unlock_at = env
        .ledger()
        .timestamp()
        .checked_add(config.unbonding_period)
        .expect("Timestamp overflow");
    bond.unstake_unlock_at = unlock_at;

    env.storage()
        .persistent()
        .set(&DataKey::ArbiterBond(arbiter.clone()), &bond);

    // Immediately deactivate from global approved pool while unbonding
    remove_from_approved_arbiters(env, &arbiter);

    env.events().publish(
        (symbol_short!("arbiter"), symbol_short!("unstake")),
        (arbiter, unlock_at),
    );
}

pub(crate) fn finalize_unstake(env: &Env, arbiter: Address) -> i128 {
    arbiter.require_auth();

    let config: ArbiterStakingConfig =
        get_arbiter_staking_config(env).expect("Arbiter staking not configured");
    let mut bond: ArbiterBond = get_arbiter_info(env, &arbiter).expect("Arbiter bond not found");

    assert!(bond.unstake_unlock_at > 0, "No unstake request pending");
    assert!(
        bond.active_disputes_count == 0,
        "Cannot unstake while assigned to active disputes"
    );
    assert!(
        env.ledger().timestamp() >= bond.unstake_unlock_at,
        "Unbonding cooldown period has not elapsed"
    );

    let withdraw_amount = bond.staked_amount;
    assert!(withdraw_amount > 0, "No staked balance to withdraw");

    bond.staked_amount = 0;
    bond.unstake_unlock_at = 0;
    env.storage()
        .persistent()
        .set(&DataKey::ArbiterBond(arbiter.clone()), &bond);

    let token_client = token::Client::new(env, &config.stake_token);
    token_client.transfer(&env.current_contract_address(), &arbiter, &withdraw_amount);
    sub_locked_liability(env, &config.stake_token, withdraw_amount)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    assert_token_solvency(env, &config.stake_token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    env.events().publish(
        (symbol_short!("arbiter"), symbol_short!("withdrawn")),
        (arbiter, withdraw_amount),
    );

    withdraw_amount
}

/// Collects deduplicated assigned project arbiters (`project.arbiter` and `project.arbiters`).
fn collect_assigned_arbiters(env: &Env, project: &Project) -> Vec<Address> {
    let mut unique: Vec<Address> = Vec::new(env);
    unique.push_back(project.arbiter.clone());
    for a in project.arbiters.iter() {
        if !contains_address(&unique, &a) {
            unique.push_back(a);
        }
    }
    unique
}

fn contains_address(list: &Vec<Address>, target: &Address) -> bool {
    for item in list.iter() {
        if item == *target {
            return true;
        }
    }
    false
}

/// Increments `active_disputes_count` for every bonded assigned arbiter when a dispute is raised.
pub(crate) fn on_dispute_raised(env: &Env, project: &Project) {
    let assigned = collect_assigned_arbiters(env, project);
    for arbiter in assigned.iter() {
        if let Some(mut bond) = get_arbiter_info(env, &arbiter) {
            if bond.staked_amount > 0 {
                bond.active_disputes_count = bond
                    .active_disputes_count
                    .checked_add(1)
                    .expect("Active disputes count overflow");
                env.storage()
                    .persistent()
                    .set(&DataKey::ArbiterBond(arbiter), &bond);
            }
        }
    }
}

/// Records that an arbiter cast a ruling vote on `project_id` so they are exempt from inactivity slashing.
pub(crate) fn record_dispute_voter(env: &Env, project_id: u64, arbiter: &Address) {
    let key = DataKey::DisputeVoters(project_id);
    let mut voters: Vec<Address> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));
    if !contains_address(&voters, arbiter) {
        voters.push_back(arbiter.clone());
        env.storage().persistent().set(&key, &voters);
    }
}

/// Releases active-dispute locks on assigned bonded arbiters and credits `rulings_completed`
/// to the arbiters who participated in resolving the dispute.
pub(crate) fn on_dispute_resolved_by_arbiters(
    env: &Env,
    project_id: u64,
    project: &Project,
    ruling_arbiters: &Vec<Address>,
) {
    let assigned = collect_assigned_arbiters(env, project);
    for arbiter in assigned.iter() {
        if let Some(mut bond) = get_arbiter_info(env, &arbiter) {
            if bond.active_disputes_count > 0 {
                bond.active_disputes_count -= 1;
            }
            if contains_address(ruling_arbiters, &arbiter) {
                bond.rulings_completed = bond
                    .rulings_completed
                    .checked_add(1)
                    .expect("Rulings completed overflow");
            }
            env.storage()
                .persistent()
                .set(&DataKey::ArbiterBond(arbiter), &bond);
        }
    }

    // Also credit global-pool arbiters who ruled even if not in project.arbiters
    for arbiter in ruling_arbiters.iter() {
        if !contains_address(&assigned, &arbiter) {
            if let Some(mut bond) = get_arbiter_info(env, &arbiter) {
                bond.rulings_completed = bond
                    .rulings_completed
                    .checked_add(1)
                    .expect("Rulings completed overflow");
                env.storage()
                    .persistent()
                    .set(&DataKey::ArbiterBond(arbiter), &bond);
            }
        }
    }

    env.storage()
        .persistent()
        .remove(&DataKey::DisputeVoters(project_id));
}

/// Executes upon 14-day inactivity timeout: releases active-dispute locks and slashes any
/// assigned bonded project arbiter who cast zero votes by `inactivity_slash_bps`.
pub(crate) fn on_dispute_timeout_slash(env: &Env, project_id: u64, project: &Project) {
    let voters: Vec<Address> = env
        .storage()
        .persistent()
        .get(&DataKey::DisputeVoters(project_id))
        .unwrap_or_else(|| Vec::new(env));

    let config_opt = get_arbiter_staking_config(env);
    let assigned = collect_assigned_arbiters(env, project);

    for arbiter in assigned.iter() {
        if let Some(mut bond) = get_arbiter_info(env, &arbiter) {
            if bond.active_disputes_count > 0 {
                bond.active_disputes_count -= 1;
            }

            let voted = contains_address(&voters, &arbiter);
            if !voted && bond.staked_amount > 0 {
                if let Some(ref config) = config_opt {
                    if config.inactivity_slash_bps > 0 {
                        let slash_amount = mul_bps(bond.staked_amount, config.inactivity_slash_bps);
                        if slash_amount > 0 {
                            bond.staked_amount = bond
                                .staked_amount
                                .checked_sub(slash_amount)
                                .expect("Slash underflow");
                            bond.slashed_total = bond
                                .slashed_total
                                .checked_add(slash_amount)
                                .expect("Slashed total overflow");

                            let treasury = treasury_recipient(env)
                                .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
                            let token_client = token::Client::new(env, &config.stake_token);
                            token_client.transfer(
                                &env.current_contract_address(),
                                &treasury,
                                &slash_amount,
                            );
                            sub_locked_liability(env, &config.stake_token, slash_amount)
                                .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
                            assert_token_solvency(env, &config.stake_token)
                                .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

                            if bond.staked_amount < config.min_arbiter_stake {
                                remove_from_approved_arbiters(env, &arbiter);
                            }

                            env.events().publish(
                                (symbol_short!("arbiter"), symbol_short!("slashed")),
                                (project_id, arbiter.clone(), slash_amount),
                            );
                        }
                    }
                }
            }

            env.storage()
                .persistent()
                .set(&DataKey::ArbiterBond(arbiter), &bond);
        }
    }

    env.storage()
        .persistent()
        .remove(&DataKey::DisputeVoters(project_id));
}

fn mul_bps(amount: i128, bps: u32) -> i128 {
    assert!(amount >= 0, "Amount cannot be negative");
    let bps_i128 = bps as i128;
    let denom = SLASH_BPS_DENOMINATOR as i128;
    let whole = (amount / denom)
        .checked_mul(bps_i128)
        .expect("Slash overflow");
    let rem = ((amount % denom)
        .checked_mul(bps_i128)
        .expect("Slash overflow"))
        / denom;
    whole.checked_add(rem).expect("Slash overflow")
}

fn add_to_approved_arbiters(env: &Env, arbiter: &Address) {
    let mut list: Vec<Address> = crate::TrustPayEscrow::get_approved_arbiters(env.clone());
    if !contains_address(&list, arbiter) {
        list.push_back(arbiter.clone());
        env.storage()
            .instance()
            .set(&DataKey::ApprovedArbiters, &list);
        crate::extend_instance_ttl(env);
    }
}

fn remove_from_approved_arbiters(env: &Env, arbiter: &Address) {
    let list: Vec<Address> = crate::TrustPayEscrow::get_approved_arbiters(env.clone());
    let mut new_list = Vec::new(env);
    for existing in list.iter() {
        if existing != *arbiter {
            new_list.push_back(existing);
        }
    }
    env.storage()
        .instance()
        .set(&DataKey::ApprovedArbiters, &new_list);
    crate::extend_instance_ttl(env);
}
