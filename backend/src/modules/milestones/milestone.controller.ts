import { Response } from 'express';
import { supabase } from '../../config/supabase.js';
import { milestoneRepository } from '../../shared/repositories/index.js';
import { verifyOnChainMilestoneState } from '../../services/sorobanVerifier.service.js';
import { logger } from '../../shared/utils/logger.js';
import { sendServerError } from '../../shared/utils/errors.js';
import {
  milestoneArraySchema,
  updateMilestoneStatusSchema,
  requestRevisionSchema,
  validateMilestoneBudgetSum,
  validateMilestoneDependencies,
} from '../../shared/utils/validators.js';
import { notificationQueue } from '../notifications/notificationQueue.service.js';
import { buildProjectLink, dispatchNotification } from '../notifications/notification.service.js';
import { AuthenticatedRequest } from '../../shared/middleware/auth.js';
import {
  auditDenied,
  getProjectParticipants,
  getProjectRoles,
  ProjectParticipantsInfo,
  ProjectRole,
} from '../../shared/utils/projectAccess.js';

export type MilestoneStatus = 'pending' | 'submitted' | 'in_revision' | 'approved' | 'disputed';

/**
 * Milestone FSM (#343): for every target status, which project roles may request it and
 * from which current statuses. `pending` is the initial state only and can never be re-entered.
 */
export const MILESTONE_TRANSITIONS: Record<MilestoneStatus, { roles: ProjectRole[]; from: MilestoneStatus[] }> = {
  pending: { roles: [], from: [] },
  submitted: { roles: ['freelancer'], from: ['pending', 'in_revision'] },
  approved: { roles: ['client'], from: ['submitted'] },
  in_revision: { roles: ['client'], from: ['submitted'] },
  disputed: { roles: ['client', 'freelancer'], from: ['pending', 'submitted', 'in_revision'] },
};

const AUTO_RELEASE_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

interface MilestoneContext {
  milestone: any;
  participants: ProjectParticipantsInfo;
  roles: ProjectRole[];
}

/** Loads a milestone plus its parent project's participants and the caller's roles on it. */
async function loadMilestoneContext(milestoneId: string, actor: string): Promise<MilestoneContext | null> {
  const { data: milestone, error } = await supabase
    .from('milestones')
    .select('*')
    .eq('id', milestoneId)
    .maybeSingle();

  if (error || !milestone) return null;

  const participants = await getProjectParticipants(milestone.project_id);
  if (!participants) return null;

  return { milestone, participants, roles: getProjectRoles(actor, participants) };
}

function projectSummary(participants: ProjectParticipantsInfo) {
  const { project, clientAddress, freelancerAddress } = participants;
  return {
    id: project.id,
    title: project.title,
    client_id: project.client_id,
    freelancer_id: project.freelancer_id,
    client: clientAddress ? { stellar_address: clientAddress } : null,
    freelancer: freelancerAddress ? { stellar_address: freelancerAddress } : null,
  };
}

function remainingRevisions(milestone: any): number {
  const limit = milestone.revision_limit ?? 2;
  return milestone.revisions_remaining !== null && milestone.revisions_remaining !== undefined
    ? milestone.revisions_remaining
    : limit;
}

/**
 * Applies an update only if the milestone is still in `expectedStatus`, so two concurrent
 * transitions cannot both succeed. Returns null when the row changed underneath us.
 */
async function conditionalMilestoneUpdate(id: string, expectedStatus: string, payload: Record<string, any>) {
  return supabase
    .from('milestones')
    .update(payload)
    .eq('id', id)
    .eq('status', expectedStatus)
    .select('*')
    .maybeSingle();
}

function getActor(req: AuthenticatedRequest, res: Response): string | null {
  const actor = req.user?.stellar_address;
  if (!actor) {
    res.status(401).json({ error: 'Authentication required' });
    return null;
  }
  return actor;
}

/**
 * POST /api/milestones
 * Only the parent project's client may define milestones.
 */
export const createMilestone = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const actor = getActor(req, res);
    if (!actor) return;

    const { projectId, milestones } = req.body;

    if (!projectId) {
      return res.status(400).json({ error: 'Project ID is required' });
    }

    const validationResult = milestoneArraySchema.safeParse(milestones);
    if (!validationResult.success) {
      const errorMessages = validationResult.error.issues
        .map(i => `${i.path.join('.') || 'field'}: ${i.message}`)
        .join(' | ');
      return res.status(400).json({
        error: `Validation failed: ${errorMessages}`,
        details: validationResult.error.issues
      });
    }

    const participants = await getProjectParticipants(String(projectId), ['budget']);
    if (!participants) {
      return res.status(404).json({ error: 'Project not found' });
    }

    if (!getProjectRoles(actor, participants).includes('client')) {
      auditDenied({ action: 'milestone.create', actor, resource: 'project', resourceId: String(projectId), reason: 'caller is not the project client' });
      return res.status(403).json({ error: 'Forbidden: only the project client may create milestones' });
    }

    const { data: existingMilestones, error: existingErr } = await supabase
      .from('milestones')
      .select('id, milestone_index, amount, depends_on')
      .eq('project_id', projectId);

    if (existingErr) {
      logger.error('Error loading existing milestones for invariant check:', existingErr);
      return res.status(500).json({ error: 'Failed to validate existing milestones' });
    }

    const existingList = existingMilestones || [];
    const normalizedIncoming = validationResult.data.map((m, idx) => ({
      ...m,
      milestone_index: m.milestone_index ?? existingList.length + idx,
      depends_on: Array.isArray(m.depends_on) ? m.depends_on : [],
    }));

    const combinedMilestones = [
      ...existingList.map((m: any, idx: number) => ({
        milestone_index: m.milestone_index ?? idx,
        amount: Number(m.amount),
        depends_on: Array.isArray(m.depends_on) ? m.depends_on : [],
      })),
      ...normalizedIncoming,
    ];

    if (participants.project.budget !== undefined && participants.project.budget !== null) {
      const sumCheck = validateMilestoneBudgetSum(participants.project.budget, combinedMilestones);
      if (!sumCheck.valid) {
        return res.status(400).json({ error: sumCheck.error });
      }
    }

    const dagCheck = validateMilestoneDependencies(combinedMilestones);
    if (!dagCheck.valid) {
      return res.status(400).json({ error: dagCheck.error });
    }

    const milestonesToInsert = normalizedIncoming.map((m) => ({
      project_id: projectId,
      milestone_index: m.milestone_index,
      title: m.title,
      description: m.description,
      amount: m.amount,
      start_date: m.start_date || null,
      depends_on: m.depends_on,
      due_date: m.due_date,
      revision_limit: m.revision_limit,
      deliverable_type: m.deliverable_type,
      status: 'pending'
    }));

    const { data, error } = await milestoneRepository.createMany(milestonesToInsert);

    if (error) {
      return sendServerError(res, 'Failed to create milestones', error, error);
    }

    return res.status(201).json({ message: 'Milestones created successfully', milestones: data });
  } catch (err: any) {
    logger.error('Unexpected error creating milestones:', err);
    return res.status(500).json({ error: 'Internal server error' });
  }
};

/**
 * PATCH /api/milestones/:id/status
 * Enforces per-role permissions and the milestone FSM. The acting address is always the
 * authenticated wallet; any `actor_address` in the body is ignored.
 */
export const updateMilestoneStatus = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const actor = getActor(req, res);
    if (!actor) return;

    const id = String(req.params.id || '');
    if (!id) {
      return res.status(400).json({ error: 'Milestone ID is required' });
    }

    const validation = updateMilestoneStatusSchema.safeParse(req.body);
    if (!validation.success) {
      return res.status(400).json({
        error: 'Validation failed',
        details: validation.error.issues,
      });
    }

    const {
      status,
      deliverable_hash,
      deliverable_url,
      deliverable_notes,
      revision_note,
    } = validation.data;

    const ctx = await loadMilestoneContext(id, actor);
    if (!ctx) {
      return res.status(404).json({ error: 'Milestone not found' });
    }
    const { milestone, participants, roles } = ctx;
    const rule = MILESTONE_TRANSITIONS[status as MilestoneStatus];

    if (!rule.roles.some((r) => roles.includes(r))) {
      auditDenied({
        action: `milestone.status.${status}`,
        actor,
        resource: 'milestone',
        resourceId: id,
        reason: `role(s) [${roles.join(', ') || 'none'}] may not set '${status}'`,
      });
      return res.status(403).json({
        error: rule.roles.length
          ? `Forbidden: only the project ${rule.roles.join(' or ')} may mark a milestone '${status}'`
          : `Forbidden: milestones cannot be moved back to '${status}'`,
      });
    }

    const currentStatus = milestone.status as MilestoneStatus;
    if (!rule.from.includes(currentStatus)) {
      return res.status(409).json({
        error: `Illegal milestone status transition: '${currentStatus}' -> '${status}'`,
        allowed_from: rule.from,
      });
    }

    // For funded on-chain projects, verify Soroban Milestone.state before accepting direct
    // off-chain 'approved' or 'submitted' writes (#360).
    const onchainProjectId = participants.project?.project_id_onchain;
    if (
      onchainProjectId !== null &&
      onchainProjectId !== undefined &&
      (status === 'approved' || status === 'submitted')
    ) {
      const expectedStates = status === 'approved' ? (['Approved'] as const) : (['Submitted', 'Approved'] as const);
      const verification = await verifyOnChainMilestoneState({
        contractId: participants.project?.contract_id,
        projectIdOnchain: onchainProjectId,
        milestoneIndex: Number(milestone.milestone_index ?? 0),
        expectedStates: [...expectedStates],
      });
      if (!verification.ok) {
        return res.status(verification.status).json({ error: verification.error });
      }
    }

    const updatePayload: Record<string, any> = { status };
    if (status === 'submitted') {
      // Enforce sequential dependency ordering (#366): every prerequisite in depends_on must be approved.
      const dependsOn: number[] = Array.isArray(milestone.depends_on) ? milestone.depends_on : [];
      if (dependsOn.length > 0) {
        const { data: siblingMilestones, error: depErr } = await supabase
          .from('milestones')
          .select('id, milestone_index, status, title')
          .eq('project_id', milestone.project_id);

        if (depErr) {
          logger.error(`Error loading prerequisite milestones for ${id}:`, depErr);
          return res.status(500).json({ error: 'Failed to verify milestone dependencies' });
        }

        const byIndex = new Map((siblingMilestones || []).map((m: any) => [m.milestone_index, m]));
        const unmet = dependsOn.filter((depIdx) => byIndex.get(depIdx)?.status !== 'approved');
        if (unmet.length > 0) {
          return res.status(409).json({
            error: `Cannot submit milestone before prerequisite milestone(s) [${unmet.join(', ')}] are approved`,
            blocking_milestones: unmet,
          });
        }
      }

      const now = new Date();
      updatePayload.submitted_at = now.toISOString();
      updatePayload.auto_release_at = new Date(now.getTime() + AUTO_RELEASE_WINDOW_MS).toISOString();
      if (deliverable_hash) updatePayload.deliverable_hash = deliverable_hash;
      if (deliverable_url) updatePayload.deliverable_url = deliverable_url;
      if (deliverable_notes) updatePayload.deliverable_notes = deliverable_notes;
    } else if (status === 'in_revision') {
      // Same revision budget as POST /:id/request-revision, so this path cannot bypass the limit.
      const remaining = remainingRevisions(milestone);
      if (remaining <= 0) {
        return res.status(409).json({
          error: 'Revision limit exhausted. No further revisions permitted for this milestone.',
        });
      }
      updatePayload.revisions_remaining = remaining - 1;
      updatePayload.submitted_at = null;
      updatePayload.auto_release_at = null;
      if (revision_note) updatePayload.revision_note = revision_note;
    } else if (status === 'approved' || status === 'disputed') {
      // Freeze the auto-release timer once the client has acted or a dispute is open.
      updatePayload.auto_release_at = null;
    }

    const { data: updated, error } = await conditionalMilestoneUpdate(id, currentStatus, updatePayload);

    if (error) {
      logger.error(`Error updating milestone ${id}:`, error);
      return res.status(500).json({ error: 'Failed to update milestone status' });
    }
    if (!updated) {
      return res.status(409).json({ error: 'Milestone status changed concurrently; reload and retry' });
    }

    const enrichedProject = projectSummary(participants);
    const milestoneWithProject = { ...updated, projects: enrichedProject };

    notificationQueue.enqueue('milestone-status', async () => {
      const projectTitle = enrichedProject.title || 'Project';
      const { clientAddress, freelancerAddress } = participants;

      if (status === 'submitted' && clientAddress) {
        await dispatchNotification({
          recipient_address: clientAddress,
          sender_address: actor,
          project_id: updated.project_id,
          type: 'milestone_submitted',
          title: 'Milestone Submitted for Review',
          message: `Milestone '${updated.title}' for project '${projectTitle}' was submitted for review. Deliverable hash: ${deliverable_hash || 'Recorded'}.`,
          link: buildProjectLink(updated.project_id),
        });
      } else if (status === 'in_revision' && freelancerAddress) {
        await dispatchNotification({
          recipient_address: freelancerAddress,
          sender_address: actor,
          project_id: updated.project_id,
          type: 'revision_requested',
          title: 'Revision Requested on Milestone 🔄',
          message: `A revision was requested for milestone '${updated.title}'. Note: ${revision_note || 'Please review feedback.'}`,
          link: buildProjectLink(updated.project_id),
        });
      } else if (status === 'approved' && freelancerAddress) {
        await dispatchNotification({
          recipient_address: freelancerAddress,
          sender_address: actor,
          project_id: updated.project_id,
          type: 'milestone_approved',
          title: 'Milestone Approved! 💰',
          message: `Milestone '${updated.title}' for project '${projectTitle}' was approved and funds released!`,
          link: buildProjectLink(updated.project_id),
        });
      }
    });

    return res.json({ message: `Milestone ${id} status updated to ${status}`, milestone: milestoneWithProject });
  } catch (err: any) {
    logger.error('Unexpected error updating milestone status:', err);
    return res.status(500).json({ error: 'Internal server error' });
  }
};

/**
 * POST /api/milestones/:id/request-revision
 * Only the project client may request a revision, and only on a submitted milestone.
 */
export const requestRevision = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const actor = getActor(req, res);
    if (!actor) return;

    const id = String(req.params.id || '');
    if (!id) {
      return res.status(400).json({ error: 'Milestone ID is required' });
    }

    const validation = requestRevisionSchema.safeParse(req.body);
    if (!validation.success) {
      return res.status(400).json({
        error: 'Validation failed',
        details: validation.error.issues,
      });
    }

    const { revision_note, revision_checklist, revision_attachments } = validation.data;

    const ctx = await loadMilestoneContext(id, actor);
    if (!ctx) {
      return res.status(404).json({ error: 'Milestone not found' });
    }
    const { milestone, participants, roles } = ctx;

    if (!roles.includes('client')) {
      auditDenied({ action: 'milestone.request_revision', actor, resource: 'milestone', resourceId: id, reason: 'caller is not the project client' });
      return res.status(403).json({ error: 'Forbidden: only the project client may request a revision' });
    }

    if (milestone.status !== 'submitted') {
      return res.status(409).json({
        error: `Cannot request revision for milestone in status '${milestone.status}'. Must be 'submitted'.`,
      });
    }

    const currentRemaining = remainingRevisions(milestone);
    if (currentRemaining <= 0) {
      return res.status(409).json({
        error: 'Revision limit exhausted. No further revisions permitted for this milestone.',
      });
    }

    const newRemaining = currentRemaining - 1;

    const { data: updated, error: updateErr } = await conditionalMilestoneUpdate(id, 'submitted', {
      status: 'in_revision',
      revisions_remaining: newRemaining,
      revision_note,
      ...(revision_checklist ? { revision_checklist } : {}),
      ...(revision_attachments ? { revision_attachments } : {}),
      submitted_at: null,
      auto_release_at: null,
    });

    if (updateErr) {
      logger.error(`Error updating revision on milestone ${id}:`, updateErr);
      return res.status(500).json({ error: 'Failed to record revision' });
    }
    if (!updated) {
      return res.status(409).json({ error: 'Milestone status changed concurrently; reload and retry' });
    }

    const freelancerAddress = participants.freelancerAddress;
    if (freelancerAddress) {
      notificationQueue.enqueue('milestone-revision', () => dispatchNotification({
        recipient_address: freelancerAddress,
        sender_address: actor,
        project_id: milestone.project_id,
        type: 'revision_requested',
        title: 'Revision Requested on Milestone 🔄',
        message: `A formal revision was requested for '${milestone.title}'. Revisions remaining: ${newRemaining}. Note: ${revision_note}`,
        link: buildProjectLink(milestone.project_id),
      }));
    }

    return res.json({
      message: 'Revision requested successfully',
      milestone: {
        ...updated,
        projects: projectSummary(participants),
      },
    });
  } catch (err: any) {
    logger.error('Unexpected error requesting revision:', err);
    return res.status(500).json({ error: 'Internal server error' });
  }
};
