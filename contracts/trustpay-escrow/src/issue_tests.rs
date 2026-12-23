#![cfg(test)]

use super::*;
use soroban_sdk::token;
use soroban_sdk::{
    testutils::Address as _, testutils::Ledger as _, Address, Env, String, Vec,
};

// -------------------------------------------------------------------------
// Issue #405: configurable M-of-N multisig arbiter thresholds
// -------------------------------------------------------------------------

#[test]
fn test_configurable_arbiter_threshold_defaults_and_validation() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &2000);

    let mut five_arbiters = Vec::new(&env);
    for _ in 0..5 {
        five_arbiters.push_back(Address::generate(&env));
    }
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &five_arbiters,
        &token_contract,
        &amounts,
        &false,
    );
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.arbiter_threshold, 3);
    assert_eq!(project.arbiters.len(), 5);

    // Invalid explicit threshold at initialization is rejected.
    let bad_init = escrow_client.try_create_multisig_with_threshold(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &five_arbiters,
        &token_contract,
        &amounts,
        &false,
        &6,
    );
    assert_eq!(bad_init, Err(Ok(EscrowError::InvalidArbiterPanel)));

    // Existing 3-arbiter panels retain the 2-of-3 majority default.
    let mut three_arbiters = Vec::new(&env);
    for i in 0..3 {
        three_arbiters.push_back(five_arbiters.get(i).unwrap());
    }
    let p3 = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr),
        &three_arbiters,
        &token_contract,
        &amounts,
        &false,
    );
    assert_eq!(escrow_client.get_project(&p3).arbiter_threshold, 2);

    // Threshold updates validate 1 <= threshold <= arbiters.len().
    let too_low = escrow_client.try_set_arbiter_threshold(&p_id, &0);
    assert_eq!(too_low, Err(Ok(EscrowError::InvalidArbiterPanel)));
    let too_high = escrow_client.try_set_arbiter_threshold(&p_id, &6);
    assert_eq!(too_high, Err(Ok(EscrowError::InvalidArbiterPanel)));
    escrow_client.set_arbiter_threshold(&p_id, &4);
    assert_eq!(escrow_client.get_project(&p_id).arbiter_threshold, 4);

    // A panel update that makes the current threshold invalid is rejected.
    let shrink = escrow_client.try_set_project_arbiters(&p_id, &three_arbiters);
    assert_eq!(shrink, Err(Ok(EscrowError::InvalidArbiterPanel)));
}

#[test]
fn test_3_of_5_multisig_requires_three_votes_and_settles() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut arbiters = Vec::new(&env);
    for _ in 0..5 {
        arbiters.push_back(Address::generate(&env));
    }
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );
    escrow_client.raise_dispute(&client_addr, &p_id);

    let a0 = arbiters.get(0).unwrap();
    let a1 = arbiters.get(1).unwrap();
    let a2 = arbiters.get(2).unwrap();

    // Two matching votes on a 3-of-5 panel must NOT settle the dispute.
    let first = escrow_client.submit_dispute_ruling(&a0, &p_id, &300, &700, &None);
    assert!(!first);
    let second = escrow_client.submit_dispute_ruling(&a1, &p_id, &300, &700, &None);
    assert!(!second);
    assert_eq!(
        escrow_client.get_dispute_proposal(&p_id).unwrap().votes.len(),
        2
    );
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Disputed);
    assert_eq!(token_client.balance(&client_addr), 0);
    assert_eq!(token_client.balance(&freelancer_addr), 0);

    // The third matching vote reaches the 3-of-5 quorum and settles immediately.
    let third = escrow_client.submit_dispute_ruling(&a2, &p_id, &300, &700, &None);
    assert!(third);
    assert_eq!(token_client.balance(&client_addr), 300);
    assert_eq!(token_client.balance(&freelancer_addr), 700);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Completed);
    assert_eq!(token_client.balance(&contract_id), 0);
}

#[test]
fn test_resolve_multisig_signers_enforces_threshold() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut arbiters = Vec::new(&env);
    for _ in 0..5 {
        arbiters.push_back(Address::generate(&env));
    }
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );
    escrow_client.raise_dispute(&client_addr, &p_id);

    let mut two_signers = Vec::new(&env);
    two_signers.push_back(arbiters.get(0).unwrap());
    two_signers.push_back(arbiters.get(1).unwrap());
    let too_few =
        escrow_client.try_resolve_dispute_multisig(&p_id, &two_signers, &400, &600, &None);
    assert_eq!(too_few, Err(Ok(EscrowError::InvalidArbiterPanel)));
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Disputed);

    let mut three_signers = Vec::new(&env);
    three_signers.push_back(arbiters.get(0).unwrap());
    three_signers.push_back(arbiters.get(1).unwrap());
    three_signers.push_back(arbiters.get(2).unwrap());
    escrow_client.resolve_dispute_multisig(&p_id, &three_signers, &400, &600, &None);
    assert_eq!(token_client.balance(&client_addr), 400);
    assert_eq!(token_client.balance(&freelancer_addr), 600);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Completed);
}

// -------------------------------------------------------------------------
// Issue #403: escrow top-up and dynamic milestone append
// -------------------------------------------------------------------------

#[test]
fn test_add_milestone_funds_escrow_and_settles_to_completion() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1500);

    let mut amounts = Vec::new(&env);
    amounts.push_back(500);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );
    assert_eq!(token_client.balance(&client_addr), 1000);
    assert_eq!(token_client.balance(&contract_id), 500);

    escrow_client.add_milestone(&p_id, &300, &3);
    assert_eq!(token_client.balance(&client_addr), 700);
    assert_eq!(token_client.balance(&contract_id), 800);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.total_amount, 800);
    assert_eq!(project.remaining_amount, 800);
    assert_eq!(project.milestones.len(), 2);
    let added = project.milestones.get(1).unwrap();
    assert_eq!(added.amount, 300);
    assert_eq!(added.state, MilestoneState::Pending);
    assert_eq!(added.revisions_remaining, 3);

    let hash = String::from_str(&env, "ipfs://QmAddedMilestone");
    escrow_client.submit_milestone(&p_id, &1, &hash);
    escrow_client.approve_milestone(&p_id, &1, &None);
    assert_eq!(token_client.balance(&freelancer_addr), 300);
    assert_eq!(escrow_client.get_project(&p_id).remaining_amount, 500);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Active);

    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.approve_milestone(&p_id, &0, &None);
    assert_eq!(token_client.balance(&freelancer_addr), 800);
    assert_eq!(token_client.balance(&contract_id), 0);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 0);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Completed);
}

#[test]
fn test_top_up_milestone_updates_budget_and_rejects_approved() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1200);

    let mut amounts = Vec::new(&env);
    amounts.push_back(500);
    amounts.push_back(200);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.top_up_milestone(&p_id, &0, &200);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.milestones.get(0).unwrap().amount, 700);
    assert_eq!(project.total_amount, 900);
    assert_eq!(project.remaining_amount, 900);
    assert_eq!(token_client.balance(&client_addr), 300);
    assert_eq!(token_client.balance(&contract_id), 900);

    let hash = String::from_str(&env, "ipfs://QmTopUpMilestone");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.approve_milestone(&p_id, &0, &None);
    assert_eq!(token_client.balance(&freelancer_addr), 700);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Active);

    let approved = escrow_client.try_top_up_milestone(&p_id, &0, &100);
    assert_eq!(approved, Err(Ok(EscrowError::InvalidMilestoneState)));
    assert_eq!(token_client.balance(&client_addr), 300);
}

// -------------------------------------------------------------------------
// Issue #406: milestone-scoped dispute isolation
// -------------------------------------------------------------------------

#[test]
fn test_milestone_dispute_isolation_and_completion() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1500);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    amounts.push_back(500);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let hash = String::from_str(&env, "ipfs://QmMilestoneDispute");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.submit_milestone(&p_id, &1, &hash);

    // Dispute milestone #1 only; the project stays Active.
    escrow_client.raise_milestone_dispute(&freelancer_addr, &p_id, &0);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.milestones.get(0).unwrap().state, MilestoneState::Disputed);

    // The sibling milestone can still be approved normally.
    escrow_client.approve_milestone(&p_id, &1, &None);
    assert_eq!(token_client.balance(&freelancer_addr), 500);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.remaining_amount, 1000);

    // Approve and auto-release are frozen for the disputed milestone.
    let approve_frozen = escrow_client.try_approve_milestone(&p_id, &0, &None);
    assert_eq!(approve_frozen, Err(Ok(EscrowError::MilestoneNotSubmitted)));
    env.ledger().set_timestamp(1_000_000 + 8 * 86_400);
    let auto_frozen = escrow_client.try_auto_release_milestone(&p_id, &0, &None);
    assert_eq!(auto_frozen, Err(Ok(EscrowError::MilestoneNotSubmitted)));

    // Resolution must allocate exactly the milestone amount.
    let invalid_split = escrow_client.try_resolve_milestone_dispute(&p_id, &0, &500, &400);
    assert_eq!(invalid_split, Err(Ok(EscrowError::ResolutionMustMatchRemaining)));
    assert_eq!(
        escrow_client
            .get_project(&p_id)
            .milestones
            .get(0)
            .unwrap()
            .state,
        MilestoneState::Disputed
    );

    escrow_client.resolve_milestone_dispute(&p_id, &0, &600, &400);
    assert_eq!(token_client.balance(&client_addr), 600);
    assert_eq!(token_client.balance(&freelancer_addr), 900);
    assert_eq!(token_client.balance(&contract_id), 0);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Completed);
    assert_eq!(project.remaining_amount, 0);
    assert_eq!(project.milestones.get(0).unwrap().state, MilestoneState::Resolved);
    assert_eq!(project.milestones.get(1).unwrap().state, MilestoneState::Approved);
}

// -------------------------------------------------------------------------
// Issue #404: Blend pool adapter and live principal accounting
// -------------------------------------------------------------------------

mod mock_blend_pool {
    use soroban_sdk::{contract, contractimpl, symbol_short, token, Address, Env};

    #[contract]
    pub struct MockBlendPool;

    #[contractimpl]
    impl MockBlendPool {
        pub fn supply(env: Env, asset: Address, from: Address, amount: i128) {
            let token_client = token::Client::new(&env, &asset);
            token_client.transfer(&from, &env.current_contract_address(), &amount);
            let key = (symbol_short!("sup"), asset);
            let current: i128 = env.storage().persistent().get(&key).unwrap_or(0);
            env.storage().persistent().set(&key, &(current + amount));
        }

        pub fn withdraw(env: Env, asset: Address, to: Address, amount: i128) -> i128 {
            let token_client = token::Client::new(&env, &asset);
            let key = (symbol_short!("sup"), asset);
            let supplied: i128 = env.storage().persistent().get(&key).unwrap_or(0);
            let pool_balance = token_client.balance(&env.current_contract_address());
            let payout = if amount >= supplied {
                pool_balance
            } else {
                amount.min(pool_balance)
            };
            if payout > 0 {
                token_client.transfer(&env.current_contract_address(), &to, &payout);
            }
            env.storage()
                .persistent()
                .set(&key, &supplied.saturating_sub(amount.max(0)));
            payout
        }
    }
}

#[test]
fn test_blend_pool_supply_syncs_principal_and_harvests_yield() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin, &None);
    let pool_id = env.register(mock_blend_pool::MockBlendPool, ());
    escrow_client.set_blend_pool(&token_contract, &pool_id);
    assert_eq!(
        escrow_client.get_blend_pool(&token_contract),
        Some(pool_id.clone())
    );

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(700);
    amounts.push_back(300);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    let project = escrow_client.get_project(&p_id);
    assert!(project.blend_invested);
    assert_eq!(project.principal_blend, 700);
    assert_eq!(project.principal_liquid, 300);
    assert_eq!(token_client.balance(&contract_id), 300);
    assert_eq!(token_client.balance(&pool_id), 700);

    // Simulate 100 tokens of realized interest in the lending pool.
    token_admin_client.mint(&pool_id, &100);

    let hash = String::from_str(&env, "ipfs://QmBlendMilestone");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.approve_milestone(&p_id, &0, &None);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.principal_liquid, 0);
    assert_eq!(project.principal_blend, 300);
    assert_eq!(project.remaining_amount, 300);
    assert_eq!(project.accrued_yield, 0);
    assert_eq!(token_client.balance(&freelancer_addr), 700);
    assert_eq!(token_client.balance(&pool_id), 400);

    escrow_client.submit_milestone(&p_id, &1, &hash);
    escrow_client.approve_milestone(&p_id, &1, &None);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Completed);
    assert_eq!(project.principal_liquid, 0);
    assert_eq!(project.principal_blend, 0);
    assert_eq!(project.accrued_yield, 0);
    assert_eq!(token_client.balance(&freelancer_addr), 1000);
    assert_eq!(token_client.balance(&client_addr), 70);
    assert_eq!(token_client.balance(&admin), 30);
    assert_eq!(token_client.balance(&pool_id), 0);
    assert_eq!(token_client.balance(&contract_id), 0);
}

#[test]
fn test_blend_accounting_updates_without_pool_on_payout_and_refund() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &2000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p1 = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );
    let project = escrow_client.get_project(&p1);
    assert_eq!(project.principal_blend, 700);
    assert_eq!(project.principal_liquid, 300);
    assert!(!project.blend_invested);

    let hash = String::from_str(&env, "ipfs://QmNoPoolFallback");
    escrow_client.submit_milestone(&p1, &0, &hash);
    escrow_client.approve_milestone(&p1, &0, &None);
    let project = escrow_client.get_project(&p1);
    assert_eq!(project.state, ProjectState::Completed);
    assert_eq!(project.principal_blend, 0);
    assert_eq!(project.principal_liquid, 0);
    assert_eq!(token_client.balance(&freelancer_addr), 1000);
    assert_eq!(token_client.balance(&contract_id), 0);

    let p2 = escrow_client.create_project(
        &client_addr,
        &None,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );
    escrow_client.cancel_unassigned_project(&p2);
    let project = escrow_client.get_project(&p2);
    assert_eq!(project.principal_blend, 0);
    assert_eq!(project.principal_liquid, 0);
    assert_eq!(project.remaining_amount, 0);
    assert_eq!(token_client.balance(&client_addr), 1000);
    assert_eq!(token_client.balance(&contract_id), 0);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 0);
}

#[test]
fn test_blend_pool_withdrawal_shortfall_reverts_cleanly() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let stranger = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin, &None);
    let pool_id = env.register(mock_blend_pool::MockBlendPool, ());
    escrow_client.set_blend_pool(&token_contract, &pool_id);

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(700);
    amounts.push_back(300);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Simulate a pool shortfall by draining its token balance.
    token_client.transfer(&pool_id, &stranger, &700);

    let hash = String::from_str(&env, "ipfs://QmPoolShortfall");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    let res = escrow_client.try_approve_milestone(&p_id, &0, &None);
    assert_eq!(res, Err(Ok(EscrowError::InsufficientEscrowBalance)));

    // Principal accounting and milestone state remain unchanged after the revert.
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.remaining_amount, 1000);
    assert_eq!(project.principal_blend, 700);
    assert_eq!(project.principal_liquid, 300);
    assert_eq!(
        project.milestones.get(0).unwrap().state,
        MilestoneState::Submitted
    );
    assert_eq!(token_client.balance(&contract_id), 300);
    assert_eq!(token_client.balance(&freelancer_addr), 0);
}
