//! Recurring retainer escrows: a client locks `rate_per_epoch * initial_epochs` up front,
//! the freelancer claims elapsed epochs, the client can top up future epochs, and
//! termination settles earned (pro-rata) vs unearned balances with no stranded dust.
//!
//! A retainer is stored as a regular `Project` (empty milestone list) so that
//! `raise_dispute` and the dispute flows freeze it with no extra wiring, plus a
//! `RetainerSchedule` under `DataKey::Retainer(project_id)`.
use soroban_sdk::{contracttype, symbol_short, token, Address, Env, Vec};

use crate::{
    add_locked_liability, assert_token_solvency, sub_locked_liability, DataKey, Project,
    ProjectState,
};

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetainerSchedule {
    pub rate_per_epoch: i128,
    pub epoch_duration_secs: u64,
    pub started_at: u64,
    pub funded_epochs: u32,
    pub claimed_epochs: u32,
}

fn load(env: &Env, project_id: u64) -> (Project, RetainerSchedule) {
    let project: Project = env
        .storage()
        .persistent()
        .get(&DataKey::Project(project_id))
        .expect("Project not found");
    let schedule: RetainerSchedule = env
        .storage()
        .persistent()
        .get(&DataKey::Retainer(project_id))
        .expect("Not a retainer project");
    (project, schedule)
}

fn save(env: &Env, project_id: u64, project: &Project, schedule: &RetainerSchedule) {
    env.storage()
        .persistent()
        .set(&DataKey::Project(project_id), project);
    env.storage()
        .persistent()
        .set(&DataKey::Retainer(project_id), schedule);
}

pub(crate) fn get_retainer(env: &Env, project_id: u64) -> Option<RetainerSchedule> {
    env.storage()
        .persistent()
        .get(&DataKey::Retainer(project_id))
}

pub(crate) fn create_retainer(
    env: &Env,
    client: Address,
    freelancer: Address,
    arbiter: Address,
    token: Address,
    rate_per_epoch: i128,
    epoch_duration_secs: u64,
    initial_epochs: u32,
) -> u64 {
    client.require_auth();
    assert!(rate_per_epoch > 0, "Rate per epoch must be positive");
    assert!(epoch_duration_secs > 0, "Epoch duration must be positive");
    assert!(initial_epochs > 0, "Initial epochs must be positive");

    let total_amount = rate_per_epoch
        .checked_mul(initial_epochs as i128)
        .expect("Total amount overflow");

    let token_client = token::Client::new(env, &token);
    token_client.transfer(&client, &env.current_contract_address(), &total_amount);
    add_locked_liability(env, &token, total_amount)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    assert_token_solvency(env, &token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    let mut arbiters = Vec::new(env);
    arbiters.push_back(arbiter.clone());

    let project = Project {
        client: client.clone(),
        freelancer: Some(freelancer),
        arbiter,
        token,
        total_amount,
        remaining_amount: total_amount,
        milestones: Vec::new(env),
        state: ProjectState::Active,
        yield_enabled: false,
        principal_liquid: total_amount,
        principal_blend: 0,
        accrued_yield: 0,
        arbiters,
        arbiter_threshold: 1,
        dispute_raised_at: 0,
        use_global_arbiter_pool: false,
        sequential_milestones: false,
        deadline: None,
        recipients: None,
        blend_invested: false,
    };
    let schedule = RetainerSchedule {
        rate_per_epoch,
        epoch_duration_secs,
        started_at: env.ledger().timestamp(),
        funded_epochs: initial_epochs,
        claimed_epochs: 0,
    };

    let project_id = crate::next_project_id(env)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    crate::extend_instance_ttl(env);
    save(env, project_id, &project, &schedule);

    env.events().publish(
        (symbol_short!("retainer"), symbol_short!("created")),
        (project_id, client, total_amount),
    );
    project_id
}

pub(crate) fn fund_retainer_epochs(env: &Env, project_id: u64, additional_epochs: u32) {
    let (mut project, mut schedule) = load(env, project_id);
    project.client.require_auth();
    assert!(
        project.state == ProjectState::Active,
        "Project is not active"
    );
    assert!(additional_epochs > 0, "Additional epochs must be positive");

    let extra = schedule
        .rate_per_epoch
        .checked_mul(additional_epochs as i128)
        .expect("Top-up overflow");
    let token_client = token::Client::new(env, &project.token);
    token_client.transfer(&project.client, &env.current_contract_address(), &extra);
    add_locked_liability(env, &project.token, extra)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));
    assert_token_solvency(env, &project.token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    project.total_amount = project
        .total_amount
        .checked_add(extra)
        .expect("Total overflow");
    project.remaining_amount = project
        .remaining_amount
        .checked_add(extra)
        .expect("Remaining overflow");
    project.principal_liquid = project
        .principal_liquid
        .checked_add(extra)
        .expect("Principal overflow");
    schedule.funded_epochs = schedule
        .funded_epochs
        .checked_add(additional_epochs)
        .expect("Epoch count overflow");
    save(env, project_id, &project, &schedule);

    env.events().publish(
        (symbol_short!("retainer"), symbol_short!("funded")),
        (project_id, additional_epochs, extra),
    );
}

/// Pays the freelancer for every fully elapsed, funded and not yet claimed epoch.
/// Frozen while the project is disputed.
pub(crate) fn claim_retainer_epoch(env: &Env, project_id: u64) -> i128 {
    let (mut project, mut schedule) = load(env, project_id);
    assert!(
        project.state == ProjectState::Active,
        "Project is not active"
    );
    let freelancer = project
        .freelancer
        .clone()
        .expect("Freelancer not assigned yet");
    freelancer.require_auth();

    let elapsed =
        env.ledger().timestamp().saturating_sub(schedule.started_at) / schedule.epoch_duration_secs;
    let unlocked: u32 = if elapsed > schedule.funded_epochs as u64 {
        schedule.funded_epochs
    } else {
        elapsed as u32
    };
    assert!(
        unlocked > schedule.claimed_epochs,
        "No epochs available to claim"
    );
    let claimable = unlocked - schedule.claimed_epochs;
    let payout = schedule
        .rate_per_epoch
        .checked_mul(claimable as i128)
        .expect("Payout overflow");

    schedule.claimed_epochs = unlocked;
    project.remaining_amount = project
        .remaining_amount
        .checked_sub(payout)
        .expect("Underflow");
    save(env, project_id, &project, &schedule);
    sub_locked_liability(env, &project.token, payout)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    let token_client = token::Client::new(env, &project.token);
    token_client.transfer(&env.current_contract_address(), &freelancer, &payout);
    assert_token_solvency(env, &project.token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    env.events().publish(
        (symbol_short!("retainer"), symbol_short!("claimed")),
        (project_id, claimable, payout),
    );
    payout
}

/// Ends the retainer: the freelancer receives the earned, unclaimed pro-rata amount and the
/// client is refunded the rest, so `earned + refund == remaining_amount` exactly.
pub(crate) fn terminate_retainer(env: &Env, project_id: u64) -> (i128, i128) {
    let (mut project, mut schedule) = load(env, project_id);
    project.client.require_auth();
    assert!(
        project.state == ProjectState::Active,
        "Project is not active"
    );
    let freelancer = project
        .freelancer
        .clone()
        .expect("Freelancer not assigned yet");

    let funded_secs = (schedule.funded_epochs as u64)
        .checked_mul(schedule.epoch_duration_secs)
        .expect("Duration overflow");
    let elapsed_secs = env
        .ledger()
        .timestamp()
        .saturating_sub(schedule.started_at)
        .min(funded_secs);
    let earned_total = schedule
        .rate_per_epoch
        .checked_mul(elapsed_secs as i128)
        .expect("Earned overflow")
        / (schedule.epoch_duration_secs as i128);
    let already_paid = schedule
        .rate_per_epoch
        .checked_mul(schedule.claimed_epochs as i128)
        .expect("Paid overflow");
    let mut to_freelancer = earned_total.checked_sub(already_paid).expect("Underflow");
    if to_freelancer > project.remaining_amount {
        to_freelancer = project.remaining_amount;
    }
    let to_client = project
        .remaining_amount
        .checked_sub(to_freelancer)
        .expect("Underflow");

    let settled = project.remaining_amount;
    project.remaining_amount = 0;
    project.state = ProjectState::Completed;
    schedule.claimed_epochs = schedule.funded_epochs;
    save(env, project_id, &project, &schedule);
    sub_locked_liability(env, &project.token, settled)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    let token_client = token::Client::new(env, &project.token);
    if to_freelancer > 0 {
        token_client.transfer(&env.current_contract_address(), &freelancer, &to_freelancer);
    }
    if to_client > 0 {
        token_client.transfer(&env.current_contract_address(), &project.client, &to_client);
    }
    assert_token_solvency(env, &project.token)
        .unwrap_or_else(|error| soroban_sdk::panic_with_error!(env, error));

    env.events().publish(
        (symbol_short!("retainer"), symbol_short!("ended")),
        (project_id, to_freelancer, to_client),
    );
    (to_freelancer, to_client)
}
