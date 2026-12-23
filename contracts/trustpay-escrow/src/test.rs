#![cfg(test)]

use super::*;
use soroban_sdk::{
    testutils::Address as _, testutils::Events as _, testutils::Ledger as _,
    testutils::storage::{Instance as _, Persistent as _}, Address, Env, String, Vec,
};
use soroban_sdk::token;

#[test]
fn test_create_project() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    
    // Create a mock token
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin.clone());
    let token = token::StellarAssetClient::new(&env, &token_contract);
    
    // Mint some tokens to the client
    token.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(500);
    amounts.push_back(500);

    let project_id = client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    assert_eq!(project_id, 1);

    let project = client.get_project(&project_id);
    assert_eq!(project.freelancer, Some(freelancer_addr));
    assert_eq!(project.yield_enabled, false);
    assert_eq!(project.total_amount, 1000);
    assert_eq!(project.remaining_amount, 1000);
    assert_eq!(project.principal_liquid, 1000);
    assert_eq!(project.principal_blend, 0);
}

#[test]
fn test_multi_token_escrow() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    // Test creating projects with different token contracts (USDC, EURC, XLM, PYUSD)
    let tokens = ["USDC_ADMIN", "EURC_ADMIN", "XLM_ADMIN", "PYUSD_ADMIN"];

    for (idx, _name) in tokens.iter().enumerate() {
        let token_admin = Address::generate(&env);
        let token_contract = env.register_stellar_asset_contract(token_admin.clone());
        let token_client = token::StellarAssetClient::new(&env, &token_contract);
        let sac_token = token::Client::new(&env, &token_contract);

        // Mint 2000 tokens to client
        token_client.mint(&client_addr, &2000);

        let mut amounts = Vec::new(&env);
        amounts.push_back(1000);
        amounts.push_back(1000);

        let p_id = escrow_client.create_project(
            &client_addr,
            &Some(freelancer_addr.clone()),
            &arbiter_addr,
            &token_contract,
            &amounts,
            &false,
        );

        assert_eq!(p_id, (idx as u64) + 1);

        // Submit and approve first milestone
        let deliverable = String::from_str(&env, "ipfs://QmMultiTokenEscrowMilestoneCID");
        escrow_client.submit_milestone(&p_id, &0, &deliverable);
        escrow_client.approve_milestone(&p_id, &0, &None);

        // Freelancer should have received 1000 tokens of this specific token
        assert_eq!(sac_token.balance(&freelancer_addr), 1000);
        let p_after = escrow_client.get_project(&p_id);
        assert_eq!(p_after.remaining_amount, 1000);
    }
}

#[test]
fn test_yield_enabled_principal_split() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    // Deposit 1000 USDC
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    // Create project with Yield Toggle ON
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.yield_enabled, true);
    // 70% in Blend = 700
    assert_eq!(proj.principal_blend, 700);
    // 30% liquid reserve = 300
    assert_eq!(proj.principal_liquid, 300);
}

#[test]
fn test_yield_interest_split_on_milestone_approval() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let platform_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    escrow_client.set_treasury(&platform_addr);

    // Deposit 1000 tokens
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Simulate interest earned from Blend (100 tokens of yield transferred by oracle)
    token_admin_client.mint(&oracle_addr, &100);
    escrow_client.accrue_yield(&oracle_addr, &p_id, &100);

    // Submit and approve milestone
    let deliverable = String::from_str(&env, "ipfs://QmYieldMilestoneCID");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);
    escrow_client.approve_milestone(&p_id, &0, &None);

    // Freelancer receives exact milestone amount (1000 tokens) - 0% yield share
    assert_eq!(token_client.balance(&freelancer_addr), 1000);

    // 70% of 100 yield -> Client (70 tokens)
    assert_eq!(token_client.balance(&client_addr), 70);

    // 30% of 100 yield -> Platform fee (30 tokens)
    assert_eq!(token_client.balance(&platform_addr), 30);
}

#[test]
fn test_yield_dispute_resolution_with_reserve() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let platform_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    escrow_client.set_treasury(&platform_addr);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Raise dispute
    escrow_client.raise_dispute(&client_addr, &p_id);

    // Accrue yield (50 tokens yield transferred by oracle)
    token_admin_client.mint(&oracle_addr, &50);
    escrow_client.accrue_yield(&oracle_addr, &p_id, &50);

    // Resolve dispute: 400 to client, 600 to freelancer
    escrow_client.resolve_dispute(&p_id, &400, &600, &None);

    // Freelancer gets 600
    assert_eq!(token_client.balance(&freelancer_addr), 600);

    // Client gets 400 principal + 70% of 50 yield (35) = 435 total
    assert_eq!(token_client.balance(&client_addr), 435);

    // Platform gets 30% of 50 yield (15)
    assert_eq!(token_client.balance(&platform_addr), 15);
}

#[test]
fn test_auto_release_milestone_timelock() {
    let env = Env::default();
    env.mock_all_auths();

    // Set initial ledger timestamp
    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(600);
    amounts.push_back(400);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Freelancer submits milestone 0 at timestamp 1_000_000
    let deliverable = String::from_str(&env, "ipfs://QmAutoReleaseMilestoneCID");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);
    let proj_after_sub = escrow_client.get_project(&p_id);
    let m0 = proj_after_sub.milestones.get(0).unwrap();
    assert_eq!(m0.state, MilestoneState::Submitted);
    assert_eq!(m0.submitted_at, 1_000_000);

    // Fast-forward ledger time past 7 days (7 * 24 * 60 * 60 = 604_800s)
    // 1_000_000 + 604_800 = 1_604_800
    env.ledger().set_timestamp(1_000_000 + 604_800);

    // Call auto_release_milestone (caller can be anyone, does not require client.require_auth())
    escrow_client.auto_release_milestone(&p_id, &0, &None);

    // Freelancer balance should now be 600
    assert_eq!(token_client.balance(&freelancer_addr), 600);

    let proj_after_release = escrow_client.get_project(&p_id);
    assert_eq!(proj_after_release.milestones.get(0).unwrap().state, MilestoneState::Approved);
}

#[test]
fn test_auto_release_before_timelock_fails() {
    let env = Env::default();
    env.mock_all_auths();

    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let deliverable = String::from_str(&env, "ipfs://QmAutoReleaseMilestoneCID");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);

    // Advance only 6 days (518_400 seconds)
    env.ledger().set_timestamp(1_000_000 + 518_400);

    // Must fail because 7 days have not elapsed
    let res = escrow_client.try_auto_release_milestone(&p_id, &0, &None);
    assert_eq!(res, Err(Ok(EscrowError::TimelockNotExpired)));
}

#[test]
fn test_resolve_dispute_exceeding_balance_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&client_addr, &p_id);

    // Arbiter attempts to resolve 600 + 500 = 1100 when only 1000 is locked in escrow
    let res = escrow_client.try_resolve_dispute(&p_id, &600, &500, &None);
    assert_eq!(res, Err(Ok(EscrowError::ResolutionExceedsBalance)));
}

#[test]
fn test_resolve_dispute_negative_amounts_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&client_addr, &p_id);

    // Arbiter attempts to pass negative amount
    let res = escrow_client.try_resolve_dispute(&p_id, &-100, &500, &None);
    assert_eq!(res, Err(Ok(EscrowError::InvalidResolutionAmount)));
}

#[test]
fn test_multi_project_drain_prevention() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client1 = Address::generate(&env);
    let freelancer1 = Address::generate(&env);
    let arbiter1 = Address::generate(&env);

    let client2 = Address::generate(&env);
    let freelancer2 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    // Client 1 deposits 500, Client 2 deposits 2000
    token_admin_client.mint(&client1, &500);
    token_admin_client.mint(&client2, &2000);

    let mut amounts1 = Vec::new(&env);
    amounts1.push_back(500);

    let mut amounts2 = Vec::new(&env);
    amounts2.push_back(2000);

    let p1 = escrow_client.create_project(&client1, &Some(freelancer1), &arbiter1, &token_contract, &amounts1, &false);
    let _p2 = escrow_client.create_project(&client2, &Some(freelancer2), &arbiter2, &token_contract, &amounts2, &false);

    // Escrow contract balance is now 2500 total
    escrow_client.raise_dispute(&client1, &p1);

    // Arbiter 1 tries to award 1500 to client1 on Project 1 (attempting to drain Project 2's funds)
    let res = escrow_client.try_resolve_dispute(&p1, &1500, &0, &None);
    assert_eq!(res, Err(Ok(EscrowError::ResolutionExceedsBalance)));
}

#[test]
fn test_accrue_yield_unauthorized_caller_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let random_stranger = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Random stranger attempts to call accrue_yield
    let res = escrow_client.try_accrue_yield(&random_stranger, &p_id, &500);
    assert_eq!(res, Err(Ok(EscrowError::OracleNotAuthorized)));
}

#[test]
fn test_accrue_yield_authorized_oracle_succeeds() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    let oracle = Address::generate(&env);
    escrow_client.initialize(&admin, &Some(oracle.clone()));

    assert_eq!(escrow_client.get_admin(), Some(admin));
    assert_eq!(escrow_client.get_oracle(), Some(oracle.clone()));

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Mint yield to oracle and call accrue_yield as authorized oracle
    token_admin_client.mint(&oracle, &75);
    escrow_client.accrue_yield(&oracle, &p_id, &75);

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.accrued_yield, 75);
}

#[test]
fn test_unassigned_escrow_and_assign_freelancer() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    // Option B: Client posts open job and funds escrow upfront without a freelancer assigned
    let p_id = escrow_client.create_project(
        &client_addr,
        &None,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let proj_init = escrow_client.get_project(&p_id);
    assert_eq!(proj_init.freelancer, None);
    assert_eq!(proj_init.remaining_amount, 1000);
    assert_eq!(token_client.balance(&contract_id), 1000);

    // Client accepts winning freelancer proposal and binds them on-chain
    escrow_client.assign_freelancer(&p_id, &freelancer_addr);

    let proj_assigned = escrow_client.get_project(&p_id);
    assert_eq!(proj_assigned.freelancer, Some(freelancer_addr.clone()));

    // Assigned freelancer submits and gets approved
    let deliverable = String::from_str(&env, "ipfs://QmAutoReleaseMilestoneCID");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);
    escrow_client.approve_milestone(&p_id, &0, &None);

    assert_eq!(token_client.balance(&freelancer_addr), 1000);
}

#[test]
fn test_cannot_submit_milestone_if_freelancer_unassigned() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &None,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Should return FreelancerNotAssigned because freelancer is not assigned yet
    let deliverable = String::from_str(&env, "ipfs://QmAutoReleaseMilestoneCID");
    let res = escrow_client.try_submit_milestone(&p_id, &0, &deliverable);
    assert_eq!(res, Err(Ok(EscrowError::FreelancerNotAssigned)));
}

#[test]
fn test_cannot_reassign_freelancer_once_assigned() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer1 = Address::generate(&env);
    let freelancer2 = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer1),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Attempting to overwrite assigned freelancer must fail
    let res = escrow_client.try_assign_freelancer(&p_id, &freelancer2);
    assert_eq!(res, Err(Ok(EscrowError::FreelancerAlreadyAssigned)));
}

#[test]
fn test_cancel_unassigned_project_refund() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &None,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    assert_eq!(token_client.balance(&client_addr), 0);
    assert_eq!(token_client.balance(&contract_id), 1000);

    // Client cancels the unassigned project and gets a 100% refund
    escrow_client.cancel_unassigned_project(&p_id);

    assert_eq!(token_client.balance(&client_addr), 1000);
    assert_eq!(token_client.balance(&contract_id), 0);

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.remaining_amount, 0);
    assert_eq!(proj.state, ProjectState::Completed);
}

#[test]
fn test_lock_escrow_atomic_award() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    // Option A: Client signs lock_escrow on award
    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.freelancer, Some(freelancer_addr));
    assert_eq!(proj.remaining_amount, 1000);
}

#[test]
fn test_submit_milestone_stores_deliverable_hash() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let ipfs_hash = String::from_str(&env, "bafybeicysadkjfhw98yfhewiufh98wehf");
    escrow_client.submit_milestone(&p_id, &0, &ipfs_hash);

    let proj = escrow_client.get_project(&p_id);
    let m = proj.milestones.get(0).unwrap();
    assert_eq!(m.state, MilestoneState::Submitted);
    assert_eq!(m.deliverable_hash, Some(ipfs_hash));
    assert_eq!(m.revisions_remaining, 2);
}

#[test]
fn test_submit_milestone_empty_hash_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let empty_hash = String::from_str(&env, "");
    let res = escrow_client.try_submit_milestone(&p_id, &0, &empty_hash);
    assert_eq!(res, Err(Ok(EscrowError::EmptyDeliverableHash)));
}

#[test]
fn test_request_revision_cycle() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Initial deliverable submission
    let initial_hash = String::from_str(&env, "ipfs://QmFirstDraftHash123");
    escrow_client.submit_milestone(&p_id, &0, &initial_hash);

    let proj_sub = escrow_client.get_project(&p_id);
    let m_sub = proj_sub.milestones.get(0).unwrap();
    assert_eq!(m_sub.state, MilestoneState::Submitted);
    assert_eq!(m_sub.revisions_remaining, 2);

    // Client requests revision
    escrow_client.request_revision(&p_id, &0);

    let proj_rev = escrow_client.get_project(&p_id);
    let m_rev = proj_rev.milestones.get(0).unwrap();
    assert_eq!(m_rev.state, MilestoneState::InRevision);
    assert_eq!(m_rev.revisions_remaining, 1);
    assert_eq!(m_rev.submitted_at, 0); // Timelock reset

    // Freelancer resubmits revised work with new proof
    let revised_hash = String::from_str(&env, "ipfs://QmRevisedDeliverableHash456");
    escrow_client.submit_milestone(&p_id, &0, &revised_hash);

    let proj_resub = escrow_client.get_project(&p_id);
    let m_resub = proj_resub.milestones.get(0).unwrap();
    assert_eq!(m_resub.state, MilestoneState::Submitted);
    assert_eq!(m_resub.deliverable_hash, Some(revised_hash));
    assert_eq!(m_resub.revisions_remaining, 1);

    // Client approves revised milestone
    escrow_client.approve_milestone(&p_id, &0, &None);

    let proj_final = escrow_client.get_project(&p_id);
    let m_final = proj_final.milestones.get(0).unwrap();
    assert_eq!(m_final.state, MilestoneState::Approved);
    assert_eq!(token_client.balance(&freelancer_addr), 1000);
}

#[test]
fn test_request_revision_limit_exhausted_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Set revision limit to exactly 1
    escrow_client.set_milestone_revision_limit(&p_id, &0, &1);

    let hash1 = String::from_str(&env, "ipfs://QmDraft1");
    escrow_client.submit_milestone(&p_id, &0, &hash1);

    // First revision request succeeds (revisions_remaining -> 0)
    escrow_client.request_revision(&p_id, &0);

    let hash2 = String::from_str(&env, "ipfs://QmDraft2");
    escrow_client.submit_milestone(&p_id, &0, &hash2);

    // Second revision request must fail as revisions are exhausted
    let res = escrow_client.try_request_revision(&p_id, &0);
    assert_eq!(res, Err(Ok(EscrowError::NoRevisionsRemaining)));
}

#[test]
fn test_auto_release_fails_while_in_revision() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let hash = String::from_str(&env, "ipfs://QmDraft");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.request_revision(&p_id, &0);

    // Even if time passes, auto_release cannot execute while InRevision
    env.ledger().set_timestamp(env.ledger().timestamp() + 10 * 24 * 60 * 60);
    let res = escrow_client.try_auto_release_milestone(&p_id, &0, &None);
    assert_eq!(res, Err(Ok(EscrowError::MilestoneNotSubmitted)));
}

#[test]
fn test_contract_emits_structured_events() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);

    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    let hash = String::from_str(&env, "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi");
    escrow_client.submit_milestone(&p_id, &0, &hash);
    escrow_client.approve_milestone(&p_id, &0, &None);

    let events = env.events().all();
    assert!(!events.is_empty(), "Expected structured contract events emitted");
}

#[test]
fn test_approved_arbiters_registry() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    escrow_client.initialize(&admin, &None);

    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let arbiter3 = Address::generate(&env);

    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1.clone());
    arbiters.push_back(arbiter2.clone());

    escrow_client.set_approved_arbiters(&arbiters);
    let list = escrow_client.get_approved_arbiters();
    assert_eq!(list.len(), 2);

    escrow_client.add_approved_arbiter(&arbiter3);
    let list2 = escrow_client.get_approved_arbiters();
    assert_eq!(list2.len(), 3);

    escrow_client.remove_approved_arbiter(&arbiter1);
    let list3 = escrow_client.get_approved_arbiters();
    assert_eq!(list3.len(), 2);
}

#[test]
fn test_multisig_dispute_resolution_2_of_3() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let arbiter3 = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1.clone());
    arbiters.push_back(arbiter2.clone());
    arbiters.push_back(arbiter3.clone());

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.arbiters.len(), 3);

    // Client raises dispute
    escrow_client.raise_dispute(&client_addr, &p_id);

    // Arbiter 1 and Arbiter 2 reach 2-of-3 threshold consensus to split 400 client / 600 freelancer
    let mut signers = Vec::new(&env);
    signers.push_back(arbiter1);
    signers.push_back(arbiter2);
    escrow_client.resolve_dispute_multisig(&p_id, &signers, &400, &600, &None);

    assert_eq!(token_client.balance(&client_addr), 400);
    assert_eq!(token_client.balance(&freelancer_addr), 600);
    assert_eq!(token_client.balance(&contract_id), 0);

    let proj_after = escrow_client.get_project(&p_id);
    assert_eq!(proj_after.state, ProjectState::Completed);
    assert_eq!(proj_after.remaining_amount, 0);
}

#[test]
fn test_single_arbiter_cannot_resolve_multisig_project() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1);
    arbiters.push_back(arbiter2);

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&client_addr, &p_id);

    // Single arbiter calling legacy resolve_dispute must fail
    let res = escrow_client.try_resolve_dispute(&p_id, &500, &500, &None);
    assert_eq!(res, Err(Ok(EscrowError::MultisigThresholdEnabled)));
}

#[test]
fn test_multisig_dispute_same_arbiter_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1.clone());
    arbiters.push_back(arbiter2);

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&client_addr, &p_id);

    // Passing the same arbiter twice must fail
    let mut signers = Vec::new(&env);
    signers.push_back(arbiter1.clone());
    signers.push_back(arbiter1);
    let res = escrow_client.try_resolve_dispute_multisig(&p_id, &signers, &500, &500, &None);
    assert_eq!(res, Err(Ok(EscrowError::ArbitersMustBeDistinct)));
}

#[test]
fn test_asynchronous_dispute_ruling_voting() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let arbiter3 = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1.clone());
    arbiters.push_back(arbiter2.clone());
    arbiters.push_back(arbiter3);

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&freelancer_addr, &p_id);

    // Arbiter 1 votes (300 to client, 700 to freelancer)
    let resolved_first = escrow_client.submit_dispute_ruling(&arbiter1, &p_id, &300, &700, &None);
    assert_eq!(resolved_first, false);

    let proposal = escrow_client.get_dispute_proposal(&p_id).unwrap();
    assert_eq!(proposal.client_amount, 300);
    assert_eq!(proposal.freelancer_amount, 700);
    assert_eq!(proposal.votes.len(), 1);

    // Arbiter 2 votes for the same ruling -> threshold 2 reached, dispute resolved!
    let resolved_second = escrow_client.submit_dispute_ruling(&arbiter2, &p_id, &300, &700, &None);
    assert_eq!(resolved_second, true);

    assert_eq!(token_client.balance(&client_addr), 300);
    assert_eq!(token_client.balance(&freelancer_addr), 700);

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.state, ProjectState::Completed);
}

#[test]
fn test_dispute_14_day_timeout_refund_50_50() {
    let env = Env::default();
    env.mock_all_auths();

    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Raise dispute at timestamp 1_000_000
    escrow_client.raise_dispute(&client_addr, &p_id);

    // Advance 14 days + 1 second (14 * 86_400 = 1_209_600s)
    env.ledger().set_timestamp(1_000_000 + 1_209_601);

    // Arbiter was inactive: claim 50/50 refund split
    escrow_client.resolve_dispute_timeout(&p_id, &true, &None);

    assert_eq!(token_client.balance(&client_addr), 500);
    assert_eq!(token_client.balance(&freelancer_addr), 500);
    assert_eq!(token_client.balance(&contract_id), 0);

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.state, ProjectState::Completed);
    assert_eq!(proj.remaining_amount, 0);
}

#[test]
fn test_dispute_14_day_timeout_default_client_refund() {
    let env = Env::default();
    env.mock_all_auths();

    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&freelancer_addr, &p_id);

    // Advance 14 days + 10 seconds
    env.ledger().set_timestamp(1_000_000 + 1_209_610);

    // Arbiter was inactive: default to 100% client refund
    escrow_client.resolve_dispute_timeout(&p_id, &false, &None);

    assert_eq!(token_client.balance(&client_addr), 1000);
    assert_eq!(token_client.balance(&freelancer_addr), 0);

    let proj = escrow_client.get_project(&p_id);
    assert_eq!(proj.state, ProjectState::Completed);
}

#[test]
fn test_dispute_timeout_before_14_days_fails() {
    let env = Env::default();
    env.mock_all_auths();

    env.ledger().set_timestamp(1_000_000);

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);

    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.raise_dispute(&client_addr, &p_id);

    // Advance only 10 days (10 * 86_400 = 864_000s)
    env.ledger().set_timestamp(1_000_000 + 864_000);

    // Must fail because 14 days have not elapsed
    let res = escrow_client.try_resolve_dispute_timeout(&p_id, &true, &None);
    assert_eq!(res, Err(Ok(EscrowError::DisputeTimeoutNotElapsed)));
}

#[test]
fn test_arbiter_cannot_accrue_yield() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &Some(oracle_addr));
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Project arbiter must NOT be authorized to accrue yield (#392)
    let res = escrow_client.try_accrue_yield(&arbiter_addr, &p_id, &100);
    assert_eq!(res, Err(Ok(EscrowError::OracleNotAuthorized)));
}

#[test]
fn test_auto_release_routes_platform_yield_to_treasury_only() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register_contract(None, TrustPayEscrow);
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    let treasury_addr = Address::generate(&env);
    let attacker_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract(token_admin);
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    escrow_client.set_treasury(&treasury_addr);
    assert_eq!(escrow_client.get_treasury(), Some(treasury_addr.clone()));

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    token_admin_client.mint(&oracle_addr, &100);
    escrow_client.accrue_yield(&oracle_addr, &p_id, &100);

    let deliverable = String::from_str(&env, "ipfs://QmAutoReleaseYield");
    env.ledger().set_timestamp(1000);
    escrow_client.submit_milestone(&p_id, &0, &deliverable);

    // Advance past 7-day timelock
    env.ledger().set_timestamp(1000 + 7 * 86_400 + 1);
    // Attacker passes Some(attacker_addr) as platform override — must be ignored (#393)
    escrow_client.auto_release_milestone(&p_id, &0, &Some(attacker_addr.clone()));

    assert_eq!(token_client.balance(&attacker_addr), 0);
    assert_eq!(token_client.balance(&treasury_addr), 30);
    assert_eq!(token_client.balance(&client_addr), 70);
    assert_eq!(token_client.balance(&freelancer_addr), 1000);
}

#[test]
fn test_split_70_30_large_i128_no_overflow() {
    let max = i128::MAX;
    let (share_70, share_30) = crate::split_70_30(max).unwrap();
    assert_eq!(share_70 + share_30, max);
    assert_eq!(share_70, (max / 100) * 70 + ((max % 100) * 70) / 100);

    let near_max = i128::MAX - 99;
    let (s70, s30) = crate::split_70_30(near_max).unwrap();
    assert_eq!(s70 + s30, near_max);

    assert_eq!(crate::split_70_30(0).unwrap(), (0, 0));
    assert_eq!(crate::split_70_30(1).unwrap(), (0, 1));
    assert_eq!(crate::split_70_30(99).unwrap(), (69, 30));
    assert_eq!(crate::split_70_30(100).unwrap(), (70, 30));
    assert_eq!(crate::split_70_30(1000).unwrap(), (700, 300));
}

#[test]
fn test_auto_release_timestamp_overflow_panics() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    env.ledger().set_timestamp(u64::MAX - 10);
    let deliverable = String::from_str(&env, "ipfs://QmOverflowTest");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);

    let res = escrow_client.try_auto_release_milestone(&p_id, &0, &None);
    assert_eq!(res, Err(Ok(EscrowError::ArithmeticOverflow)));
}

#[test]
fn test_set_project_arbiters_client_only_when_unassigned() {
    use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
    use soroban_sdk::IntoVal;

    let env = Env::default();
    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    env.mock_all_auths();
    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &None,
        &arbiter1,
        &token_contract,
        &amounts,
        &false,
    );

    let mut new_arbiters = Vec::new(&env);
    new_arbiters.push_back(arbiter1.clone());
    new_arbiters.push_back(arbiter2.clone());

    // Client-only auth succeeds when project.freelancer is None
    env.mock_auths(&[MockAuth {
        address: &client_addr,
        invoke: &MockAuthInvoke {
            contract: &contract_id,
            fn_name: "set_project_arbiters",
            args: (p_id, new_arbiters.clone()).into_val(&env),
            sub_invokes: &[],
        },
    }]);

    escrow_client.set_project_arbiters(&p_id, &new_arbiters);
    let events = env.events().all();
    assert!(!events.is_empty());
    let updated = escrow_client.get_project(&p_id);
    assert_eq!(updated.arbiters, new_arbiters);
}

#[test]
#[should_panic]
fn test_set_project_arbiters_fails_without_freelancer_cosig() {
    use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
    use soroban_sdk::IntoVal;

    let env = Env::default();
    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    env.mock_all_auths();
    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter1,
        &token_contract,
        &amounts,
        &false,
    );

    let mut new_arbiters = Vec::new(&env);
    new_arbiters.push_back(arbiter1);
    new_arbiters.push_back(arbiter2);

    // Only client authorizes — must fail once freelancer is assigned
    env.mock_auths(&[MockAuth {
        address: &client_addr,
        invoke: &MockAuthInvoke {
            contract: &contract_id,
            fn_name: "set_project_arbiters",
            args: (p_id, new_arbiters.clone()).into_val(&env),
            sub_invokes: &[],
        },
    }]);

    escrow_client.set_project_arbiters(&p_id, &new_arbiters);
}

#[test]
fn test_set_project_arbiters_succeeds_with_client_and_freelancer_cosig() {
    use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
    use soroban_sdk::IntoVal;

    let env = Env::default();
    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    env.mock_all_auths();
    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter1,
        &token_contract,
        &amounts,
        &false,
    );

    let mut new_arbiters = Vec::new(&env);
    new_arbiters.push_back(arbiter1);
    new_arbiters.push_back(arbiter2);

    // Both client and freelancer co-authorize
    env.mock_auths(&[
        MockAuth {
            address: &client_addr,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "set_project_arbiters",
                args: (p_id, new_arbiters.clone()).into_val(&env),
                sub_invokes: &[],
            },
        },
        MockAuth {
            address: &freelancer_addr,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "set_project_arbiters",
                args: (p_id, new_arbiters.clone()).into_val(&env),
                sub_invokes: &[],
            },
        },
    ]);

    escrow_client.set_project_arbiters(&p_id, &new_arbiters);
    let events = env.events().all();
    assert!(!events.is_empty());
    let updated = escrow_client.get_project(&p_id);
    assert_eq!(updated.arbiters, new_arbiters);
}

#[test]
fn test_accrue_yield_without_balance_reverts_atomically() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    // Oracle has 0 tokens — accrue_yield must fail atomically without mutating state
    let res = escrow_client.try_accrue_yield(&oracle_addr, &p_id, &500);
    assert!(res.is_err());

    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.accrued_yield, 0);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 1000);
}

#[test]
fn test_accrue_yield_cross_project_principal_drain_prevented() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    let treasury_addr = Address::generate(&env);
    let client_a = Address::generate(&env);
    let freelancer_a = Address::generate(&env);
    let client_b = Address::generate(&env);
    let freelancer_b = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    escrow_client.set_treasury(&treasury_addr);

    token_admin_client.mint(&client_a, &1000);
    token_admin_client.mint(&client_b, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let project_a = escrow_client.create_project(
        &client_a,
        &Some(freelancer_a.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );
    let project_b = escrow_client.create_project(
        &client_b,
        &Some(freelancer_b.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 2000);

    // Accrue 500 yield on Project A backed by actual token deposit from oracle
    token_admin_client.mint(&oracle_addr, &500);
    escrow_client.accrue_yield(&oracle_addr, &project_a, &500);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 2500);
    assert_eq!(token_client.balance(&contract_id), 2500);

    // Settle Project A completely
    let deliverable = String::from_str(&env, "ipfs://QmProjectA");
    escrow_client.submit_milestone(&project_a, &0, &deliverable);
    escrow_client.approve_milestone(&project_a, &0, &None);

    // Project A payouts: 1000 to freelancer_a, 350 (70%) to client_a, 150 (30%) to treasury
    assert_eq!(token_client.balance(&freelancer_a), 1000);
    assert_eq!(token_client.balance(&client_a), 350);
    assert_eq!(token_client.balance(&treasury_addr), 150);

    // Project B's 1000 principal remains 100% intact and withdrawable
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 1000);
    assert_eq!(token_client.balance(&contract_id), 1000);

    let deliverable_b = String::from_str(&env, "ipfs://QmProjectB");
    escrow_client.submit_milestone(&project_b, &0, &deliverable_b);
    escrow_client.approve_milestone(&project_b, &0, &None);

    assert_eq!(token_client.balance(&freelancer_b), 1000);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 0);
    assert_eq!(token_client.balance(&contract_id), 0);
}

#[test]
fn test_claim_expired_pending_funds_succeeds_past_deadline_and_grace() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(400);
    amounts.push_back(600);

    env.ledger().set_timestamp(1000);
    let deadline: u64 = 5000;
    let p_id = escrow_client.create_project_with_deadline(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
        &Some(deadline),
    );

    // Freelancer completes milestone 0, then ghosts milestone 1
    let deliverable = String::from_str(&env, "ipfs://QmMilestone0");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);
    escrow_client.approve_milestone(&p_id, &0, &None);
    assert_eq!(token_client.balance(&freelancer_addr), 400);

    // Advance past deadline + 7-day grace period
    env.ledger().set_timestamp(deadline + 7 * 86_400 + 1);
    escrow_client.claim_expired_pending_funds(&p_id);

    assert_eq!(token_client.balance(&client_addr), 600);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 0);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.remaining_amount, 0);
    assert_eq!(project.state, ProjectState::Completed);
}

#[test]
fn test_claim_expired_pending_funds_blocked_before_grace_period() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    env.ledger().set_timestamp(1000);
    let deadline: u64 = 5000;
    let p_id = escrow_client.create_project_with_deadline(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
        &Some(deadline),
    );

    // Exactly at deadline + grace_period (not past it)
    env.ledger().set_timestamp(deadline + 7 * 86_400);
    let res = escrow_client.try_claim_expired_pending_funds(&p_id);
    assert_eq!(res, Err(Ok(EscrowError::GracePeriodNotElapsed)));
}

#[test]
fn test_claim_expired_pending_funds_blocked_when_milestone_submitted() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    env.ledger().set_timestamp(1000);
    let deadline: u64 = 5000;
    let p_id = escrow_client.create_project_with_deadline(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
        &Some(deadline),
    );

    // Freelancer submits deliverable before deadline
    env.ledger().set_timestamp(4000);
    let deliverable = String::from_str(&env, "ipfs://QmSubmittedBeforeDeadline");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);

    // Advance past deadline + grace period — client must still be blocked
    env.ledger().set_timestamp(deadline + 7 * 86_400 + 1);
    let res = escrow_client.try_claim_expired_pending_funds(&p_id);
    assert_eq!(res, Err(Ok(EscrowError::MilestoneSubmittedForReview)));
}

#[test]
fn test_extend_deadline_moves_expiry_forward() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);

    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    env.ledger().set_timestamp(1000);
    let p_id = escrow_client.create_project_with_deadline(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
        &Some(5000),
    );

    // Client extends deadline to 10_000
    escrow_client.extend_deadline(&p_id, &10_000);
    assert_eq!(escrow_client.get_project(&p_id).deadline, Some(10_000));

    // Claiming past old deadline + grace fails
    env.ledger().set_timestamp(5000 + 7 * 86_400 + 1);
    assert!(escrow_client.try_claim_expired_pending_funds(&p_id).is_err());

    // Claiming past new deadline + grace succeeds
    env.ledger().set_timestamp(10_000 + 7 * 86_400 + 1);
    escrow_client.claim_expired_pending_funds(&p_id);
    assert_eq!(token_client.balance(&client_addr), 1000);
}

// -------------------------------------------------------------------------
// Issue #399: exact escrow remainder conservation in dispute settlement
// -------------------------------------------------------------------------

#[test]
fn test_dispute_under_allocation_reverts_and_preserves_balance() {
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

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );
    escrow_client.raise_dispute(&client_addr, &p_id);

    // 300 + 300 < 1000 must revert instead of stranding 400 tokens.
    let res = escrow_client.try_resolve_dispute(&p_id, &300, &300, &None);
    assert_eq!(res, Err(Ok(EscrowError::ResolutionMustMatchRemaining)));

    assert_eq!(token_client.balance(&contract_id), 1000);
    assert_eq!(token_client.balance(&client_addr), 0);
    assert_eq!(token_client.balance(&freelancer_addr), 0);
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Disputed);
    assert_eq!(project.remaining_amount, 1000);

    // An exact split still succeeds and leaves remaining_amount at 0.
    escrow_client.resolve_dispute(&p_id, &400, &600, &None);
    let project_after = escrow_client.get_project(&p_id);
    assert_eq!(project_after.state, ProjectState::Completed);
    assert_eq!(project_after.remaining_amount, 0);
    assert_eq!(token_client.balance(&contract_id), 0);
}

#[test]
fn test_async_ruling_rejects_under_allocation_on_first_vote() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter1 = Address::generate(&env);
    let arbiter2 = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let mut arbiters = Vec::new(&env);
    arbiters.push_back(arbiter1.clone());
    arbiters.push_back(arbiter2.clone());

    let p_id = escrow_client.create_project_multisig(
        &client_addr,
        &Some(freelancer_addr),
        &arbiters,
        &token_contract,
        &amounts,
        &false,
    );
    escrow_client.raise_dispute(&client_addr, &p_id);

    // First vote with under-allocated ruling is rejected immediately.
    let res = escrow_client.try_submit_dispute_ruling(&arbiter1, &p_id, &300, &300, &None);
    assert_eq!(res, Err(Ok(EscrowError::ResolutionMustMatchRemaining)));
    assert!(escrow_client.get_dispute_proposal(&p_id).is_none());

    // Exact split passes and resolves on the second matching vote.
    let first = escrow_client.submit_dispute_ruling(&arbiter1, &p_id, &400, &600, &None);
    assert!(!first);
    let second = escrow_client.submit_dispute_ruling(&arbiter2, &p_id, &400, &600, &None);
    assert!(second);

    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Completed);
    assert_eq!(project.remaining_amount, 0);
    assert_eq!(token_client.balance(&contract_id), 0);
}

// -------------------------------------------------------------------------
// Issue #400: instance/persistent storage TTL extension
// -------------------------------------------------------------------------

#[test]
fn test_extend_project_ttl_keeps_long_running_escrow_alive() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Advance close to the end of the project entry TTL across several steps,
    // refreshing the shorter instance TTL between steps so it does not archive.
    let step = INSTANCE_BUMP_AMOUNT - (INSTANCE_LIFETIME_THRESHOLD / 2);
    for _ in 0..3 {
        env.ledger().with_mut(|ledger| {
            ledger.sequence_number += step;
        });
        escrow_client.set_treasury(&admin_addr);
    }

    let before = env.as_contract(&contract_id, || {
        env.storage().persistent().get_ttl(&DataKey::Project(p_id))
    });
    assert!(before < PROJECT_LIFETIME_THRESHOLD);

    // Permissionless keeper extends the project and instance entries.
    escrow_client.extend_project_ttl(&p_id);

    let after = env.as_contract(&contract_id, || {
        env.storage().persistent().get_ttl(&DataKey::Project(p_id))
    });
    assert!(after >= PROJECT_BUMP_AMOUNT - 1);
    let instance_ttl = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
    assert!(instance_ttl >= INSTANCE_BUMP_AMOUNT - 1);
}

#[test]
fn test_get_project_extends_ttl_and_mutations_extend_instance_ttl() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Advance close to the end of the project entry TTL while refreshing the
    // shorter instance TTL between steps so it does not archive.
    let step = INSTANCE_BUMP_AMOUNT - (INSTANCE_LIFETIME_THRESHOLD / 2);
    for _ in 0..3 {
        env.ledger().with_mut(|ledger| {
            ledger.sequence_number += step;
        });
        escrow_client.set_treasury(&admin_addr);
    }

    // A read through get_project refreshes the project TTL.
    let _project = escrow_client.get_project(&p_id);
    let project_ttl = env.as_contract(&contract_id, || {
        env.storage().persistent().get_ttl(&DataKey::Project(p_id))
    });
    assert!(project_ttl >= PROJECT_BUMP_AMOUNT - 1);

    // A lifecycle mutation also refreshes the instance TTL.
    env.ledger().with_mut(|ledger| {
        ledger.sequence_number += INSTANCE_BUMP_AMOUNT - 15_000;
    });
    let deliverable = String::from_str(&env, "ipfs://QmTtlLifecycle");
    escrow_client.submit_milestone(&p_id, &0, &deliverable);
    let instance_ttl = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
    assert!(instance_ttl >= INSTANCE_BUMP_AMOUNT - 1);
}

#[test]
fn test_extend_project_ttl_unknown_project_returns_error() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let res = escrow_client.try_extend_project_ttl(&99);
    assert_eq!(res, Err(Ok(EscrowError::ProjectNotFound)));
}

#[test]
fn test_singleton_config_keys_use_instance_storage() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &None);
    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    env.as_contract(&contract_id, || {
        assert!(env.storage().instance().has(&DataKey::Admin));
        assert!(env.storage().instance().has(&DataKey::Treasury));
        assert!(env.storage().instance().has(&DataKey::ProjectCount));
        assert!(!env.storage().persistent().has(&DataKey::Admin));
        assert!(!env.storage().persistent().has(&DataKey::ProjectCount));
        assert!(env.storage().persistent().has(&DataKey::Project(p_id)));
    });
}

// -------------------------------------------------------------------------
// Issue #402: mutual cancellation & negotiated partial refund
// -------------------------------------------------------------------------

#[test]
fn test_mutual_cancellation_client_proposed_freelancer_accepted() {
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

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    escrow_client.propose_mutual_cancellation(&client_addr, &p_id, &700, &300);
    let proposal = escrow_client.get_cancellation_proposal(&p_id).unwrap();
    assert_eq!(proposal.proposed_by, client_addr);
    assert_eq!(proposal.client_refund, 700);
    assert_eq!(proposal.freelancer_payout, 300);

    escrow_client.accept_mutual_cancellation(&freelancer_addr, &p_id);

    assert_eq!(token_client.balance(&client_addr), 700);
    assert_eq!(token_client.balance(&freelancer_addr), 300);
    assert_eq!(token_client.balance(&contract_id), 0);
    assert_eq!(escrow_client.get_locked_liability(&token_contract), 0);
    assert!(escrow_client.get_cancellation_proposal(&p_id).is_none());

    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Cancelled);
    assert_eq!(project.remaining_amount, 0);
}

#[test]
fn test_mutual_cancellation_freelancer_proposed_client_accepted_with_yield() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let admin_addr = Address::generate(&env);
    let oracle_addr = Address::generate(&env);
    let treasury_addr = Address::generate(&env);
    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    escrow_client.initialize(&admin_addr, &Some(oracle_addr.clone()));
    escrow_client.set_treasury(&treasury_addr);
    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);

    let p_id = escrow_client.create_project(
        &client_addr,
        &Some(freelancer_addr.clone()),
        &arbiter_addr,
        &token_contract,
        &amounts,
        &true,
    );

    token_admin_client.mint(&oracle_addr, &100);
    escrow_client.accrue_yield(&oracle_addr, &p_id, &100);

    escrow_client.propose_mutual_cancellation(&freelancer_addr, &p_id, &400, &600);
    escrow_client.accept_mutual_cancellation(&client_addr, &p_id);

    // Principal split 400/600 plus 70/30 yield split (70 client, 30 treasury).
    assert_eq!(token_client.balance(&client_addr), 470);
    assert_eq!(token_client.balance(&freelancer_addr), 600);
    assert_eq!(token_client.balance(&treasury_addr), 30);
    assert_eq!(token_client.balance(&contract_id), 0);

    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Cancelled);
    assert_eq!(project.remaining_amount, 0);
}

#[test]
fn test_mutual_cancellation_revoke_and_validation() {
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

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Split must equal remaining_amount.
    let res = escrow_client.try_propose_mutual_cancellation(&client_addr, &p_id, &700, &200);
    assert_eq!(res, Err(Ok(EscrowError::InvalidCancellationSplit)));

    escrow_client.propose_mutual_cancellation(&client_addr, &p_id, &700, &300);

    // Proposer cannot self-accept.
    let self_accept = escrow_client.try_accept_mutual_cancellation(&client_addr, &p_id);
    assert_eq!(self_accept, Err(Ok(EscrowError::CancellationSelfAccept)));

    // Non-proposer cannot revoke.
    let bad_revoke = escrow_client.try_revoke_mutual_cancellation(&freelancer_addr, &p_id);
    assert_eq!(bad_revoke, Err(Ok(EscrowError::CancellationNotProposedByCaller)));

    escrow_client.revoke_mutual_cancellation(&client_addr, &p_id);
    assert!(escrow_client.get_cancellation_proposal(&p_id).is_none());

    // Accepting or revoking a missing proposal fails deterministically.
    let missing_accept = escrow_client.try_accept_mutual_cancellation(&freelancer_addr, &p_id);
    assert_eq!(missing_accept, Err(Ok(EscrowError::CancellationProposalNotFound)));
    let missing_revoke = escrow_client.try_revoke_mutual_cancellation(&client_addr, &p_id);
    assert_eq!(missing_revoke, Err(Ok(EscrowError::CancellationProposalNotFound)));

    // Project remains active with funds intact.
    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.remaining_amount, 1000);
}

#[test]
fn test_atomic_mutual_cancel_requires_both_parties_and_exact_split() {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TrustPayEscrow, ());
    let escrow_client = TrustPayEscrowClient::new(&env, &contract_id);

    let client_addr = Address::generate(&env);
    let freelancer_addr = Address::generate(&env);
    let stranger_addr = Address::generate(&env);
    let arbiter_addr = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token_contract = env.register_stellar_asset_contract_v2(token_admin).address();
    let token_admin_client = token::StellarAssetClient::new(&env, &token_contract);
    let token_client = token::Client::new(&env, &token_contract);

    token_admin_client.mint(&client_addr, &1000);
    let mut amounts = Vec::new(&env);
    amounts.push_back(1000);
    let p_id = escrow_client.lock_escrow(
        &client_addr,
        &freelancer_addr,
        &arbiter_addr,
        &token_contract,
        &amounts,
        &false,
    );

    // Stranger cannot invoke mutual cancellation.
    let res = escrow_client.try_mutual_cancel(&stranger_addr, &p_id, &600, &400);
    assert_eq!(res, Err(Ok(EscrowError::Unauthorized)));

    // Under-allocated split must revert atomically.
    let bad_split = escrow_client.try_mutual_cancel(&client_addr, &p_id, &600, &300);
    assert_eq!(bad_split, Err(Ok(EscrowError::InvalidCancellationSplit)));
    assert_eq!(token_client.balance(&contract_id), 1000);
    assert_eq!(escrow_client.get_project(&p_id).state, ProjectState::Active);

    escrow_client.mutual_cancel(&client_addr, &p_id, &600, &400);
    assert_eq!(token_client.balance(&client_addr), 600);
    assert_eq!(token_client.balance(&freelancer_addr), 400);
    assert_eq!(token_client.balance(&contract_id), 0);

    let project = escrow_client.get_project(&p_id);
    assert_eq!(project.state, ProjectState::Cancelled);
    assert_eq!(project.remaining_amount, 0);
}



#[test]
fn test_milestone_input_validation_returns_contract_errors() {
    let env = Env::default();
    env.mock_all_auths();
    let contract = env.register(TrustPayEscrow, ());
    let escrow = TrustPayEscrowClient::new(&env, &contract);
    let client = Address::generate(&env);
    let freelancer = Some(Address::generate(&env));
    let arbiter = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    token::StellarAssetClient::new(&env, &token).mint(&client, &100);

    assert_eq!(
        escrow.try_create_project(&client, &freelancer, &arbiter, &token, &Vec::new(&env), &false),
        Err(Ok(EscrowError::InvalidTotalAmount))
    );
    let amounts = soroban_sdk::vec![&env, 100];
    let project = escrow.create_project(&client, &freelancer, &arbiter, &token, &amounts, &false);
    escrow.set_sequential_mode(&project, &true);
    let deliverable = String::from_str(&env, "ipfs://milestone");
    let errors = [
        escrow.try_set_milestone_revision_limit(&project, &99, &2),
        escrow.try_submit_milestone(&project, &99, &deliverable),
        escrow.try_request_revision(&project, &99),
        escrow.try_approve_milestone(&project, &99, &None),
        escrow.try_auto_release_milestone(&project, &99, &None),
    ];
    for result in errors {
        assert_eq!(result, Err(Ok(EscrowError::MilestoneNotFound)));
    }

    assert_eq!(
        escrow.try_set_milestone_revision_limit(&project, &0, &11),
        Err(Ok(EscrowError::InvalidRevisionLimit))
    );
    escrow.set_milestone_revision_limit(&project, &0, &10);
    assert_eq!(escrow.get_project(&project).milestones.get(0).unwrap().revisions_remaining, 10);
}

#[test]
fn test_agreed_quote_binds_both_authorizations_to_the_award() {
    use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
    use soroban_sdk::IntoVal;

    let env = Env::default();
    let contract = env.register(TrustPayEscrow, ());
    let escrow = TrustPayEscrowClient::new(&env, &contract);
    let client = Address::generate(&env);
    let freelancer = Address::generate(&env);
    let arbiter = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    env.mock_all_auths();
    token::StellarAssetClient::new(&env, &token).mint(&client, &500);
    let balances = token::Client::new(&env, &token);

    let amounts = soroban_sdk::vec![&env, 100_i128, 200];
    let revisions = soroban_sdk::vec![&env, 0_u32, 10];
    let expires = 1_000_u64;
    let invoke = |amounts: &Vec<i128>| MockAuthInvoke {
        contract: &contract,
        fn_name: "lock_escrow_agreed",
        args: (client.clone(), freelancer.clone(), arbiter.clone(), token.clone(), amounts.clone(), revisions.clone(), false, expires)
            .into_val(&env),
        sub_invokes: &[],
    };
    let transfer = MockAuthInvoke {
        contract: &token,
        fn_name: "transfer",
        args: (&client, &contract, 300_i128).into_val(&env),
        sub_invokes: &[],
    };
    let client_invoke = MockAuthInvoke {
        sub_invokes: &[transfer],
        ..invoke(&amounts)
    };
    let freelancer_invoke = invoke(&amounts);
    let approvals = [
        MockAuth { address: &client, invoke: &client_invoke },
        MockAuth { address: &freelancer, invoke: &freelancer_invoke },
    ];

    env.ledger().with_mut(|ledger| ledger.timestamp = expires + 1);
    let expired = escrow.mock_auths(&approvals).try_lock_escrow_agreed(
        &client, &freelancer, &arbiter, &token, &amounts, &revisions, &false, &expires,
    );
    assert_eq!(expired, Err(Ok(QuoteError::QuoteExpired.into())));

    env.ledger().with_mut(|ledger| ledger.timestamp = expires);
    let altered_amounts = soroban_sdk::vec![&env, 150_i128, 150];
    let updated_client_invoke = invoke(&altered_amounts);
    let altered_approvals = [
        MockAuth { address: &client, invoke: &updated_client_invoke },
        approvals[1].clone(),
    ];
    let different_terms = escrow.mock_auths(&altered_approvals).try_lock_escrow_agreed(
        &client, &freelancer, &arbiter, &token, &altered_amounts, &revisions, &false, &expires,
    );
    assert!(different_terms.is_err(), "{different_terms:?}");
    assert_eq!(balances.balance(&contract), 0);
    assert_eq!(balances.balance(&client), 500);

    let project_id = escrow.mock_auths(&approvals).lock_escrow_agreed(
        &client, &freelancer, &arbiter, &token, &amounts, &revisions, &false, &expires,
    );
    let project = escrow.get_project(&project_id);
    assert_eq!(project_id, 1);
    assert_eq!(project.freelancer, Some(freelancer));
    assert_eq!(project.arbiter, arbiter);
    assert_eq!(project.token, token);
    assert_eq!(project.total_amount, 300);
    for (index, milestone) in project.milestones.iter().enumerate() {
        assert_eq!(Some(milestone.amount), amounts.get(index as u32));
        assert_eq!(Some(milestone.revisions_remaining), revisions.get(index as u32));
    }
    assert_eq!(balances.balance(&contract), 300);
    assert_eq!(balances.balance(&client), 200);
}
