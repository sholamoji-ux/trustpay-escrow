#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, symbol_short, token,
    Address, Env, String, Vec,
};

pub mod blend_adapter;
pub mod retainer;
pub mod staking;
pub use retainer::RetainerSchedule;
pub use staking::{ArbiterBond, ArbiterStakingConfig, UNBONDING_COOLDOWN_SECS};

#[cfg(test)]
mod test;

#[cfg(test)]
mod sequential_test;

#[cfg(test)]
mod issue_tests;

/// TTL thresholds and bump amounts (in ledgers, ~5s per ledger).
/// Stellar Mainnet caps a single entry TTL at 3,110,400 ledgers (~180 days).
pub const INSTANCE_LIFETIME_THRESHOLD: u32 = 17_280; // ~1 day
pub const INSTANCE_BUMP_AMOUNT: u32 = 518_400; // ~30 days
pub const PROJECT_LIFETIME_THRESHOLD: u32 = 34_560; // ~2 days
pub const PROJECT_BUMP_AMOUNT: u32 = 1_555_200; // ~90 days

pub const MAX_BATCH_APPROVALS: u32 = 20;
/// Upper bound for the optional arbiter fee: 500 bps = 5%.
pub const MAX_ARBITER_FEE_BPS: u32 = 500;
pub const MAX_RECIPIENTS: u32 = 10;
pub const BPS_DENOMINATOR: u32 = 10_000;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientShare {
    pub address: Address,
    pub share_bps: u32,
}

pub const MAX_MILESTONE_REVISIONS: u32 = 10;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum EscrowError {
    AlreadyInitialized = 1,
    ProjectNotFound = 2,
    ProjectNotActive = 3,
    ProjectNotDisputed = 4,
    MilestoneNotFound = 5,
    MilestoneNotPending = 6,
    MilestoneNotSubmitted = 7,
    InvalidMilestoneState = 8,
    InvalidMilestoneAmount = 9,
    InvalidTotalAmount = 10,
    InsufficientEscrowBalance = 11,
    InsufficientBalance = 12,
    Unauthorized = 13,
    AdminNotSet = 14,
    OracleNotAuthorized = 15,
    InvalidArbiterPanel = 16,
    ArbitersMustBeDistinct = 17,
    ArbiterNotAuthorized = 18,
    MultisigThresholdEnabled = 19,
    FreelancerNotAssigned = 20,
    FreelancerAlreadyAssigned = 21,
    CannotCancelAssigned = 22,
    EmptyDeliverableHash = 23,
    NoRevisionsRemaining = 24,
    PreviousMilestoneNotApproved = 25,
    TimelockNotExpired = 26,
    DeadlineNotSet = 27,
    DeadlineMustBeFuture = 28,
    DeadlineMustBeLater = 29,
    GracePeriodNotElapsed = 30,
    MilestoneSubmittedForReview = 31,
    NoPendingFunds = 32,
    YieldNotEnabled = 33,
    InvalidYieldAmount = 34,
    InvalidResolutionAmount = 35,
    ResolutionExceedsBalance = 36,
    ResolutionMustMatchRemaining = 37,
    DisputeTimeoutNotElapsed = 38,
    DisputeTimestampNotSet = 39,
    ApprovedArbitersEmpty = 40,
    ArithmeticOverflow = 41,
    TreasuryNotConfigured = 42,
    InvalidCancellationSplit = 43,
    CancellationProposalNotFound = 44,
    CancellationNotProposedByCaller = 45,
    CancellationSelfAccept = 46,
    CancellationCounterpartyUnauthorized = 47,
    NoFundsToRefund = 48,
    AlreadyVoted = 49,
    InvalidRevisionLimit = 50,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum QuoteError {
    InvalidRevisionLimitsLength = 51,
    QuoteExpired = 52,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectState {
    Active,
    Disputed,
    Completed,
    Cancelled,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MilestoneState {
    Pending,
    Submitted,
    InRevision,
    Approved,
    Disputed,
    Resolved,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Milestone {
    pub amount: i128,
    pub state: MilestoneState,
    pub submitted_at: u64,
    pub deliverable_hash: Option<String>,
    pub revisions_remaining: u32,
    /// Bounded history of all deliverable hashes submitted for this milestone.
    pub submission_history: Vec<String>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisputeRulingProposal {
    pub client_amount: i128,
    pub freelancer_amount: i128,
    pub votes: Vec<Address>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CancellationProposal {
    pub proposed_by: Address,
    pub client_refund: i128,
    pub freelancer_payout: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Project {
    pub client: Address,
    pub freelancer: Option<Address>,
    pub arbiter: Address,
    pub token: Address,
    pub total_amount: i128,
    pub remaining_amount: i128,
    pub milestones: Vec<Milestone>,
    pub state: ProjectState,
    pub yield_enabled: bool,
    pub principal_liquid: i128,
    pub principal_blend: i128,
    pub accrued_yield: i128,
    pub arbiters: Vec<Address>,
    pub arbiter_threshold: u32,
    pub dispute_raised_at: u64,
    pub use_global_arbiter_pool: bool,
    pub sequential_milestones: bool,
    pub recipients: Option<Vec<RecipientShare>>,
    /// True when `principal_blend` was actually supplied to a configured pool.
    pub blend_invested: bool,
}

#[contracttype]
pub enum DataKey {
    Project(u64),
    ProjectCount,
    Admin,
    Oracle,
    Treasury,
    ApprovedArbiters,
    DisputeProposal(u64),
    CancellationProposal(u64),
    LockedLiability(Address),
    ArbiterStakingConfig,
    ArbiterBond(Address),
    DisputeVoters(u64),
    ArbiterFeeBps(u64),
    Retainer(u64),
    ClaimablePayout(Address, Address),
    TotalClaimable(Address),
    TokenWhitelistEnabled,
    AllowedTokens,
}

#[contract]
pub struct TrustPayEscrow;

#[contractimpl]
impl TrustPayEscrow {
    pub fn initialize(
        env: Env,
        admin: Address,
        oracle: Option<Address>,
    ) -> Result<(), EscrowError> {
        if Self::get_admin(env.clone()).is_some() {
            return Err(EscrowError::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::Treasury, &admin);
        if let Some(o) = oracle {
            env.storage().instance().set(&DataKey::Oracle, &o);
        }
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn set_admin(env: Env, new_admin: Address) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn set_oracle(env: Env, oracle: Address) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        env.storage().instance().set(&DataKey::Oracle, &oracle);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn get_admin(env: Env) -> Option<Address> {
        env.storage()
            .instance()
            .get(&DataKey::Admin)
            .or_else(|| env.storage().persistent().get(&DataKey::Admin))
    }

    pub fn get_oracle(env: Env) -> Option<Address> {
        env.storage()
            .instance()
            .get(&DataKey::Oracle)
            .or_else(|| env.storage().persistent().get(&DataKey::Oracle))
    }

    pub fn set_treasury(env: Env, treasury: Address) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        env.storage().instance().set(&DataKey::Treasury, &treasury);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn get_treasury(env: Env) -> Option<Address> {
        env.storage()
            .instance()
            .get(&DataKey::Treasury)
            .or_else(|| env.storage().persistent().get(&DataKey::Treasury))
    }

    pub fn set_token_whitelist_enabled(env: Env, enabled: bool) {
        let admin = require_admin(&env).unwrap_or_else(|error| panic_with_error!(&env, error));
        admin.require_auth();
        env.storage()
            .persistent()
            .set(&DataKey::TokenWhitelistEnabled, &enabled);
        env.events().publish(
            (symbol_short!("token"), symbol_short!("wl_toggle")),
            enabled,
        );
    }

    pub fn is_token_whitelist_enabled(env: Env) -> bool {
        env.storage()
            .persistent()
            .get(&DataKey::TokenWhitelistEnabled)
            .unwrap_or(false)
    }

    pub fn add_allowed_token(env: Env, token: Address) {
        let admin = require_admin(&env).unwrap_or_else(|error| panic_with_error!(&env, error));
        admin.require_auth();
        let mut tokens: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::AllowedTokens)
            .unwrap_or_else(|| Vec::new(&env));
        if !tokens.contains(&token) {
            tokens.push_back(token.clone());
            env.storage()
                .persistent()
                .set(&DataKey::AllowedTokens, &tokens);
            env.events()
                .publish((symbol_short!("token"), symbol_short!("allowed")), token);
        }
    }

    pub fn remove_allowed_token(env: Env, token: Address) {
        let admin = require_admin(&env).unwrap_or_else(|error| panic_with_error!(&env, error));
        admin.require_auth();
        let tokens: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::AllowedTokens)
            .unwrap_or_else(|| Vec::new(&env));
        let mut updated = Vec::new(&env);
        for t in tokens.iter() {
            if t != token {
                updated.push_back(t);
            }
        }
        env.storage()
            .persistent()
            .set(&DataKey::AllowedTokens, &updated);
        env.events()
            .publish((symbol_short!("token"), symbol_short!("removed")), token);
    }

    pub fn get_allowed_tokens(env: Env) -> Vec<Address> {
        env.storage()
            .persistent()
            .get(&DataKey::AllowedTokens)
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn is_token_allowed(env: Env, token: Address) -> bool {
        Self::get_allowed_tokens(env).contains(&token)
    }

    pub fn set_approved_arbiters(env: Env, arbiters: Vec<Address>) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        if arbiters.len() == 0 {
            return Err(EscrowError::ApprovedArbitersEmpty);
        }
        env.storage()
            .instance()
            .set(&DataKey::ApprovedArbiters, &arbiters);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn get_approved_arbiters(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::ApprovedArbiters)
            .or_else(|| env.storage().persistent().get(&DataKey::ApprovedArbiters))
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn add_approved_arbiter(env: Env, arbiter: Address) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        let mut list: Vec<Address> = Self::get_approved_arbiters(env.clone());
        for existing in list.iter() {
            if existing == arbiter {
                return Ok(());
            }
        }
        list.push_back(arbiter);
        env.storage()
            .instance()
            .set(&DataKey::ApprovedArbiters, &list);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn remove_approved_arbiter(env: Env, arbiter: Address) -> Result<(), EscrowError> {
        let admin = require_admin(&env)?;
        admin.require_auth();
        let list: Vec<Address> = Self::get_approved_arbiters(env.clone());
        let mut new_list = Vec::new(&env);
        for existing in list.iter() {
            if existing != arbiter {
                new_list.push_back(existing);
            }
        }
        env.storage()
            .instance()
            .set(&DataKey::ApprovedArbiters, &new_list);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn configure_arbiter_staking(
        env: Env,
        stake_token: Address,
        min_arbiter_stake: i128,
        inactivity_slash_bps: u32,
    ) {
        staking::configure_arbiter_staking(
            &env,
            stake_token,
            min_arbiter_stake,
            inactivity_slash_bps,
        );
    }

    pub fn get_arbiter_staking_config(env: Env) -> Option<ArbiterStakingConfig> {
        staking::get_arbiter_staking_config(&env)
    }

    /// Posts collateral stake to register/maintain status in ApprovedArbiters.
    pub fn stake_arbiter(env: Env, arbiter: Address, amount: i128) {
        staking::stake_arbiter(&env, arbiter, amount);
    }

    /// Initiates a 7-day unbonding cooldown and removes the arbiter from ApprovedArbiters.
    /// Blocked while assigned to any unresolved disputed project.
    pub fn request_unstake(env: Env, arbiter: Address) {
        staking::request_unstake(&env, arbiter);
    }

    /// Withdraws staked collateral after the 7-day unbonding cooldown has elapsed
    /// and no unresolved disputes remain assigned.
    pub fn finalize_unstake(env: Env, arbiter: Address) -> i128 {
        staking::finalize_unstake(&env, arbiter)
    }

    /// Returns on-chain staking metadata (bond, active disputes, unbonding unlock, rulings, slashed).
    pub fn get_arbiter_info(env: Env, arbiter: Address) -> Option<ArbiterBond> {
        staking::get_arbiter_info(&env, &arbiter)
    }

    pub fn set_project_arbiters(
        env: Env,
        project_id: u64,
        arbiters: Vec<Address>,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if let Some(ref freelancer) = project.freelancer {
            freelancer.require_auth();
        }
        if arbiters.len() < 2 {
            return Err(EscrowError::InvalidArbiterPanel);
        }
        validate_distinct_addresses(&arbiters)?;
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let old_len = project.arbiters.len();
        if old_len < 2 && project.arbiter_threshold == 1 {
            project.arbiter_threshold = default_arbiter_threshold(arbiters.len());
        }
        validate_arbiter_threshold(project.arbiter_threshold, arbiters.len())?;

        project.arbiters = arbiters.clone();
        if let Some(first) = arbiters.get(0) {
            project.arbiter = first;
        }
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("arbiters")),
            (project_id, arbiters),
        );
        Ok(())
    }

    /// Updates the M-of-N ruling quorum for a project's arbiter panel.
    pub fn set_arbiter_threshold(
        env: Env,
        project_id: u64,
        arbiter_threshold: u32,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if let Some(ref freelancer) = project.freelancer {
            freelancer.require_auth();
        }
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        validate_arbiter_threshold(arbiter_threshold, project.arbiters.len())?;
        project.arbiter_threshold = arbiter_threshold;
        save_project(&env, project_id, &project);
        env.events().publish(
            (symbol_short!("project"), symbol_short!("threshold")),
            (project_id, arbiter_threshold),
        );
        Ok(())
    }

    /// Opts a project into (or out of) the global ApprovedArbiters pool.
    /// When disabled (the default), only the project's own arbiters may rule.
    pub fn set_use_global_arbiter_pool(
        env: Env,
        project_id: u64,
        enabled: bool,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        project.use_global_arbiter_pool = enabled;
        save_project(&env, project_id, &project);
        Ok(())
    }

    /// Enables or disables sequential milestone submission for an active project.
    /// When enabled, milestone `k` cannot be submitted until milestone `k - 1` is approved.
    pub fn set_sequential_mode(
        env: Env,
        project_id: u64,
        enabled: bool,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        project.sequential_milestones = enabled;
        save_project(&env, project_id, &project);
        Ok(())
    }

    pub fn is_authorized_arbiter(
        env: Env,
        project_id: u64,
        arbiter: Address,
    ) -> Result<bool, EscrowError> {
        let project = load_project(&env, project_id)?;
        Ok(check_authorized_arbiter(&env, &project, &arbiter))
    }

    pub fn create_project_multisig(
        env: Env,
        client: Address,
        freelancer: Option<Address>,
        arbiters: Vec<Address>,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
    ) -> Result<u64, EscrowError> {
        let threshold = default_arbiter_threshold(arbiters.len());
        Self::create_multisig_with_threshold(
            env,
            client,
            freelancer,
            arbiters,
            token,
            milestone_amounts,
            yield_enabled,
            threshold,
        )
    }

    /// Creates a multisig project with an explicit M-of-N arbiter ruling quorum.
    pub fn create_multisig_with_threshold(
        env: Env,
        client: Address,
        freelancer: Option<Address>,
        arbiters: Vec<Address>,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
        arbiter_threshold: u32,
    ) -> Result<u64, EscrowError> {
        if arbiters.len() < 2 {
            return Err(EscrowError::InvalidArbiterPanel);
        }
        validate_arbiter_threshold(arbiter_threshold, arbiters.len())?;
        validate_distinct_addresses(&arbiters)?;
        let primary_arbiter = arbiters.get(0).ok_or(EscrowError::InvalidArbiterPanel)?;
        let project_id = Self::create_project(
            env.clone(),
            client,
            freelancer,
            primary_arbiter,
            token,
            milestone_amounts,
            yield_enabled,
        )?;
        let mut project = load_project(&env, project_id)?;
        project.arbiters = arbiters;
        project.arbiter_threshold = arbiter_threshold;
        save_project(&env, project_id, &project);
        Ok(project_id)
    }

    pub fn create_project(
        env: Env,
        client: Address,
        freelancer: Option<Address>,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
    ) -> Result<u64, EscrowError> {
        client.require_auth();
        create_project_with_terms(
            &env,
            client,
            freelancer,
            arbiter,
            token,
            milestone_amounts,
            None,
            yield_enabled,
        )
    }

    /// Creates a project with an optional on-chain deadline timestamp.
    pub fn create_project_with_deadline(
        env: Env,
        client: Address,
        freelancer: Option<Address>,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
        deadline: Option<u64>,
    ) -> Result<u64, EscrowError> {
        if let Some(d) = deadline {
            if d <= env.ledger().timestamp() {
                return Err(EscrowError::DeadlineMustBeFuture);
            }
        }
        let project_id = Self::create_project(
            env.clone(),
            client,
            freelancer,
            arbiter,
            token,
            milestone_amounts,
            yield_enabled,
        )?;
        if deadline.is_some() {
            let mut project = load_project(&env, project_id)?;
            project.deadline = deadline;
            save_project(&env, project_id, &project);
        }
        Ok(project_id)
    }

    /// Sets or extends the on-chain project deadline forward. Only callable by project.client.
    pub fn extend_deadline(
        env: Env,
        project_id: u64,
        new_deadline: u64,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if new_deadline <= env.ledger().timestamp() {
            return Err(EscrowError::DeadlineMustBeFuture);
        }

        if let Some(current_deadline) = project.deadline {
            if new_deadline <= current_deadline {
                return Err(EscrowError::DeadlineMustBeLater);
            }
        }

        project.deadline = Some(new_deadline);
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("deadline")),
            (project_id, new_deadline),
        );
        Ok(())
    }

    /// Allows the client to reclaim remaining unsubmitted Pending milestone funds after
    /// deadline + 7-day grace period, provided no milestone is currently Submitted for review.
    pub fn claim_expired_pending_funds(env: Env, project_id: u64) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }

        let deadline = project.deadline.ok_or(EscrowError::DeadlineNotSet)?;
        let grace_period: u64 = 7 * 24 * 60 * 60; // 7 days in seconds (604,800s)
        let expiry = deadline
            .checked_add(grace_period)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        if env.ledger().timestamp() <= expiry {
            return Err(EscrowError::GracePeriodNotElapsed);
        }

        let mut pending_refund: i128 = 0;
        for m in project.milestones.iter() {
            if m.state == MilestoneState::Submitted {
                return Err(EscrowError::MilestoneSubmittedForReview);
            }
            if m.state == MilestoneState::Pending || m.state == MilestoneState::InRevision {
                pending_refund = pending_refund
                    .checked_add(m.amount)
                    .ok_or(EscrowError::ArithmeticOverflow)?;
            }
        }

        if pending_refund <= 0 || pending_refund > project.remaining_amount {
            return Err(EscrowError::NoPendingFunds);
        }

        project.remaining_amount = project
            .remaining_amount
            .checked_sub(pending_refund)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        withdraw_blend_to_cover(&env, &mut project, pending_refund)?;
        project.state = ProjectState::Completed;

        let mut total_out = pending_refund;
        let mut client_yield = 0;
        let mut platform_yield = 0;
        if project.yield_enabled && project.accrued_yield > 0 {
            (client_yield, platform_yield) = split_70_30(project.accrued_yield)?;
            total_out = total_out
                .checked_add(project.accrued_yield)
                .ok_or(EscrowError::ArithmeticOverflow)?;
            project.accrued_yield = 0;
        }

        sub_locked_liability(&env, &project.token, total_out)?;
        save_project(&env, project_id, &project);
        push_or_escrow_payout(&env, &project.token, &project.client, pending_refund);
        push_or_escrow_payout(&env, &project.token, &project.client, client_yield);
        if platform_yield > 0 {
            let treasury = treasury_recipient(&env)?;
            push_or_escrow_payout(&env, &project.token, &treasury, platform_yield);
        }
        assert_token_solvency(&env, &project.token)?;

        env.events().publish(
            (symbol_short!("project"), symbol_short!("expired")),
            (project_id, pending_refund),
        );
        Ok(())
    }

    /// Appends a newly funded milestone to an active escrow (Issue #403).
    pub fn add_milestone(
        env: Env,
        project_id: u64,
        amount: i128,
        revision_limit: u32,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if amount <= 0 {
            return Err(EscrowError::InvalidMilestoneAmount);
        }

        let new_total = project
            .total_amount
            .checked_add(amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        let new_remaining = project
            .remaining_amount
            .checked_add(amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;

        let token_client = token::Client::new(&env, &project.token);
        token_client.transfer(&project.client, &env.current_contract_address(), &amount);
        add_locked_liability(&env, &project.token, amount)?;

        fund_principal_accounting(&env, &mut project, amount)?;
        project.total_amount = new_total;
        project.remaining_amount = new_remaining;
        let index = project.milestones.len();
        project.milestones.push_back(Milestone {
            amount,
            state: MilestoneState::Pending,
            submitted_at: 0,
            deliverable_hash: None,
            revisions_remaining: revision_limit,
        });

        assert_token_solvency(&env, &project.token)?;
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("added")),
            (project_id, index, amount),
        );
        Ok(())
    }

    /// Tops up an existing Pending or InRevision milestone budget (Issue #403).
    pub fn top_up_milestone(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        additional_amount: i128,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if additional_amount <= 0 {
            return Err(EscrowError::InvalidMilestoneAmount);
        }

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;
        if milestone.state != MilestoneState::Pending
            && milestone.state != MilestoneState::InRevision
        {
            return Err(EscrowError::InvalidMilestoneState);
        }

        let new_milestone_amount = milestone
            .amount
            .checked_add(additional_amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        let new_total = project
            .total_amount
            .checked_add(additional_amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        let new_remaining = project
            .remaining_amount
            .checked_add(additional_amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;

        let token_client = token::Client::new(&env, &project.token);
        token_client.transfer(
            &project.client,
            &env.current_contract_address(),
            &additional_amount,
        );
        add_locked_liability(&env, &project.token, additional_amount)?;

        fund_principal_accounting(&env, &mut project, additional_amount)?;
        milestone.amount = new_milestone_amount;
        project.milestones.set(milestone_index, milestone);
        project.total_amount = new_total;
        project.remaining_amount = new_remaining;

        assert_token_solvency(&env, &project.token)?;
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("topped_up")),
            (project_id, milestone_index, new_milestone_amount),
        );
        Ok(())
    }

    /// Atomic deposit-on-award (Option A): locks funds and binds winning freelancer in one atomic transaction.
    pub fn lock_escrow(
        env: Env,
        client: Address,
        freelancer: Address,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
    ) -> Result<u64, EscrowError> {
        Self::create_project(
            env,
            client,
            Some(freelancer.clone()),
            arbiter,
            token,
            milestone_amounts,
            yield_enabled,
        )
        .unwrap_or_else(|error| panic_with_error!(&env, error));
        let mut project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.freelancer_accepted = true;
        env.storage()
            .persistent()
            .set(&DataKey::Project(project_id), &project);
        project_id
    }

    /// Assigns the winning freelancer to an upfront-funded unassigned project (Option B).
    pub fn assign_freelancer(
        env: Env,
        project_id: u64,
        freelancer: Address,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if project.freelancer.is_some() {
            return Err(EscrowError::FreelancerAlreadyAssigned);
        }

        project.freelancer = Some(freelancer.clone());
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("assigned")),
            (project_id, freelancer),
        );
        Ok(())
    }

    /// Freelancer explicitly accepts an assignment.
    pub fn accept_assignment(env: Env, project_id: u64) {
        let mut project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.client.require_auth();
        if let Some(ref freelancer) = project.freelancer {
            freelancer.require_auth();
        }
        assert!(
            project.state == ProjectState::Active,
            "Project is not active"
        );

        let lead = recipients.get(0).unwrap().address;
        project.freelancer = Some(lead);
        project.recipients = Some(recipients.clone());
        env.storage()
            .persistent()
            .set(&DataKey::Project(project_id), &project);
        env.events().publish(
            (symbol_short!("project"), symbol_short!("accepted")),
            (project_id, freelancer),
        );
    }

    /// Alias for `accept_assignment`.
    pub fn accept_project(env: Env, project_id: u64) {
        Self::accept_assignment(env, project_id);
    }

    /// Freelancer declines an unaccepted assignment, clearing it for reassignment or cancellation.
    pub fn decline_assignment(env: Env, project_id: u64) {
        let mut project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.recipients
    }

    /// Atomic deposit-on-award (Option A): locks funds and binds winning freelancer in one atomic transaction.
    pub fn lock_escrow(
        env: Env,
        client: Address,
        freelancer: Address,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
    ) -> Result<u64, EscrowError> {
        Self::create_project(
            env,
            client,
            Some(freelancer),
            arbiter,
            token,
            milestone_amounts,
            yield_enabled,
        )
    }

    /// Locks a negotiated award using both parties' Soroban authorization for the full invocation.
    pub fn lock_escrow_agreed(
        env: Env,
        client: Address,
        freelancer: Address,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        revision_limits: Vec<u32>,
        yield_enabled: bool,
        quote_expiry: u64,
    ) -> Result<u64, soroban_sdk::Error> {
        client.require_auth();
        freelancer.require_auth();

        if env.ledger().timestamp() > quote_expiry {
            return Err(QuoteError::QuoteExpired.into());
        }
        if revision_limits.len() != milestone_amounts.len() {
            return Err(QuoteError::InvalidRevisionLimitsLength.into());
        }
        if revision_limits
            .iter()
            .any(|limit| limit > MAX_MILESTONE_REVISIONS)
        {
            return Err(EscrowError::InvalidRevisionLimit.into());
        }

        create_project_with_terms(
            &env,
            client,
            Some(freelancer),
            arbiter,
            token,
            milestone_amounts,
            Some(revision_limits),
            yield_enabled,
        )
        .map_err(Into::into)
    }

    /// Assigns the winning freelancer to an upfront-funded unassigned project (Option B).
    pub fn assign_freelancer(
        env: Env,
        project_id: u64,
        freelancer: Address,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if project.freelancer.is_some() {
            return Err(EscrowError::FreelancerAlreadyAssigned);
        }

        project.freelancer = Some(freelancer.clone());
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("unassign")),
            (project_id, freelancer),
        );
    }

    /// Cancels an unassigned project and refunds 100% of deposited escrow funds to the client.
    /// Only callable by the client before any freelancer has been assigned.
    pub fn cancel_unassigned_project(env: Env, project_id: u64) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if project.freelancer.is_some() {
            return Err(EscrowError::CannotCancelAssigned);
        }

        let refund_amount = project.remaining_amount;
        if refund_amount <= 0 {
            return Err(EscrowError::NoFundsToRefund);
        }

        project.remaining_amount = 0;
        withdraw_blend_to_cover(&env, &mut project, refund_amount)?;
        project.state = ProjectState::Completed;

        let yield_refund = project.accrued_yield;
        let total_out = refund_amount
            .checked_add(yield_refund)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        project.accrued_yield = 0;

        sub_locked_liability(&env, &project.token, total_out)?;
        save_project(&env, project_id, &project);
        push_or_escrow_payout(&env, &project.token, &project.client, refund_amount);
        push_or_escrow_payout(&env, &project.token, &project.client, yield_refund);
        assert_token_solvency(&env, &project.token)?;

        env.events().publish(
            (symbol_short!("project"), symbol_short!("cancelled")),
            (project_id, refund_amount),
        );
        Ok(())
    }

    /// Creates a collaborative squad project with basis-point payout splits.
    pub fn create_collaborative_project(
        env: Env,
        client: Address,
        recipients: Vec<RecipientShare>,
        arbiter: Address,
        token: Address,
        milestone_amounts: Vec<i128>,
        yield_enabled: bool,
    ) -> Result<u64, EscrowError> {
        validate_recipients(&env, &recipients)?;
        let lead = recipients.get(0).ok_or(EscrowError::InvalidMilestoneAmount)?.address;
        let project_id = Self::create_project(
            env.clone(),
            client,
            Some(lead),
            arbiter,
            token,
            milestone_amounts,
            yield_enabled,
        )?;
        let mut project = load_project(&env, project_id)?;
        project.recipients = Some(recipients.clone());
        save_project(&env, project_id, &project);
        env.events().publish(
            (symbol_short!("project"), symbol_short!("squad")),
            (project_id, recipients),
        );
        Ok(project_id)
    }

    pub fn set_project_recipients(
        env: Env,
        project_id: u64,
        recipients: Vec<RecipientShare>,
    ) -> Result<(), EscrowError> {
        validate_recipients(&env, &recipients)?;
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if let Some(ref freelancer) = project.freelancer {
            freelancer.require_auth();
        }
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let lead = recipients.get(0).ok_or(EscrowError::InvalidMilestoneAmount)?.address;
        project.freelancer = Some(lead);
        project.recipients = Some(recipients.clone());
        save_project(&env, project_id, &project);
        env.events().publish(
            (symbol_short!("project"), symbol_short!("squad")),
            (project_id, recipients),
        );
        Ok(())
    }

    pub fn get_project_recipients(
        env: Env,
        project_id: u64,
    ) -> Result<Option<Vec<RecipientShare>>, EscrowError> {
        Ok(load_project(&env, project_id)?.recipients)
    }

    // ---------------------------------------------------------------------
    // Mutual cancellation & negotiated partial refund (Issue #402)
    // ---------------------------------------------------------------------

    /// Proposes a mutual cancellation with an agreed split of `remaining_amount`.
    /// Either the assigned client or freelancer may propose.
    pub fn propose_mutual_cancellation(
        env: Env,
        proposer: Address,
        project_id: u64,
        client_refund: i128,
        freelancer_payout: i128,
    ) -> Result<(), EscrowError> {
        proposer.require_auth();
        let project = load_project(&env, project_id)?;
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let freelancer = project
            .freelancer
            .clone()
            .ok_or(EscrowError::FreelancerNotAssigned)?;
        if proposer != project.client && proposer != freelancer {
            return Err(EscrowError::Unauthorized);
        }
        validate_cancellation_split(&project, client_refund, freelancer_payout)?;

        let proposal = CancellationProposal {
            proposed_by: proposer.clone(),
            client_refund,
            freelancer_payout,
        };
        let key = DataKey::CancellationProposal(project_id);
        env.storage().persistent().set(&key, &proposal);
        extend_proposal_ttl(&env, &key);
        extend_instance_ttl(&env);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("canc_prop")),
            (project_id, proposer),
        );
        Ok(())
    }

    /// Accepts a pending mutual cancellation proposal as the counterparty.
    pub fn accept_mutual_cancellation(
        env: Env,
        accepter: Address,
        project_id: u64,
    ) -> Result<(), EscrowError> {
        accepter.require_auth();
        let mut project = load_project(&env, project_id)?;
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let freelancer = project
            .freelancer
            .clone()
            .ok_or(EscrowError::FreelancerNotAssigned)?;
        let proposal: CancellationProposal = env
            .storage()
            .persistent()
            .get(&DataKey::CancellationProposal(project_id))
            .ok_or(EscrowError::CancellationProposalNotFound)?;

        if proposal.proposed_by == accepter {
            return Err(EscrowError::CancellationSelfAccept);
        }
        let is_counterparty = (proposal.proposed_by == project.client && accepter == freelancer)
            || (proposal.proposed_by == freelancer && accepter == project.client);
        if !is_counterparty {
            return Err(EscrowError::CancellationCounterpartyUnauthorized);
        }
        validate_cancellation_split(&project, proposal.client_refund, proposal.freelancer_payout)?;

        execute_mutual_cancellation(
            &env,
            &mut project,
            project_id,
            proposal.client_refund,
            proposal.freelancer_payout,
            &freelancer,
        )
    }

    /// Revokes an unaccepted mutual cancellation proposal. Only the proposer may revoke.
    pub fn revoke_mutual_cancellation(
        env: Env,
        proposer: Address,
        project_id: u64,
    ) -> Result<(), EscrowError> {
        proposer.require_auth();
        let _project = load_project(&env, project_id)?;
        let proposal: CancellationProposal = env
            .storage()
            .persistent()
            .get(&DataKey::CancellationProposal(project_id))
            .ok_or(EscrowError::CancellationProposalNotFound)?;
        if proposal.proposed_by != proposer {
            return Err(EscrowError::CancellationNotProposedByCaller);
        }
        env.storage()
            .persistent()
            .remove(&DataKey::CancellationProposal(project_id));

        env.events().publish(
            (symbol_short!("project"), symbol_short!("canc_rev")),
            (project_id, proposer),
        );
        Ok(())
    }

    /// Atomic single-transaction mutual cancellation. Both client and freelancer must authorize.
    /// `caller` must be one of the two parties.
    pub fn mutual_cancel(
        env: Env,
        caller: Address,
        project_id: u64,
        client_refund: i128,
        freelancer_payout: i128,
    ) -> Result<(), EscrowError> {
        caller.require_auth();
        let mut project = load_project(&env, project_id)?;
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let freelancer = project
            .freelancer
            .clone()
            .ok_or(EscrowError::FreelancerNotAssigned)?;
        if caller != project.client && caller != freelancer {
            return Err(EscrowError::Unauthorized);
        }
        // Dual authorization: both counterparties sign off on the split.
        project.client.require_auth();
        freelancer.require_auth();
        validate_cancellation_split(&project, client_refund, freelancer_payout)?;

        execute_mutual_cancellation(
            &env,
            &mut project,
            project_id,
            client_refund,
            freelancer_payout,
            &freelancer,
        )
    }

    pub fn get_cancellation_proposal(env: Env, project_id: u64) -> Option<CancellationProposal> {
        env.storage()
            .persistent()
            .get(&DataKey::CancellationProposal(project_id))
    }

    pub fn get_project(env: Env, project_id: u64) -> Result<Project, EscrowError> {
        let project = load_project(&env, project_id)?;
        extend_project_ttl_internal(&env, project_id);
        extend_instance_ttl(&env);
        Ok(project)
    }

    /// Permissionless TTL extension for long-running escrow projects.
    pub fn extend_project_ttl(env: Env, project_id: u64) -> Result<(), EscrowError> {
        if !env
            .storage()
            .persistent()
            .has(&DataKey::Project(project_id))
        {
            return Err(EscrowError::ProjectNotFound);
        }
        extend_project_ttl_internal(&env, project_id);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn get_locked_liability(env: Env, token: Address) -> i128 {
        get_locked_liability(&env, &token)
    }

    pub fn get_claimable_payout(env: Env, recipient: Address, token: Address) -> i128 {
        get_claimable_payout(&env, &recipient, &token)
    }

    pub fn get_total_claimable(env: Env, token: Address) -> i128 {
        get_total_claimable(&env, &token)
    }

    /// Withdraws an escrowed pull-fallback payout credited when a direct push transfer failed
    /// (e.g. due to a frozen account, revoked authorization, or missing trustline on a regulated SAC).
    /// Requires `recipient.require_auth()`. Optionally routes funds to `alternate_destination`.
    pub fn claim_pending_payout(
        env: Env,
        recipient: Address,
        token: Address,
        alternate_destination: Option<Address>,
    ) -> i128 {
        recipient.require_auth();

        let amount = get_claimable_payout(&env, &recipient, &token);
        assert!(amount > 0, "No claimable payout found");

        let destination = alternate_destination.unwrap_or_else(|| recipient.clone());

        // Checks-effects-interactions: clear storage liabilities before external token transfer
        env.storage()
            .persistent()
            .remove(&DataKey::ClaimablePayout(recipient.clone(), token.clone()));
        sub_total_claimable(&env, &token, amount);

        let token_client = token::Client::new(&env, &token);
        token_client.transfer(&env.current_contract_address(), &destination, &amount);

        assert_token_solvency(&env, &token).unwrap_or_else(|error| panic_with_error!(&env, error));

        env.events().publish(
            (symbol_short!("payout"), symbol_short!("claimed")),
            (recipient, destination, token, amount),
        );

        amount
    }

    pub fn accrue_yield(
        env: Env,
        caller: Address,
        project_id: u64,
        yield_amount: i128,
    ) -> Result<(), EscrowError> {
        caller.require_auth();
        if yield_amount <= 0 {
            return Err(EscrowError::InvalidYieldAmount);
        }

        let admin_opt = Self::get_admin(env.clone());
        let oracle_opt = Self::get_oracle(env.clone());

        let mut project = load_project(&env, project_id)?;

        let is_oracle = oracle_opt.as_ref().map_or(false, |o| o == &caller);
        let is_admin = admin_opt.as_ref().map_or(false, |a| a == &caller);

        if !(is_oracle || (oracle_opt.is_none() && is_admin)) {
            return Err(EscrowError::OracleNotAuthorized);
        }
        if !project.yield_enabled {
            return Err(EscrowError::YieldNotEnabled);
        }
        if project.state != ProjectState::Active && project.state != ProjectState::Disputed {
            return Err(EscrowError::ProjectNotActive);
        }

        let token_client = token::Client::new(&env, &project.token);
        token_client.transfer(&caller, &env.current_contract_address(), &yield_amount);

        project.accrued_yield = project
            .accrued_yield
            .checked_add(yield_amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        add_locked_liability(&env, &project.token, yield_amount)?;
        assert_token_solvency(&env, &project.token)?;
        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("yield"), symbol_short!("accrued")),
            (project_id, yield_amount),
        );
        Ok(())
    }

    pub fn set_milestone_revision_limit(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        revision_limit: u32,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;
        if milestone.state != MilestoneState::Pending {
            return Err(EscrowError::MilestoneNotPending);
        }
        if revision_limit > MAX_MILESTONE_REVISIONS {
            return Err(EscrowError::InvalidRevisionLimit);
        }
        milestone.revisions_remaining = revision_limit;
        project.milestones.set(milestone_index, milestone);
        save_project(&env, project_id, &project);
        Ok(())
    }

    pub fn submit_milestone(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        deliverable_hash: String,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;

        let freelancer = project
            .freelancer
            .clone()
            .ok_or(EscrowError::FreelancerNotAssigned)?;
        freelancer.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }
        if deliverable_hash.len() == 0 {
            return Err(EscrowError::EmptyDeliverableHash);
        }

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;

        if project.sequential_milestones && milestone_index > 0 {
            let previous = project
                .milestones
                .get(milestone_index - 1)
                .ok_or(EscrowError::MilestoneNotFound)?;
            if previous.state != MilestoneState::Approved {
                return Err(EscrowError::PreviousMilestoneNotApproved);
            }
        }

        if milestone.state != MilestoneState::Pending
            && milestone.state != MilestoneState::InRevision
        {
            return Err(EscrowError::MilestoneNotPending);
        }

        milestone.state = MilestoneState::Submitted;
        milestone.submitted_at = env.ledger().timestamp();
        milestone.deliverable_hash = Some(deliverable_hash.clone());
        // Bounded history: keep the most recent MAX_SUBMISSION_HISTORY hashes.
        if milestone.submission_history.len() >= MAX_SUBMISSION_HISTORY {
            milestone.submission_history.pop_front();
        }
        milestone.submission_history.push_back(deliverable_hash);
        project.milestones.set(milestone_index, milestone);

        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("submitted")),
            (project_id, milestone_index, env.ledger().timestamp()),
        );
        Ok(())
    }

    pub fn request_revision(
        env: Env,
        project_id: u64,
        milestone_index: u32,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;

        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;
        if milestone.state != MilestoneState::Submitted {
            return Err(EscrowError::MilestoneNotSubmitted);
        }
        if milestone.revisions_remaining == 0 {
            return Err(EscrowError::NoRevisionsRemaining);
        }

        milestone.revisions_remaining = milestone
            .revisions_remaining
            .checked_sub(1)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        milestone.state = MilestoneState::InRevision;
        milestone.submitted_at = 0; // Resets 7-day auto-release timelock
        project.milestones.set(milestone_index, milestone.clone());

        save_project(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("revision")),
            (project_id, milestone_index, milestone.revisions_remaining),
        );
        Ok(())
    }

    pub fn approve_milestone(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        _platform: Option<Address>,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;

        project.client.require_auth();
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;
        if milestone.state != MilestoneState::Submitted {
            return Err(EscrowError::MilestoneNotSubmitted);
        }

        milestone.state = MilestoneState::Approved;
        project.milestones.set(milestone_index, milestone.clone());

        // Invariant guard: update remaining escrowed funds
        if project.remaining_amount < milestone.amount {
            return Err(EscrowError::InsufficientEscrowBalance);
        }
        project.remaining_amount = project
            .remaining_amount
            .checked_sub(milestone.amount)
            .ok_or(EscrowError::InsufficientEscrowBalance)?;
        withdraw_blend_to_cover(&env, &mut project, milestone.amount)?;

        settle_milestone(&env, project_id, &mut project, milestone.amount)?;

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("approved")),
            (project_id, milestone_index),
        );
        Ok(())
    }

    /// Releases part of a Submitted milestone and moves the remainder to InRevision.
    pub fn approve_partial_milestone(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        release_amount: i128,
    ) {
        let mut project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();

        project.client.require_auth();
        assert!(
            project.state == ProjectState::Active,
            "Project is not active"
        );

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .unwrap_or_else(|| panic_with_error!(&env, EscrowError::MilestoneNotFound));
        assert!(
            milestone.state == MilestoneState::Submitted,
            "Milestone not submitted"
        );
        assert!(
            release_amount > 0 && release_amount < milestone.amount,
            "Partial release must be between 0 and the milestone amount"
        );

        milestone.amount = milestone
            .amount
            .checked_sub(release_amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        milestone.state = MilestoneState::InRevision;
        milestone.submitted_at = 0;
        project.milestones.set(milestone_index, milestone);

        assert!(
            project.remaining_amount >= release_amount,
            "Insufficient escrow balance"
        );
        project.remaining_amount = project
            .remaining_amount
            .checked_sub(release_amount)
            .expect("Remaining balance underflow");

        sub_locked_liability(&env, &project.token, release_amount)
            .unwrap_or_else(|error| panic_with_error!(&env, error));
        save_project(&env, project_id, &project);
        distribute_freelancer_payout(&env, project_id, &project, release_amount);
        assert_token_solvency(&env, &project.token)
            .unwrap_or_else(|error| panic_with_error!(&env, error));

        env.events().publish(
            (symbol_short!("milestone"), symbol_short!("part_app")),
            (project_id, milestone_index, release_amount),
        );
        Ok(())
    }

    /// Atomically approves and settles up to `MAX_BATCH_APPROVALS` (20) submitted milestones
    /// across one or multiple projects owned by `client` in a single transaction.
    /// Coalesces storage reads/writes and payouts per project while emitting individual
    /// `("milestone", "approved")` events for indexer compatibility.
    pub fn batch_approve_milestones(env: Env, client: Address, approvals: Vec<(u64, u32)>) -> u32 {
        client.require_auth();
        let count = approvals.len();
        if count == 0 || count > MAX_BATCH_APPROVALS {
            return Err(EscrowError::InvalidMilestoneState);
        }
        for i in 0..count {
            let item_i = approvals.get(i).ok_or(EscrowError::MilestoneNotFound)?;
            for j in (i + 1)..count {
                if approvals.get(j) == Some(item_i.clone()) {
                    return Err(EscrowError::InvalidMilestoneState);
                }
            }
        }

        for project_id in unique_projects.iter() {
            let mut project: Project = env
                .storage()
                .persistent()
                .get(&DataKey::Project(project_id))
                .expect("Project not found");

            assert!(project.client == client, "Caller is not the project client");
            assert!(
                project.state == ProjectState::Active,
                "Project is not active"
            );

            let freelancer = project
                .freelancer
                .clone()
                .expect("Freelancer not assigned yet");

            let mut project_payout: i128 = 0;
            let mut approved_indices: Vec<u32> = Vec::new(&env);

            for item in approvals.iter() {
                let (pid, milestone_index) = item;
                if pid != project_id {
                    continue;
                }
                let mut milestone = project
                    .milestones
                    .get(milestone_index)
                    .expect("Invalid milestone index");
                assert!(
                    milestone.state == MilestoneState::Submitted,
                    "Milestone not submitted"
                );

                milestone.state = MilestoneState::Approved;
                project.milestones.set(milestone_index, milestone.clone());

                assert!(
                    project.remaining_amount >= milestone.amount,
                    "Insufficient escrow balance"
                );
                project.remaining_amount = project
                    .remaining_amount
                    .checked_sub(milestone.amount)
                    .expect("Remaining balance underflow");

                project_payout = project_payout
                    .checked_add(milestone.amount)
                    .expect("Batch payout overflow");
                approved_indices.push_back(milestone_index);
            }

            let mut total_out = project_payout;
            let mut client_yield_out: i128 = 0;
            let mut platform_yield_out: i128 = 0;

            // Check if all milestones on this project are now approved and settle yield
            let mut all_completed = true;
            for m in project.milestones.iter() {
                if m.state != MilestoneState::Approved {
                    all_completed = false;
                    break;
                }
            }
            if all_completed {
                project.state = ProjectState::Completed;

                if project.yield_enabled && project.accrued_yield > 0 {
                    let (client_yield, platform_yield) = split_70_30(project.accrued_yield)
                        .unwrap_or_else(|error| panic_with_error!(&env, error));
                    client_yield_out = client_yield;
                    platform_yield_out = platform_yield;
                    total_out = total_out
                        .checked_add(project.accrued_yield)
                        .expect("Total out overflow");
                    project.accrued_yield = 0;
                }
            }

            // Checks-Effects-Interactions: persist state & liability updates before external transfers
            sub_locked_liability(&env, &project.token, total_out)
                .unwrap_or_else(|error| panic_with_error!(&env, error));
            env.storage()
                .persistent()
                .set(&DataKey::Project(project_id), &project);

            let token_client = token::Client::new(&env, &project.token);
            token_client.transfer(
                &env.current_contract_address(),
                &freelancer,
                &project_payout,
            );
            if client_yield_out > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &project.client,
                    &client_yield_out,
                );
            }
            if platform_yield_out > 0 {
                let platform_recipient =
                    treasury_recipient(&env).unwrap_or_else(|error| panic_with_error!(&env, error));
                token_client.transfer(
                    &env.current_contract_address(),
                    &platform_recipient,
                    &platform_yield_out,
                );
            }

            assert_token_solvency(&env, &project.token)
                .unwrap_or_else(|error| panic_with_error!(&env, error));

            // Emit standard ("milestone", "approved") events for every item for indexer parity
            for milestone_index in approved_indices.iter() {
                env.events().publish(
                    (symbol_short!("milestone"), symbol_short!("approved")),
                    (project_id, milestone_index),
                );
            }
            Self::approve_milestone(env.clone(), project_id, milestone_index, None)?;
        }
        Ok(count)
    }

    /// Automatically releases milestone escrow funds to the freelancer once the 7-day review timelock expires.
    /// Can be executed by the freelancer, a platform relayer, or any caller without requiring client authorization.
    pub fn auto_release_milestone(
        env: Env,
        project_id: u64,
        milestone_index: u32,
        _platform: Option<Address>,
    ) -> Result<(), EscrowError> {
        let mut project = load_project(&env, project_id)?;
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }

        let mut milestone = project
            .milestones
            .get(milestone_index)
            .ok_or(EscrowError::MilestoneNotFound)?;
        if milestone.state != MilestoneState::Submitted {
            return Err(EscrowError::MilestoneNotSubmitted);
        }

        let now = env.ledger().timestamp();
        let auto_release_delay: u64 = if project.review_period_secs == 0 {
            DEFAULT_REVIEW_PERIOD_SECS
        } else {
            project.review_period_secs
        };
        let release_at = milestone
            .submitted_at
            .checked_add(auto_release_delay)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        if now < release_at {
            return Err(EscrowError::TimelockNotExpired);
        }

        milestone.state = MilestoneState::Approved;
        project.milestones.set(milestone_index, milestone.clone());

        // Invariant guard: update remaining escrowed funds
        if project.remaining_amount < milestone.amount {
            return Err(EscrowError::InsufficientEscrowBalance);
        }
        project.remaining_amount = project
            .remaining_amount
            .checked_sub(milestone.amount)
            .ok_or(EscrowError::InsufficientEscrowBalance)?;
        withdraw_blend_to_cover(&env, &mut project, milestone.amount)?;

        settle_milestone(&env, project_id, &mut project, milestone.amount)?;

    pub fn get_arbiter_fee_bps(env: Env, project_id: u64) -> u32 {
        env.storage()
            .persistent()
            .get(&DataKey::ArbiterFeeBps(project_id))
            .unwrap_or(0)
    }

    /// Creates a recurring retainer and locks `rate_per_epoch * initial_epochs` up front.
    pub fn create_retainer(
        env: Env,
        client: Address,
        freelancer: Address,
        arbiter: Address,
        token: Address,
        rate_per_epoch: i128,
        epoch_duration_secs: u64,
        initial_epochs: u32,
    ) -> u64 {
        retainer::create_retainer(
            &env,
            client,
            freelancer,
            arbiter,
            token,
            rate_per_epoch,
            epoch_duration_secs,
            initial_epochs,
        )
    }

    /// Client tops up additional future epochs on an active retainer.
    pub fn fund_retainer_epochs(env: Env, project_id: u64, additional_epochs: u32) {
        retainer::fund_retainer_epochs(&env, project_id, additional_epochs)
    }

    /// Freelancer claims all elapsed, funded, unclaimed epochs. Frozen while disputed.
    pub fn claim_retainer_epoch(env: Env, project_id: u64) -> i128 {
        retainer::claim_retainer_epoch(&env, project_id)
    }

    /// Client ends the retainer: earned pro-rata goes to the freelancer, the rest is refunded.
    pub fn terminate_retainer(env: Env, project_id: u64) -> (i128, i128) {
        retainer::terminate_retainer(&env, project_id)
    }

    pub fn get_retainer(env: Env, project_id: u64) -> Option<RetainerSchedule> {
        retainer::get_retainer(&env, project_id)
    }

    pub fn raise_dispute(env: Env, caller: Address, project_id: u64) -> Result<(), EscrowError> {
        caller.require_auth();
        let mut project = load_project(&env, project_id)?;

        let is_client = caller == project.client;
        let is_freelancer = project.freelancer.as_ref().map_or(false, |f| *f == caller);
        if !(is_client || is_freelancer) {
            return Err(EscrowError::Unauthorized);
        }
        if project.state != ProjectState::Active {
            return Err(EscrowError::ProjectNotActive);
        }

        project.state = ProjectState::Disputed;
        project.dispute_raised_at = env.ledger().timestamp();
        save_project(&env, project_id, &project);
        staking::on_dispute_raised(&env, &project);

        env.events().publish(
            (symbol_short!("project"), symbol_short!("disputed")),
            (project_id, caller),
        );
        Ok(())
    }

    /// Sets the optional arbiter fee (in bps, capped at `MAX_ARBITER_FEE_BPS`) paid only on active
    /// arbiter rulings. Requires client auth, plus the freelancer's co-signature once assigned.
    pub fn set_arbiter_fee_bps(env: Env, project_id: u64, fee_bps: u32) {
        let project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.client.require_auth();
        if let Some(ref freelancer) = project.freelancer {
            freelancer.require_auth();
        }
        assert!(
            project.state == ProjectState::Active,
            "Project is not active"
        );
        assert!(
            fee_bps <= MAX_ARBITER_FEE_BPS,
            "Arbiter fee exceeds 500 bps cap"
        );
        env.storage()
            .persistent()
            .set(&DataKey::ArbiterFeeBps(project_id), &fee_bps);
    }

    pub fn get_arbiter_fee_bps(env: Env, project_id: u64) -> u32 {
        env.storage()
            .persistent()
            .get(&DataKey::ArbiterFeeBps(project_id))
            .unwrap_or(0)
    }

    pub fn resolve_dispute(
        env: Env,
        project_id: u64,
        client_amount: i128,
        freelancer_amount: i128,
        platform: Option<Address>,
    ) -> Result<(), EscrowError> {
        let project = load_project(&env, project_id)?;

        if project.arbiters.len() > 1 {
            return Err(EscrowError::MultisigThresholdEnabled);
        }

        project.arbiter.require_auth();
        execute_dispute_settlement(
            &env,
            project_id,
            client_amount,
            freelancer_amount,
            platform,
            &ruling_arbiters,
        )?;
        staking::on_dispute_resolved_by_arbiters(&env, project_id, &project, &ruling_arbiters);
        Ok(())
    }

    /// Multi-signature dispute resolution: requires at least `arbiter_threshold`
    /// distinct authorized arbiters to authorize the ruling.
    pub fn resolve_dispute_multisig(
        env: Env,
        project_id: u64,
        signers: Vec<Address>,
        client_amount: i128,
        freelancer_amount: i128,
        platform: Option<Address>,
    ) -> Result<(), EscrowError> {
        let project = load_project(&env, project_id)?;
        if project.state != ProjectState::Disputed {
            return Err(EscrowError::ProjectNotDisputed);
        }
        let threshold = project.arbiter_threshold.max(1);
        if signers.len() < threshold {
            return Err(EscrowError::InvalidArbiterPanel);
        }

        for i in 0..signers.len() {
            let signer = signers.get(i).ok_or(EscrowError::ArbiterNotAuthorized)?;
            for j in (i + 1)..signers.len() {
                if signers.get(j) == Some(signer.clone()) {
                    return Err(EscrowError::ArbitersMustBeDistinct);
                }
            }
            signer.require_auth();
            if !check_authorized_arbiter(&env, &project, &signer) {
                return Err(EscrowError::ArbiterNotAuthorized);
            }
        }

        execute_dispute_settlement(
            &env,
            project_id,
            client_amount,
            freelancer_amount,
            platform,
            &ruling_arbiters,
        )?;
        staking::on_dispute_resolved_by_arbiters(&env, project_id, &project, &ruling_arbiters);
        Ok(())
    }

    /// Asynchronous multi-arbiter voting: arbiters submit their vote on the settlement split.
    /// When 2 distinct arbiters vote for the exact same split, the dispute is automatically resolved.
    pub fn submit_dispute_ruling(
        env: Env,
        arbiter: Address,
        project_id: u64,
        client_amount: i128,
        freelancer_amount: i128,
        platform: Option<Address>,
    ) -> Result<bool, EscrowError> {
        arbiter.require_auth();

        let project = load_project(&env, project_id)?;
        if project.state != ProjectState::Disputed {
            return Err(EscrowError::ProjectNotDisputed);
        }
        if !check_authorized_arbiter(&env, &project, &arbiter) {
            return Err(EscrowError::ArbiterNotAuthorized);
        }

        // Reject invalid or under-allocated rulings before storing the first vote.
        validate_dispute_resolution(&project, client_amount, freelancer_amount)?;
        staking::record_dispute_voter(&env, project_id, &arbiter);

        let existing_proposal_opt: Option<DisputeRulingProposal> = env
            .storage()
            .persistent()
            .get(&DataKey::DisputeProposal(project_id));

        if let Some(mut proposal) = existing_proposal_opt {
            if proposal.client_amount == client_amount
                && proposal.freelancer_amount == freelancer_amount
            {
                for voter in proposal.votes.iter() {
                    if voter == arbiter {
                        return Err(EscrowError::AlreadyVoted);
                    }
                }
                proposal.votes.push_back(arbiter);

                let threshold = project.arbiter_threshold.max(1);
                if proposal.votes.len() >= threshold {
                    execute_dispute_settlement(
                        &env,
                        project_id,
                        client_amount,
                        freelancer_amount,
                        platform,
                        &proposal.votes,
                    )?;
                    staking::on_dispute_resolved_by_arbiters(
                        &env,
                        project_id,
                        &project,
                        &proposal.votes,
                    );
                    return Ok(true);
                } else {
                    let key = DataKey::DisputeProposal(project_id);
                    env.storage().persistent().set(&key, &proposal);
                    extend_proposal_ttl(&env, &key);
                    return Ok(false);
                }
            } else {
                let mut votes = Vec::new(&env);
                votes.push_back(arbiter);
                let new_proposal = DisputeRulingProposal {
                    client_amount,
                    freelancer_amount,
                    votes,
                };
                let key = DataKey::DisputeProposal(project_id);
                env.storage().persistent().set(&key, &new_proposal);
                extend_proposal_ttl(&env, &key);
                return Ok(false);
            }
        } else {
            let mut votes = Vec::new(&env);
            votes.push_back(arbiter);
            let new_proposal = DisputeRulingProposal {
                client_amount,
                freelancer_amount,
                votes,
            };
            let key = DataKey::DisputeProposal(project_id);
            env.storage().persistent().set(&key, &new_proposal);
            extend_proposal_ttl(&env, &key);
            return Ok(false);
        }
    }

    pub fn get_dispute_proposal(env: Env, project_id: u64) -> Option<DisputeRulingProposal> {
        env.storage()
            .persistent()
            .get(&DataKey::DisputeProposal(project_id))
    }

    /// Returns a disputed project to Active when both parties agree.
    pub fn resume_disputed_project(env: Env, project_id: u64) {
        let mut project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.client.require_auth();
        let freelancer = project
            .freelancer
            .clone()
            .expect("Freelancer not assigned yet");
        freelancer.require_auth();
        assert!(
            project.state == ProjectState::Disputed,
            "Project is not disputed"
        );

        project.state = ProjectState::Active;
        project.dispute_raised_at = 0;
        env.storage()
            .persistent()
            .set(&DataKey::Project(project_id), &project);
        env.storage()
            .persistent()
            .remove(&DataKey::DisputeProposal(project_id));

        // Release arbiter dispute locks without crediting any ruling.
        staking::on_dispute_resolved_by_arbiters(&env, project_id, &project, &Vec::new(&env));

        env.events().publish(
            (symbol_short!("project"), symbol_short!("resumed")),
            (project_id,),
        );
    }

    /// Settles a disputed escrow by mutual agreement of client and freelancer.
    pub fn settle_dispute_mutually(
        env: Env,
        project_id: u64,
        client_amount: i128,
        freelancer_amount: i128,
    ) {
        let project: Project = env
            .storage()
            .persistent()
            .get(&DataKey::Project(project_id))
            .unwrap();
        project.client.require_auth();
        let freelancer = project
            .freelancer
            .clone()
            .expect("Freelancer not assigned yet");
        freelancer.require_auth();
        assert!(
            project.state == ProjectState::Disputed,
            "Project is not disputed"
        );

        let total = client_amount
            .checked_add(freelancer_amount)
            .expect("Resolution amount overflow");
        assert!(
            total == project.remaining_amount,
            "Settlement must equal remaining amount"
        );

        execute_dispute_settlement(
            &env,
            project_id,
            client_amount,
            freelancer_amount,
            None,
            &Vec::new(&env),
        )
        .unwrap_or_else(|error| panic_with_error!(&env, error));
        staking::on_dispute_resolved_by_arbiters(&env, project_id, &project, &Vec::new(&env));
    }

    /// 14-day inactivity timeout: if arbiters fail to rule within 14 days of raise_dispute,
    /// allows any party (client, freelancer, or relayer) to resolve the dispute by safely refunding
    /// 50/50 or defaulting to a 100% client refund.
    pub fn resolve_dispute_timeout(
        env: Env,
        project_id: u64,
        split_50_50: bool,
        platform: Option<Address>,
    ) -> Result<(), EscrowError> {
        let project = load_project(&env, project_id)?;
        if project.state != ProjectState::Disputed {
            return Err(EscrowError::ProjectNotDisputed);
        }
        if project.dispute_raised_at == 0 {
            return Err(EscrowError::DisputeTimestampNotSet);
        }

        let now = env.ledger().timestamp();
        let timeout_delay: u64 = if project.dispute_timeout_secs == 0 {
            DEFAULT_DISPUTE_TIMEOUT_SECS
        } else {
            project.dispute_timeout_secs
        };
        let timeout_at = project
            .dispute_raised_at
            .checked_add(timeout_delay)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        if now < timeout_at {
            return Err(EscrowError::DisputeTimeoutNotElapsed);
        }

        let (client_amount, freelancer_amount) = if split_50_50 {
            let client_share = project.remaining_amount / 2;
            let freelancer_share = project
                .remaining_amount
                .checked_sub(client_share)
                .ok_or(EscrowError::ArithmeticOverflow)?;
            (client_share, freelancer_share)
        } else {
            (project.remaining_amount, 0)
        };

        execute_dispute_settlement(
            &env,
            project_id,
            client_amount,
            freelancer_amount,
            platform,
            &Vec::new(&env),
        )?;
        staking::on_dispute_timeout_slash(&env, project_id, &project);

        env.events().publish(
            (symbol_short!("dispute"), symbol_short!("timeout")),
            (project_id, client_amount, freelancer_amount),
        );
        Ok(())
    }
}

// -------------------------------------------------------------------------
// Storage / TTL helpers
// -------------------------------------------------------------------------

fn next_project_id(env: &Env) -> Result<u64, EscrowError> {
    let count: u64 = env
        .storage()
        .instance()
        .get(&DataKey::ProjectCount)
        .or_else(|| env.storage().persistent().get(&DataKey::ProjectCount))
        .unwrap_or(0);
    let project_id = count
        .checked_add(1)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    env.storage()
        .instance()
        .set(&DataKey::ProjectCount, &project_id);
    Ok(project_id)
}

fn create_project_with_terms(
    env: &Env,
    client: Address,
    freelancer: Option<Address>,
    arbiter: Address,
    token: Address,
    milestone_amounts: Vec<i128>,
    revision_limits: Option<Vec<u32>>,
    yield_enabled: bool,
) -> Result<u64, EscrowError> {
    if milestone_amounts.is_empty() {
        return Err(EscrowError::InvalidTotalAmount);
    }
    if TrustPayEscrow::is_token_whitelist_enabled(env.clone())
        && !TrustPayEscrow::is_token_allowed(env.clone(), token.clone())
    {
        return Err(EscrowError::Unauthorized);
    }

    let mut total_amount: i128 = 0;
    let mut milestones = Vec::new(env);

    for (index, amount) in milestone_amounts.iter().enumerate() {
        if amount <= 0 {
            return Err(EscrowError::InvalidMilestoneAmount);
        }
        total_amount = total_amount
            .checked_add(amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        milestones.push_back(Milestone {
            amount,
            state: MilestoneState::Pending,
            submitted_at: 0,
            deliverable_hash: None,
            revisions_remaining: revision_limits
                .as_ref()
                .and_then(|limits| limits.get(index as u32))
                .unwrap_or(2),
        });
    }

    // Principal split calculation (overflow-safe 70/30)
    let (principal_blend, principal_liquid) = if yield_enabled {
        split_70_30(total_amount)?
    } else {
        (0, total_amount)
    };

    let mut arbiters = Vec::new(env);
    arbiters.push_back(arbiter.clone());

    let project = Project {
        client: client.clone(),
        freelancer,
        arbiter,
        token,
        total_amount,
        remaining_amount: total_amount,
        milestones,
        state: ProjectState::Active,
        yield_enabled,
        principal_liquid,
        principal_blend,
        accrued_yield: 0,
        arbiters,
        dispute_raised_at: 0,
        use_global_arbiter_pool: false,
        sequential_milestones: false,
        deadline: None,
        recipients: None,
    };

    let project_id = next_project_id(env)?;

    save_project(env, project_id, &project);
    transfer_in_and_verify_delta(env, &project.token, &client, total_amount);
    add_locked_liability(env, &project.token, total_amount)?;
    assert_token_solvency(env, &project.token)?;

    env.events().publish(
        (symbol_short!("project"), symbol_short!("created")),
        (project_id, client, total_amount),
    );

    Ok(project_id)
}

fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_LIFETIME_THRESHOLD, INSTANCE_BUMP_AMOUNT);
}

fn extend_project_ttl_internal(env: &Env, project_id: u64) {
    env.storage().persistent().extend_ttl(
        &DataKey::Project(project_id),
        PROJECT_LIFETIME_THRESHOLD,
        PROJECT_BUMP_AMOUNT,
    );
}

fn extend_proposal_ttl(env: &Env, key: &DataKey) {
    env.storage()
        .persistent()
        .extend_ttl(key, PROJECT_LIFETIME_THRESHOLD, PROJECT_BUMP_AMOUNT);
}

fn load_project(env: &Env, project_id: u64) -> Result<Project, EscrowError> {
    env.storage()
        .persistent()
        .get(&DataKey::Project(project_id))
        .ok_or(EscrowError::ProjectNotFound)
}

fn save_project(env: &Env, project_id: u64, project: &Project) {
    env.storage()
        .persistent()
        .set(&DataKey::Project(project_id), project);
    extend_project_ttl_internal(env, project_id);
    extend_instance_ttl(env);
}

fn require_admin(env: &Env) -> Result<Address, EscrowError> {
    TrustPayEscrow::get_admin(env.clone()).ok_or(EscrowError::AdminNotSet)
}

fn address_in_list(list: &Vec<Address>, target: &Address) -> bool {
    for item in list.iter() {
        if item == *target {
            return true;
        }
    }
    false
}

fn validate_distinct_addresses(addresses: &Vec<Address>) -> Result<(), EscrowError> {
    for i in 0..addresses.len() {
        let current = addresses.get(i).ok_or(EscrowError::InvalidArbiterPanel)?;
        for j in (i + 1)..addresses.len() {
            if addresses.get(j) == Some(current.clone()) {
                return Err(EscrowError::ArbitersMustBeDistinct);
            }
        }
    }
    Ok(())
}

fn default_arbiter_threshold(panel_len: u32) -> u32 {
    (panel_len / 2) + 1
}

fn validate_arbiter_threshold(threshold: u32, panel_len: u32) -> Result<(), EscrowError> {
    if threshold == 0 || threshold > panel_len {
        return Err(EscrowError::InvalidArbiterPanel);
    }
    Ok(())
}

fn all_milestones_terminal(milestones: &Vec<Milestone>) -> bool {
    for m in milestones.iter() {
        if m.state != MilestoneState::Approved && m.state != MilestoneState::Resolved {
            return false;
        }
    }
    true
}

fn add_pool_principal(env: &Env, token: &Address, amount: i128) -> Result<(), EscrowError> {
    if amount <= 0 {
        return Ok(());
    }
    let key = DataKey::PoolPrincipal(token.clone());
    let current: i128 = env.storage().instance().get(&key).unwrap_or(0);
    let updated = current
        .checked_add(amount)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    env.storage().instance().set(&key, &updated);
    Ok(())
}

fn sub_pool_principal(env: &Env, token: &Address, amount: i128) {
    if amount <= 0 {
        return;
    }
    let key = DataKey::PoolPrincipal(token.clone());
    let current: i128 = env.storage().instance().get(&key).unwrap_or(0);
    env.storage()
        .instance()
        .set(&key, &current.saturating_sub(amount));
}

/// Applies newly deposited funds to `principal_liquid` / `principal_blend` and
/// supplies the Blend share when a pool is configured.
fn fund_principal_accounting(
    env: &Env,
    project: &mut Project,
    amount: i128,
) -> Result<(), EscrowError> {
    if amount <= 0 {
        return Err(EscrowError::InvalidMilestoneAmount);
    }
    if project.yield_enabled {
        let (blend_share, liquid_share) = split_70_30(amount)?;
        if blend_share > 0 {
            if let Some(pool) = blend_adapter::get_blend_pool(env, &project.token) {
                let contract = env.current_contract_address();
                if blend_adapter::supply(env, &project.token, &pool, &contract, blend_share) {
                    add_pool_principal(env, &project.token, blend_share)?;
                    project.blend_invested = true;
                }
            }
            project.principal_blend = project
                .principal_blend
                .checked_add(blend_share)
                .ok_or(EscrowError::ArithmeticOverflow)?;
        }
        project.principal_liquid = project
            .principal_liquid
            .checked_add(liquid_share)
            .ok_or(EscrowError::ArithmeticOverflow)?;
    } else {
        project.principal_liquid = project
            .principal_liquid
            .checked_add(amount)
            .ok_or(EscrowError::ArithmeticOverflow)?;
    }
    Ok(())
}

/// Moves the principal share for `amount` out of liquid reserves first and then
/// from the configured Blend pool. Realized excess from the pool is recorded as
/// yield. A shortfall leaves the call with an error so the transaction reverts
/// and principal accounting is never corrupted.
fn withdraw_blend_to_cover(
    env: &Env,
    project: &mut Project,
    amount: i128,
) -> Result<(), EscrowError> {
    if amount <= 0 {
        return Ok(());
    }
    let available = project
        .principal_liquid
        .checked_add(project.principal_blend)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    if amount > available {
        return Err(EscrowError::InsufficientEscrowBalance);
    }

    let from_liquid = amount.min(project.principal_liquid);
    project.principal_liquid = project
        .principal_liquid
        .checked_sub(from_liquid)
        .ok_or(EscrowError::InsufficientEscrowBalance)?;
    let mut need = amount - from_liquid;

    if need > 0 {
        if project.blend_invested {
            if let Some(pool) = blend_adapter::get_blend_pool(env, &project.token) {
                let contract = env.current_contract_address();
                let actual = blend_adapter::withdraw(env, &project.token, &pool, &contract, need)
                    .ok_or(EscrowError::InsufficientEscrowBalance)?;
                let principal_returned = actual.min(need);
                project.principal_blend = project
                    .principal_blend
                    .checked_sub(principal_returned)
                    .ok_or(EscrowError::InsufficientEscrowBalance)?;
                sub_pool_principal(env, &project.token, principal_returned);
                need -= principal_returned;

                if actual > principal_returned {
                    let realized = actual - principal_returned;
                    project.accrued_yield = project
                        .accrued_yield
                        .checked_add(realized)
                        .ok_or(EscrowError::ArithmeticOverflow)?;
                    add_locked_liability(env, &project.token, realized)?;
                    env.events().publish(
                        (symbol_short!("blend"), symbol_short!("yield")),
                        (project.token.clone(), realized),
                    );
                }
            } else {
                project.principal_blend = project
                    .principal_blend
                    .checked_sub(need)
                    .ok_or(EscrowError::InsufficientEscrowBalance)?;
                need = 0;
            }
        } else {
            project.principal_blend = project
                .principal_blend
                .checked_sub(need)
                .ok_or(EscrowError::InsufficientEscrowBalance)?;
            need = 0;
        }
    }

    if need > 0 {
        return Err(EscrowError::InsufficientEscrowBalance);
    }
    if project.principal_blend == 0 {
        project.blend_invested = false;
    }
    Ok(())
}

// -------------------------------------------------------------------------
// Business helpers
// -------------------------------------------------------------------------

fn settle_milestone(
    env: &Env,
    project_id: u64,
    project: &mut Project,
    amount: i128,
) -> Result<(), EscrowError> {
    if project.freelancer.is_none() {
        return Err(EscrowError::FreelancerNotAssigned);
    }
    let mut total_out = amount;
    let mut client_yield = 0;
    let mut platform_yield = 0;
    if project
        .milestones
        .iter()
        .all(|milestone| milestone.state == MilestoneState::Approved)
    {
        project.state = ProjectState::Completed;
        if project.yield_enabled && project.accrued_yield > 0 {
            (client_yield, platform_yield) = split_70_30(project.accrued_yield)?;
            total_out = total_out
                .checked_add(project.accrued_yield)
                .ok_or(EscrowError::ArithmeticOverflow)?;
            project.accrued_yield = 0;
        }
    }

    sub_locked_liability(env, &project.token, total_out)?;
    save_project(env, project_id, project);
    distribute_freelancer_payout(env, project_id, project, amount);
    push_or_escrow_payout(env, &project.token, &project.client, client_yield);
    if platform_yield > 0 {
        let treasury = treasury_recipient(env)?;
        push_or_escrow_payout(env, &project.token, &treasury, platform_yield);
    }
    assert_token_solvency(env, &project.token)
}

fn check_authorized_arbiter(env: &Env, project: &Project, arbiter: &Address) -> bool {
    if project.arbiter == *arbiter {
        return true;
    }
    for a in project.arbiters.iter() {
        if a == *arbiter {
            return true;
        }
    }
    // The global pool is only a fallback for projects that explicitly opt in.
    if project.use_global_arbiter_pool {
        return TrustPayEscrow::get_approved_arbiters(env.clone()).contains(arbiter);
    }
    false
}

fn treasury_recipient(env: &Env) -> Result<Address, EscrowError> {
    TrustPayEscrow::get_treasury(env.clone())
        .or_else(|| TrustPayEscrow::get_admin(env.clone()))
        .ok_or(EscrowError::TreasuryNotConfigured)
}

fn validate_recipients(
    env: &Env,
    recipients: &Vec<RecipientShare>,
) -> Result<(), EscrowError> {
    if recipients.len() == 0 || recipients.len() > MAX_RECIPIENTS {
        return Err(EscrowError::InvalidMilestoneAmount);
    }
    let mut sum_bps: u32 = 0;
    let mut seen: Vec<Address> = Vec::new(env);
    for share in recipients.iter() {
        if share.share_bps == 0 || address_in_list(&seen, &share.address) {
            return Err(EscrowError::InvalidMilestoneAmount);
        }
        seen.push_back(share.address);
        sum_bps = sum_bps
            .checked_add(share.share_bps)
            .ok_or(EscrowError::ArithmeticOverflow)?;
    }
    if sum_bps != BPS_DENOMINATOR {
        return Err(EscrowError::InvalidMilestoneAmount);
    }
    Ok(())
}

fn payout_freelancer(
    env: &Env,
    project: &Project,
    amount: i128,
) -> Result<(), EscrowError> {
    if amount <= 0 {
        return Ok(());
    }
    let token_client = token::Client::new(env, &project.token);
    let contract = env.current_contract_address();
    if let Some(ref recipients) = project.recipients {
        let mut others_total: i128 = 0;
        for i in 1..recipients.len() {
            let recipient = recipients
                .get(i)
                .ok_or(EscrowError::InvalidMilestoneAmount)?;
            let share = amount
                .checked_mul(recipient.share_bps as i128)
                .ok_or(EscrowError::ArithmeticOverflow)?
                / BPS_DENOMINATOR as i128;
            if share > 0 {
                token_client.transfer(&contract, &recipient.address, &share);
            }
            others_total = others_total
                .checked_add(share)
                .ok_or(EscrowError::ArithmeticOverflow)?;
        }
        let lead = recipients
            .get(0)
            .ok_or(EscrowError::InvalidMilestoneAmount)?;
        let lead_share = amount
            .checked_sub(others_total)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        if lead_share > 0 {
            token_client.transfer(&contract, &lead.address, &lead_share);
        }
    } else {
        let freelancer = project
            .freelancer
            .clone()
            .ok_or(EscrowError::FreelancerNotAssigned)?;
        token_client.transfer(&contract, &freelancer, &amount);
    }
    Ok(())
}

fn validate_dispute_resolution(
    project: &Project,
    client_amount: i128,
    freelancer_amount: i128,
) -> Result<(), EscrowError> {
    if client_amount < 0 || freelancer_amount < 0 {
        return Err(EscrowError::InvalidResolutionAmount);
    }
    let total_resolution = client_amount
        .checked_add(freelancer_amount)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    if total_resolution > project.remaining_amount {
        return Err(EscrowError::ResolutionExceedsBalance);
    }
    if total_resolution < project.remaining_amount {
        return Err(EscrowError::ResolutionMustMatchRemaining);
    }
    Ok(())
}

fn validate_cancellation_split(
    project: &Project,
    client_refund: i128,
    freelancer_payout: i128,
) -> Result<(), EscrowError> {
    if client_refund < 0 || freelancer_payout < 0 {
        return Err(EscrowError::InvalidCancellationSplit);
    }
    let total = client_refund
        .checked_add(freelancer_payout)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    if total != project.remaining_amount {
        return Err(EscrowError::InvalidCancellationSplit);
    }
    Ok(())
}

fn execute_mutual_cancellation(
    env: &Env,
    project: &mut Project,
    project_id: u64,
    client_refund: i128,
    freelancer_payout: i128,
    freelancer: &Address,
) -> Result<(), EscrowError> {
    let principal_out = client_refund
        .checked_add(freelancer_payout)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    withdraw_blend_to_cover(env, project, principal_out)?;
    let token_client = token::Client::new(env, &project.token);
    let mut total_out: i128 = 0;

    if client_refund > 0 {
        token_client.transfer(
            &env.current_contract_address(),
            &project.client,
            &client_refund,
        );
        total_out = total_out
            .checked_add(client_refund)
            .ok_or(EscrowError::ArithmeticOverflow)?;
    }
    if freelancer_payout > 0 {
        token_client.transfer(
            &env.current_contract_address(),
            freelancer,
            &freelancer_payout,
        );
        total_out = total_out
            .checked_add(freelancer_payout)
            .ok_or(EscrowError::ArithmeticOverflow)?;
    }

    // Settle accrued yield fairly: 70% client, 30% platform treasury.
    if project.yield_enabled && project.accrued_yield > 0 {
        let (client_yield, platform_yield) = split_70_30(project.accrued_yield)?;
        if client_yield > 0 {
            token_client.transfer(
                &env.current_contract_address(),
                &project.client,
                &client_yield,
            );
        }
        if platform_yield > 0 {
            let platform_recipient = treasury_recipient(env)?;
            token_client.transfer(
                &env.current_contract_address(),
                &platform_recipient,
                &platform_yield,
            );
        }
        total_out = total_out
            .checked_add(project.accrued_yield)
            .ok_or(EscrowError::ArithmeticOverflow)?;
        project.accrued_yield = 0;
    }

    project.remaining_amount = 0;
    project.state = ProjectState::Cancelled;

    sub_locked_liability(env, &project.token, total_out)?;
    assert_token_solvency(env, &project.token)?;

    env.storage()
        .persistent()
        .remove(&DataKey::CancellationProposal(project_id));
    save_project(env, project_id, project);

    env.events().publish(
        (symbol_short!("project"), symbol_short!("mut_canc")),
        (project_id, client_refund, freelancer_payout),
    );
    Ok(())
}

fn execute_dispute_settlement(
    env: &Env,
    project_id: u64,
    client_amount: i128,
    freelancer_amount: i128,
    _platform: Option<Address>,
    fee_arbiters: &Vec<Address>,
) -> Result<(), EscrowError> {
    let mut project = load_project(env, project_id)?;
    if project.state != ProjectState::Disputed {
        return Err(EscrowError::ProjectNotDisputed);
    }
    validate_dispute_resolution(&project, client_amount, freelancer_amount)?;
    let total_resolution = project.remaining_amount;
    project.remaining_amount = 0;
    project.state = ProjectState::Completed;

    let mut total_out = total_resolution;
    let mut client_yield_out: i128 = 0;
    let mut platform_yield_out: i128 = 0;
    // If yield was enabled, distribute yield shares (70% client, 30% platform) upon dispute resolution
    if project.yield_enabled && project.accrued_yield > 0 {
        let (client_yield, platform_yield) = split_70_30(project.accrued_yield)?;
        client_yield_out = client_yield;
        platform_yield_out = platform_yield;
        total_out = total_out
            .checked_add(project.accrued_yield)
            .expect("Total out overflow");
        project.accrued_yield = 0;
    }

    // Checks-Effects-Interactions: persist state & liability updates before external transfers
    sub_locked_liability(env, &project.token, total_out)?;
    save_project(env, project_id, &project);
    env.storage()
        .persistent()
        .remove(&DataKey::DisputeProposal(project_id));
    staking::on_dispute_resolved_by_arbiters(
        env,
        project_id,
        &project,
        &Vec::new(env),
    );

    // Optional capped arbiter fee, charged pro-rata to both sides and split evenly across the
    // arbiters who ruled. client_net + freelancer_net + fee always equals total_resolution.
    let fee_bps: u32 = env
        .storage()
        .persistent()
        .get(&DataKey::ArbiterFeeBps(project_id))
        .unwrap_or(0);
    let mut client_net = client_amount;
    let mut freelancer_net = freelancer_amount;
    if fee_bps > 0 && fee_arbiters.len() > 0 && total_resolution > 0 {
        let fee_total = total_resolution
            .checked_mul(fee_bps as i128)
            .expect("Fee overflow")
            / 10_000;
        let client_fee =
            fee_total.checked_mul(client_amount).expect("Fee overflow") / total_resolution;
        let freelancer_fee = fee_total.checked_sub(client_fee).expect("Fee underflow");
        client_net = client_amount
            .checked_sub(client_fee)
            .expect("Fee underflow");
        freelancer_net = freelancer_amount
            .checked_sub(freelancer_fee)
            .expect("Fee underflow");

        let count = fee_arbiters.len() as i128;
        let share = fee_total / count;
        let remainder = fee_total - share * count;
        let mut first = true;
        for arbiter in fee_arbiters.iter() {
            let payout = if first { share + remainder } else { share };
            first = false;
            if payout > 0 {
                push_or_escrow_payout(env, &project.token, &arbiter, payout);
            }
        }
    }

    if client_net > 0 {
        push_or_escrow_payout(env, &project.token, &project.client, client_net);
    }
    if freelancer_net > 0 {
        let freelancer = project
            .freelancer
            .as_ref()
            .expect("Freelancer not assigned yet");
        push_or_escrow_payout(env, &project.token, freelancer, freelancer_net);
    }
    if client_yield_out > 0 {
        push_or_escrow_payout(env, &project.token, &project.client, client_yield_out);
    }
    if platform_yield_out > 0 {
        let platform_recipient = treasury_recipient(env)?;
        push_or_escrow_payout(env, &project.token, &platform_recipient, platform_yield_out);
    }

    assert_token_solvency(env, &project.token)?;

    env.events().publish(
        (symbol_short!("project"), symbol_short!("resolved")),
        (project_id, client_net, freelancer_net),
    );
    Ok(())
}

/// Validates collaborative squad recipient shares:
/// - Must contain 1..=MAX_RECIPIENTS entries
/// - Each share_bps must be strictly positive
/// - No duplicate recipient addresses
/// - Shares must sum to exactly BPS_DENOMINATOR (10_000)
fn validate_recipients(recipients: &Vec<RecipientShare>) {
    let len = recipients.len();
    assert!(len > 0, "Recipients list cannot be empty");
    assert!(len <= MAX_RECIPIENTS, "Exceeds maximum recipient count");

    let mut total_bps: u32 = 0;
    for i in 0..len {
        let current = recipients.get(i).unwrap();
        assert!(current.share_bps > 0, "Recipient share must be positive");
        for j in (i + 1)..len {
            let other = recipients.get(j).unwrap();
            assert!(
                current.address != other.address,
                "Duplicate recipient address"
            );
        }
        total_bps = total_bps
            .checked_add(current.share_bps)
            .expect("Basis points sum overflow");
    }
    assert!(
        total_bps == BPS_DENOMINATOR,
        "Recipient shares must sum to 10000 bps"
    );
}

/// Computes an overflow-safe pro-rata share `floor(amount * share_bps / 10_000)` for any i128 >= 0.
pub(crate) fn mul_bps(amount: i128, share_bps: u32) -> i128 {
    assert!(amount >= 0, "Amount cannot be negative");
    let bps = share_bps as i128;
    let denom = BPS_DENOMINATOR as i128;
    let whole = (amount / denom).checked_mul(bps).expect("Split overflow");
    let rem = ((amount % denom).checked_mul(bps).expect("Split overflow")) / denom;
    whole.checked_add(rem).expect("Split overflow")
}

/// Atomically distributes `payout_amount` across collaborative squad recipients (if configured),
/// assigning any rounding remainder stroops deterministically to the lead recipient (`index 0`)
/// so `sum(transfers) == payout_amount`. Falls back to direct single-freelancer transfer otherwise.
fn distribute_freelancer_payout(
    env: &Env,
    project_id: u64,
    project: &Project,
    payout_amount: i128,
) {
    if payout_amount <= 0 {
        return;
    }

    if let Some(ref recipients) = project.recipients {
        let len = recipients.len();
        assert!(len > 0, "Recipients list cannot be empty");

        let mut non_lead_total: i128 = 0;
        let mut non_lead_shares: Vec<i128> = Vec::new(env);
        for i in 1..len {
            let r = recipients.get(i).unwrap();
            let share = mul_bps(payout_amount, r.share_bps);
            non_lead_total = non_lead_total
                .checked_add(share)
                .expect("Split total overflow");
            non_lead_shares.push_back(share);
        }

        // Deterministic remainder-stroop allocation to lead recipient (index 0)
        let lead = recipients.get(0).unwrap();
        let lead_share = payout_amount
            .checked_sub(non_lead_total)
            .expect("Split underflow");
        if lead_share > 0 {
            push_or_escrow_payout(env, &project.token, &lead.address, lead_share);
        }
        for i in 1..len {
            let r = recipients.get(i).unwrap();
            let share = non_lead_shares.get(i - 1).unwrap();
            if share > 0 {
                push_or_escrow_payout(env, &project.token, &r.address, share);
            }
        }

        env.events().publish(
            (symbol_short!("payout"), symbol_short!("split")),
            (project_id, payout_amount, len),
        );
    } else {
        let freelancer = project
            .freelancer
            .as_ref()
            .expect("Freelancer not assigned yet");
        push_or_escrow_payout(env, &project.token, freelancer, payout_amount);
    }
}

/// Computes an overflow-safe 70/30 integer split for any non-negative i128 amount up to i128::MAX.
pub(crate) fn split_70_30(amount: i128) -> Result<(i128, i128), EscrowError> {
    if amount < 0 {
        return Err(EscrowError::ArithmeticOverflow);
    }
    let whole = (amount / 100)
        .checked_mul(70)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    let rem = ((amount % 100)
        .checked_mul(70)
        .ok_or(EscrowError::ArithmeticOverflow)?)
        / 100;
    let share_70 = whole
        .checked_add(rem)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    let share_30 = amount
        .checked_sub(share_70)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    Ok((share_70, share_30))
}

fn get_locked_liability(env: &Env, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::LockedLiability(token.clone()))
        .unwrap_or(0)
}

fn add_locked_liability(env: &Env, token: &Address, amount: i128) -> Result<(), EscrowError> {
    if amount < 0 {
        return Err(EscrowError::ArithmeticOverflow);
    }
    let current = get_locked_liability(env, token);
    let updated = current
        .checked_add(amount)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    env.storage()
        .persistent()
        .set(&DataKey::LockedLiability(token.clone()), &updated);
    Ok(())
}

fn sub_locked_liability(env: &Env, token: &Address, amount: i128) -> Result<(), EscrowError> {
    if amount < 0 {
        return Err(EscrowError::ArithmeticOverflow);
    }
    let current = get_locked_liability(env, token);
    let updated = current
        .checked_sub(amount)
        .ok_or(EscrowError::ArithmeticOverflow)?;
    env.storage()
        .persistent()
        .set(&DataKey::LockedLiability(token.clone()), &updated);
    Ok(())
}

fn assert_token_solvency(env: &Env, token: &Address) -> Result<(), EscrowError> {
    let token_client = token::Client::new(env, token);
    let contract_balance = token_client.balance(&env.current_contract_address());
    let total_liability = get_locked_liability(env, token)
        .checked_add(get_total_claimable(env, token))
        .ok_or(EscrowError::ArithmeticOverflow)?;
    if contract_balance < total_liability {
        return Err(EscrowError::InsufficientBalance);
    }
    Ok(())
}

fn get_total_claimable(env: &Env, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::TotalClaimable(token.clone()))
        .unwrap_or(0)
}

pub(crate) fn transfer_in_and_verify_delta(
    env: &Env,
    token: &Address,
    from: &Address,
    expected_amount: i128,
) {
    assert!(expected_amount > 0, "Deposit amount must be positive");
    let token_client = token::Client::new(env, token);
    let contract_addr = env.current_contract_address();
    let bal_before = token_client.balance(&contract_addr);
    token_client.transfer(from, &contract_addr, &expected_amount);
    let bal_after = token_client.balance(&contract_addr);
    let delta = bal_after
        .checked_sub(bal_before)
        .expect("Balance underflow");
    assert!(
        delta == expected_amount,
        "Actual token transfer delta does not match expected amount"
    );
}

fn get_claimable_payout(env: &Env, recipient: &Address, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::ClaimablePayout(recipient.clone(), token.clone()))
        .unwrap_or(0)
}

fn get_total_claimable(env: &Env, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::TotalClaimable(token.clone()))
        .unwrap_or(0)
}

fn add_total_claimable(env: &Env, token: &Address, amount: i128) {
    assert!(amount >= 0, "Claimable addition cannot be negative");
    let current = get_total_claimable(env, token);
    let updated = current
        .checked_add(amount)
        .expect("Total claimable overflow");
    env.storage()
        .persistent()
        .set(&DataKey::TotalClaimable(token.clone()), &updated);
}

fn sub_total_claimable(env: &Env, token: &Address, amount: i128) {
    assert!(amount >= 0, "Claimable subtraction cannot be negative");
    let current = get_total_claimable(env, token);
    let updated = current
        .checked_sub(amount)
        .expect("Total claimable underflow");
    env.storage()
        .persistent()
        .set(&DataKey::TotalClaimable(token.clone()), &updated);
}

pub(crate) fn push_or_escrow_payout(env: &Env, token: &Address, recipient: &Address, amount: i128) {
    if amount <= 0 {
        return;
    }
    let token_client = token::Client::new(env, token);
    if token_client
        .try_transfer(&env.current_contract_address(), recipient, &amount)
        .is_err()
    {
        let existing = get_claimable_payout(env, recipient, token);
        let updated = existing
            .checked_add(amount)
            .expect("Claimable payout overflow");
        env.storage().persistent().set(
            &DataKey::ClaimablePayout(recipient.clone(), token.clone()),
            &updated,
        );
        add_total_claimable(env, token, amount);
        env.events().publish(
            (symbol_short!("payout"), symbol_short!("escrowed")),
            (recipient.clone(), token.clone(), amount),
        );
    }
}
