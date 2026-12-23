# Contracts: configurable M-of-N arbitration, Blend pool adapter, milestone dispute isolation, and dynamic escrow top-ups

Close #405
Close #404
Close #406
Close #403

> **Target:** `trustpay-escrow/trustpay-escrow` (`main`)
> **Source:** `xsthar/trustpay-escrow`
> **Track:** Stellar Soroban Smart Contracts

## Summary

This PR resolves four contract issues in `contracts/trustpay-escrow`:

1. **#405 — Configurable M-of-N arbiter quorum thresholds.** Adds `arbiter_threshold: u32` to `Project`, validates `1 <= threshold <= arbiters.len()`, defaults to majority quorum, and enforces the threshold in async voting and multisig resolution.
2. **#404 — Cross-contract Blend pool adapter.** Adds a configurable per-token lending pool, synchronizes `principal_liquid` and `principal_blend` on every deposit, payout, refund, and settlement, and harvests realized pool yield on withdrawal.
3. **#406 — Milestone-scoped dispute isolation.** Adds `MilestoneState::Disputed` and `MilestoneState::Resolved`, plus `raise_milestone_dispute` and `resolve_milestone_dispute`, so one contested milestone does not freeze sibling milestones or force whole-project termination.
4. **#403 — On-chain escrow top-up and milestone append.** Adds `add_milestone` and `top_up_milestone`, with client authorization, checked accounting, exact token transfers, and structured events.

The PR also repairs merge-damaged contract code that prevented the contract from compiling: duplicate `Project` fields and duplicate entrypoints, missing `DataKey` variants, broken payout/liability paths, and inconsistent storage locations in the retainer and staking modules.

---

## #405 — Configurable `M-of-N` Multisig Arbiter Quorum Thresholds

### What changed

| File | Change |
| --- | --- |
| `contracts/trustpay-escrow/src/lib.rs` | Added `Project.arbiter_threshold`; added `default_arbiter_threshold`, `validate_arbiter_threshold`, `set_arbiter_threshold`, and `create_multisig_with_threshold`; updated `create_project_multisig`, `set_project_arbiters`, `submit_dispute_ruling`, and `resolve_dispute_multisig`. |
| `contracts/trustpay-escrow/src/issue_tests.rs` | Added threshold validation/default tests, a 3-of-5 async voting test, and a signer-vector resolution test. |
| `frontend/src/lib/soroban.ts` | Updated `resolveDisputeMultisigOnChain` to encode the contract's `Vec<Address>` signer argument while keeping two-signer defaults. |

### Behavior

- New projects start with the majority threshold `(arbiters.len() / 2) + 1`, preserving the existing 2-of-3 default.
- Single-arbiter projects use threshold `1`.
- Explicit thresholds are validated against the panel size and can be changed with `set_arbiter_threshold` while the project is active.
- Panel updates validate distinct arbiters and reject a panel shrink that would make the current threshold invalid.
- `submit_dispute_ruling` only executes settlement once matching votes reach `project.arbiter_threshold`.
- `resolve_dispute_multisig` now accepts `signers: Vec<Address>` and requires at least `project.arbiter_threshold` distinct, authorized arbiters.

### Acceptance criteria

- [x] Threshold is validated on initialization, threshold updates, and panel updates.
- [x] A 3-of-5 panel does not settle on 2 votes and settles immediately on the 3rd matching vote.
- [x] Existing 2-of-3 panel behavior remains the default.

---

## #404 — Cross-Contract Blend Pool Adapter and Live Principal Accounting

### What changed

| File | Change |
| --- | --- |
| `contracts/trustpay-escrow/src/blend_adapter.rs` | New `BlendPoolClient` interface and adapter with `set_blend_pool`, `get_blend_pool`, `supply`, and `withdraw`; supports `supply`, `supply_collateral`, and `submit` pool entrypoints and measures actual withdrawal deltas. |
| `contracts/trustpay-escrow/src/lib.rs` | Added `Project.blend_invested`, pool configuration storage, pool-principal tracking, and principal movement through `withdraw_blend_to_cover` on every payout/refund path. |
| `contracts/trustpay-escrow/src/issue_tests.rs` | Added a mock Soroban Blend pool contract and end-to-end tests for supply, interest accrual, milestone settlement, yield harvest, unconfigured-pool fallback, refunds, and withdrawal shortfall reverts. |
| `contracts/trustpay-escrow/src/retainer.rs` | Added the new project fields to retainer project initialization. |

### Behavior

- `set_blend_pool(env, token, pool_address)` requires admin authorization and stores a pool per token.
- Yield-enabled projects split principal 70/30 into `principal_blend` and `principal_liquid`; when a pool is configured, the Blend share is supplied cross-contract.
- Payouts consume liquid reserves first, then withdraw only the required principal from the pool.
- Withdrawal proceeds above requested principal are recorded as realized yield and included in the normal 70/30 yield settlement when the project completes.
- If the pool is unconfigured or supply fails, accounting stays internally consistent and payouts fall back without losing principal tracking.
- A pool withdrawal shortfall returns `InsufficientEscrowBalance`, reverting the operation atomically so milestone state and principal accounting remain unchanged.
- Accounting is updated on milestone approval, auto-release, partial approval, mutual cancellation, unassigned cancellation, expiry refund, dispute settlement, milestone dispute resolution, additions, and top-ups.

### Acceptance criteria

- [x] `principal_liquid` and `principal_blend` update accurately on milestone approval and refund paths.
- [x] Cross-contract supply and withdrawal work against a mock Soroban pool contract.
- [x] Pool shortfalls and unconfigured pools do not corrupt principal accounting.

---

## #406 — Milestone-Scoped Dispute Isolation

### What changed

| File | Change |
| --- | --- |
| `contracts/trustpay-escrow/src/lib.rs` | Added `MilestoneState::Disputed` and `MilestoneState::Resolved`; added `raise_milestone_dispute`, `resolve_milestone_dispute`, and `all_milestones_terminal`; updated approval/auto-release completion checks to accept `Approved` or `Resolved`. |
| `contracts/trustpay-escrow/src/issue_tests.rs` | Added a multi-milestone isolation test covering disputed milestone freeze, sibling approval, exact split enforcement, 60/40 resolution, and final project completion. |

### Behavior

- `raise_milestone_dispute(env, caller, project_id, milestone_index)` accepts the client or assigned freelancer and marks only the selected non-terminal milestone as `Disputed`; the project stays `Active`.
- Sibling milestones continue to submit and approve normally.
- `approve_milestone` and `auto_release_milestone` cannot act on a `Disputed` milestone because it is no longer `Submitted`.
- `resolve_milestone_dispute(env, project_id, milestone_index, client_amount, freelancer_amount)` validates `client_amount + freelancer_amount == milestone.amount`, pays both parties, marks the milestone `Resolved`, and completes the project only when every milestone is `Approved` or `Resolved`.
- The existing whole-project `raise_dispute` exit path is preserved for contract-wide disputes.

### Acceptance criteria

- [x] Disputed milestones are frozen for approval and auto-release.
- [x] Uncontested sibling milestones remain operable.
- [x] Milestone resolution enforces exact allocation of the milestone amount.
- [x] Full-project dispute handling remains available.

---

## #403 — On-Chain Escrow Top-Up and Dynamic Milestone Append

### What changed

| File | Change |
| --- | --- |
| `contracts/trustpay-escrow/src/lib.rs` | Added `add_milestone` and `top_up_milestone`, checked accounting updates, principal accounting integration, and events. |
| `contracts/trustpay-escrow/src/issue_tests.rs` | Added tests for token balance deltas, milestone append, subsequent approval, top-up completion, and rejection of top-ups on approved milestones. |

### Behavior

- `add_milestone(env, project_id, amount, revision_limit)` requires client authorization on an active project, transfers `amount` of `project.token` from the client to the contract, appends a Pending milestone with the requested revision limit, and updates `total_amount` and `remaining_amount` with checked math.
- `top_up_milestone(env, project_id, milestone_index, additional_amount)` requires client authorization, permits only `Pending` or `InRevision` milestones, transfers the additional amount, and updates the milestone, project totals, and yield principal accounting.
- Yield-enabled additions/top-ups split the new amount 70/30 and supply the Blend share when a pool is configured.
- Emits `("milestone", "added")` and `("milestone", "topped_up")` events for indexer synchronization.

### Acceptance criteria

- [x] Additional tokens transfer atomically from the client to the escrow contract.
- [x] `total_amount`, `remaining_amount`, milestone amount, and principal accounting update with checked math.
- [x] Approved milestones cannot be topped up.
- [x] Structured events are emitted.

---

## Merge-damage repair and compatibility

The starting contract file contained broken merge output, including duplicate `Project.deadline` fields, duplicate deadline/expiry entrypoints, missing `DataKey` variants, duplicated helpers, and payout functions that referenced undefined variables. This PR restores a single coherent implementation and also keeps the existing retainer, staking, mutual-cancellation, collaborative-recipient, batch-approval, partial-approval, pull-fallback claim, and arbiter-fee surfaces compiling.

## Verification

Commands run from the repository root:

```bash
cargo check -p trustpay-escrow --lib
cargo test -p trustpay-escrow --lib
```

**Result:** `cargo test -p trustpay-escrow --lib` passed: **65 tests passed, 0 failed**.

The suite includes nine new tests in `contracts/trustpay-escrow/src/issue_tests.rs` covering all four issues.

### Notes for reviewers

- `resolve_dispute_multisig` changed from two address parameters to `signers: Vec<Address>` to support arbitrary M-of-N quorums; the frontend helper was updated accordingly.
- `create_multisig_with_threshold` is provided for explicit quorum selection at creation; the existing `create_project_multisig` signature remains unchanged and uses the majority default.
- Frontend TypeScript checks were not run because frontend dependencies were not installed in this workspace.
