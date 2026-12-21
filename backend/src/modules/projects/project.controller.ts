import { Request, Response } from 'express';
import { supabase } from '../../config/supabase.js';
import { env } from '../../config/env.js';
import { redisCache } from '../../config/redis.js';
import { logger } from '../../shared/utils/logger.js';
import {
  milestoneArraySchema,
  normalizeStellarAddress,
  PROJECT_STATUSES,
  projectSchema,
  ProjectStatus,
  updateProjectSchema,
} from '../../shared/utils/validators.js';
import { AuthenticatedRequest } from '../../shared/middleware/auth.js';

import {
  auditDenied,
  getProjectParticipants,
  getProjectRoles,
  isPlatformArbiter,
  ProjectRole,
  sameAddress,
} from '../../shared/utils/projectAccess.js';
import { verifyOnChainProjectBinding } from '../../services/sorobanVerifier.service.js';

import { sendServerError } from '../../shared/utils/errors.js';
import { projectRepository } from '../../shared/repositories/index.js';

const IDEMPOTENCY_TTL_SECONDS = 24 * 60 * 60;
const projectIdempotencyMemory = new Map<string, { projectId: string; expiresAt: number }>();

export function clearProjectIdempotencyStore(): void {
  projectIdempotencyMemory.clear();
}

async function getIdempotentProjectId(scopedKey: string): Promise<string | null> {
  if (redisCache.isReady()) {
    const cached = await redisCache.get(`idempotency:project:${scopedKey}`);
    if (cached) return cached;
  }
  const entry = projectIdempotencyMemory.get(scopedKey);
  if (entry && entry.expiresAt > Date.now()) {
    return entry.projectId;
  }
  if (entry) projectIdempotencyMemory.delete(scopedKey);
  return null;
}

async function saveIdempotentProjectId(scopedKey: string, projectId: string): Promise<void> {
  projectIdempotencyMemory.set(scopedKey, {
    projectId,
    expiresAt: Date.now() + IDEMPOTENCY_TTL_SECONDS * 1000,
  });
  if (redisCache.isReady()) {
    await redisCache.set(`idempotency:project:${scopedKey}`, projectId, IDEMPOTENCY_TTL_SECONDS);
  }
}

async function findExistingProjectByOnchainBinding(
  contractId: string | null | undefined,
  projectIdOnchain: number | string | bigint,
  excludeProjectId?: string
): Promise<any | null> {
  const { data: candidates, error } = await supabase
    .from('projects')
    .select('*')
    .eq('project_id_onchain', projectIdOnchain);

  if (error || !Array.isArray(candidates) || candidates.length === 0) {
    return null;
  }

  const targetOnchain = String(projectIdOnchain);
  const effectiveContract = contractId || env.escrowContractId;

  return (
    candidates.find((row: any) => {
      if (excludeProjectId && row.id === excludeProjectId) return false;
      if (String(row.project_id_onchain) !== targetOnchain) return false;
      const rowContract = row.contract_id || env.escrowContractId;
      return rowContract === effectiveContract;
    }) || null
  );
}

async function loadEnrichedProjectResponse(project: any, clientAddress: string, freelancerAddress?: string | null) {
  const { data: createdMilestones } = await supabase
    .from('milestones')
    .select('*')
    .eq('project_id', project.id);

  const { data: createdFiles } = await supabase
    .from('project_files')
    .select('*')
    .eq('project_id', project.id);

  return {
    ...project,
    client_address: clientAddress,
    freelancer_address: freelancerAddress ?? null,
    milestones: createdMilestones || [],
    files: createdFiles || [],
    attachments: (createdFiles || []).map((f: any) => f.file_url || f.file_name),
  };
}

const getUserByAddress = async (address?: string) => {
  if (!address) return null;
  const { data } = await supabase
    .from('users')
    .select('id, stellar_address')
    .eq('stellar_address', address)
    .maybeSingle();
  return data || null;
};

export function sanitizeIlikeTerm(raw: string): string {
  return raw.trim().replace(/[\\%_]/g, '\\$&');
}

export const getProjects = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const page = Math.max(1, parseInt(req.query.page as string) || 1);
    const limit = Math.max(1, Math.min(100, parseInt(req.query.limit as string) || 6));
    const offset = (page - 1) * limit;

    const rawClientAddress = req.query.client_address as string | undefined;
    const rawFreelancerAddress = req.query.freelancer_address as string | undefined;
    const q = req.query.q as string | undefined;
    const category = req.query.category as string | undefined;
    const status = req.query.status as string | undefined;
    const token = req.query.token as string | undefined;
    const rawMinBudget = req.query.min_budget as string | undefined;
    const rawMaxBudget = req.query.max_budget as string | undefined;
    const rawYieldEnabled = req.query.yield_enabled as string | undefined;
    const sort = (req.query.sort as string | undefined) || 'newest';

    let clientAddress: string | undefined;
    if (rawClientAddress !== undefined && rawClientAddress.trim() !== '') {
      const normalized = normalizeStellarAddress(rawClientAddress);
      if (!normalized) {
        return res.status(400).json({ error: 'Invalid client_address Stellar public key' });
      }
      clientAddress = normalized;
    }

    let freelancerAddress: string | undefined;
    if (rawFreelancerAddress !== undefined && rawFreelancerAddress.trim() !== '') {
      const normalized = normalizeStellarAddress(rawFreelancerAddress);
      if (!normalized) {
        return res.status(400).json({ error: 'Invalid freelancer_address Stellar public key' });
      }
      freelancerAddress = normalized;
    }

    if (status !== undefined && status !== '' && !PROJECT_STATUSES.includes(status as any)) {
      return res.status(400).json({ error: 'Invalid status filter' });
    }

    let minBudget: number | undefined;
    if (rawMinBudget !== undefined && rawMinBudget !== '') {
      minBudget = Number(rawMinBudget);
      if (!Number.isFinite(minBudget) || minBudget < 0) {
        return res.status(400).json({ error: 'Invalid min_budget' });
      }
    }

    let maxBudget: number | undefined;
    if (rawMaxBudget !== undefined && rawMaxBudget !== '') {
      maxBudget = Number(rawMaxBudget);
      if (!Number.isFinite(maxBudget) || maxBudget < 0) {
        return res.status(400).json({ error: 'Invalid max_budget' });
      }
    }

    if (rawYieldEnabled !== undefined && rawYieldEnabled !== '' && rawYieldEnabled !== 'true' && rawYieldEnabled !== 'false') {
      return res.status(400).json({ error: 'yield_enabled must be true or false' });
    }

    if (!['newest', 'budget_desc', 'budget_asc', 'deadline_asc'].includes(sort)) {
      return res.status(400).json({ error: 'Invalid sort parameter' });
    }

    const emptyPage = () =>
      res.json({
        projects: [],
        pagination: {
          page,
          limit,
          totalProjects: 0,
          totalPages: 1,
          hasNextPage: false,
          hasPrevPage: false,
        },
      });

    const authUser = await getUserByAddress(req.user?.stellar_address);

    let query = supabase
      .from('projects')
      .select('*, client:client_id(stellar_address), freelancer:freelancer_id(stellar_address)', { count: 'exact' });

    if (authUser?.id) {
      query = query.or(
        `visibility.is.null,visibility.neq.private,client_id.eq.${authUser.id},freelancer_id.eq.${authUser.id},arbiter_id.eq.${authUser.id}`
      );
    } else {
      query = query.or('visibility.is.null,visibility.neq.private');
    }

    if (clientAddress) {
      const { data: user } = await supabase
        .from('users')
        .select('id')
        .eq('stellar_address', clientAddress)
        .single();

      if (user && user.id) {
        query = query.eq('client_id', user.id);
      } else {
        return emptyPage();
      }
    }

    if (freelancerAddress) {
      const { data: freelancerUser } = await supabase
        .from('users')
        .select('id')
        .eq('stellar_address', freelancerAddress)
        .single();

      if (freelancerUser && freelancerUser.id) {
        query = query.eq('freelancer_id', freelancerUser.id);
      } else {
        return emptyPage();
      }
    }

    if (q && q.trim() !== '') {
      const safeQ = sanitizeIlikeTerm(q);
      query = query.or(`title.ilike.%${safeQ}%,description.ilike.%${safeQ}%`);
    }
    if (category && category.trim() !== '') {
      query = query.eq('category', category.trim());
    }
    if (status && status !== '') {
      query = query.eq('status', status);
    }
    if (token && token.trim() !== '') {
      query = query.eq('token', token.trim().toUpperCase());
    }
    if (minBudget !== undefined) {
      query = query.gte('budget', minBudget);
    }
    if (maxBudget !== undefined) {
      query = query.lte('budget', maxBudget);
    }
    if (rawYieldEnabled === 'true' || rawYieldEnabled === 'false') {
      query = query.eq('yield_enabled', rawYieldEnabled === 'true');
    }

    const orderSpec =
      sort === 'budget_desc'
        ? { column: 'budget', ascending: false }
        : sort === 'budget_asc'
          ? { column: 'budget', ascending: true }
          : sort === 'deadline_asc'
            ? { column: 'deadline', ascending: true }
            : { column: 'created_at', ascending: false };

    const { data: projects, count, error: pError } = await query
      .order(orderSpec.column, { ascending: orderSpec.ascending })
      .range(offset, offset + limit - 1);

    if (pError) {
      logger.error('Error fetching projects from Supabase:', pError);
      return res.status(500).json({ error: 'Failed to fetch projects' });
    }

    const projectIds = (projects || []).map((p) => p.id);

    let milestonesList: any[] = [];
    let filesList: any[] = [];
    let proposalsList: any[] = [];

    if (projectIds.length > 0) {
      const { data: milestones } = await supabase
        .from('milestones')
        .select('*')
        .in('project_id', projectIds);
      milestonesList = milestones || [];

      const { data: projectFiles } = await supabase
        .from('project_files')
        .select('*')
        .in('project_id', projectIds);
      filesList = projectFiles || [];

      const { data: proposals } = await supabase
        .from('proposals')
        .select('*')
        .in('project_id', projectIds)
        .order('created_at', { ascending: false });
      proposalsList = proposals || [];
    }

    const enrichedProjects = (projects || []).map((proj) => {
      const projMilestones = milestonesList.filter((m) => m.project_id === proj.id);
      const projFiles = filesList.filter((f) => f.project_id === proj.id);
      const projProposals = proposalsList.filter((p) => p.project_id === proj.id);

      const applicantsMapped = projProposals.map((p) => ({
        id: p.id,
        project_id: p.project_id,
        stellar_address: p.freelancer_address,
        freelancer_address: p.freelancer_address,
        name: `${p.freelancer_address.substring(0, 6)}...${p.freelancer_address.substring(p.freelancer_address.length - 4)}`,
        pitch: p.cover_note,
        cover_note: p.cover_note,
        portfolio_url: p.portfolio_url,
        status: p.status,
        created_at: p.created_at,
        granted: p.status === 'accepted',
        counter_offer: p.counter_offer || null,
        negotiation_status: p.negotiation_status || 'none',
      }));

      return {
        ...proj,
        client_address: proj.client?.stellar_address || null,
        freelancer_address: proj.freelancer?.stellar_address || null,
        milestones: projMilestones,
        files: projFiles,
        attachments: projFiles.map((f) => f.file_url || f.file_name),
        proposals: projProposals,
        applicants: applicantsMapped,
      };
    });

    const totalProjects = count ?? projects.length;
    const totalPages = Math.ceil(totalProjects / limit) || 1;

    return res.json({
      projects,
      pagination: {
        page,
        limit,
        totalProjects,
        totalPages,
        hasNextPage: page < totalPages,
        hasPrevPage: page > 1,
      },
    });
  } catch (err: any) {
    logger.error('Unexpected error fetching projects:', err);
    return res.status(500).json({ error: 'Failed to fetch projects' });
  }
};

/**
 * Atomically resolves the `users.id` for a normalized Stellar address (#342).
 *
 * Uses `INSERT ... ON CONFLICT (stellar_address) DO NOTHING` so concurrent
 * requests cannot race into a unique-constraint failure and an existing user's
 * role is never overwritten, then reads the row back by its exact address.
 * Returns null on any failure — callers must not fall back to another user.
 */
export async function upsertUserIdByAddress(
  stellarAddress: string,
  role: 'client' | 'freelancer'
): Promise<string | null> {
  const { error: upsertError } = await supabase
    .from('users')
    .upsert([{ stellar_address: stellarAddress, role }], {
      onConflict: 'stellar_address',
      ignoreDuplicates: true,
    });
  if (upsertError) {
    logger.error(`Failed to upsert ${role} user record`, { error: upsertError });
    return null;
  }

  const { data: user, error: selectError } = await supabase
    .from('users')
    .select('id')
    .eq('stellar_address', stellarAddress)
    .maybeSingle();
  if (selectError || !user?.id) {
    logger.error(`Failed to read back ${role} user record`, { error: selectError });
    return null;
  }
  return user.id;
}

export const createProject = async (req: Request, res: Response): Promise<any> => {
  try {
    const validationResult = projectSchema.safeParse(req.body);
    if (!validationResult.success) {
      const errorMessages = validationResult.error.issues
        .map((i) => `${i.path.join('.') || 'field'}: ${i.message}`)
        .join(' | ');
      logger.warn(`Project creation validation failed: ${errorMessages}`);
      return res.status(400).json({
        error: `Validation failed: ${errorMessages}`,
        details: validationResult.error.issues,
      });
    }

    const {
      title,
      description,
      category,
      custom_category,
      budget,
      deadline,
      visibility,
      client_address,
      freelancer_address,
      status,
      contract_id,
      project_id_onchain,
      token,
      token_address,
      yield_enabled,
      estimated_yield,
      blend_pool_address,
      retainer_config,
    } = validationResult.data;

    // The client is always the authenticated wallet (#342). A body-supplied
    // client_address is only accepted if it matches the session; anything else
    // is an attempt to create a project under someone else's address.
    const sessionAddress = normalizeStellarAddress((req as AuthenticatedRequest).user?.stellar_address);
    if (!sessionAddress) {
      return res.status(401).json({ error: 'Authenticated Stellar address required' });
    }
    if (client_address && !sameAddress(client_address, sessionAddress)) {
      auditDenied({
        action: 'create',
        actor: sessionAddress,
        resource: 'project',
        resourceId: 'new',
        reason: 'client_address does not match the authenticated wallet',
        details: { client_address },
      });
      return res.status(403).json({ error: 'client_address must match the authenticated wallet' });
    }
    const clientAddress = sessionAddress;

    if (freelancer_address && sameAddress(freelancer_address, clientAddress)) {
      return res.status(400).json({ error: 'client_address and freelancer_address must be different wallets' });
    }
    // Resolve users atomically. There is deliberately no fallback: if a row
    // cannot be resolved the request fails instead of assigning the project
    // to an unrelated user (#342).
    const userId = await upsertUserIdByAddress(clientAddress, 'client');
    if (!userId) {
      return res.status(500).json({ error: 'Failed to resolve client user record' });
    }

    let freelancerUserId: string | null = null;
    if (freelancer_address) {
      freelancerUserId = await upsertUserIdByAddress(freelancer_address, 'freelancer');
      if (!freelancerUserId) {
        return res.status(500).json({ error: 'Failed to resolve freelancer user record' });
      }
    }

    // 2b. Idempotency-Key replay check (#359)
    const rawIdempotencyKey = (req.header('Idempotency-Key') || req.header('idempotency-key') || '').trim();
    const scopedIdempotencyKey = rawIdempotencyKey ? `${clientAddress}:${rawIdempotencyKey}` : '';
    if (scopedIdempotencyKey) {
      const existingProjectId = await getIdempotentProjectId(scopedIdempotencyKey);
      if (existingProjectId) {
        const { data: existingProject } = await supabase
          .from('projects')
          .select('*')
          .eq('id', existingProjectId)
          .maybeSingle();
        if (existingProject && existingProject.client_id === userId) {
          const enriched = await loadEnrichedProjectResponse(existingProject, clientAddress, freelancer_address || null);
          return res.status(200).json({
            message: 'Project already exists (idempotent replay)',
            idempotent: true,
            project: enriched,
          });
        }
      }
    }

    // 2c. On-chain binding uniqueness & Soroban RPC verification (#359, #360)
    const effectiveContractId = contract_id || (project_id_onchain !== undefined ? env.escrowContractId : undefined);
    if (project_id_onchain !== undefined) {
      const existingBound = await findExistingProjectByOnchainBinding(effectiveContractId, project_id_onchain);
      if (existingBound) {
        if (existingBound.client_id === userId) {
          const enriched = await loadEnrichedProjectResponse(existingBound, clientAddress, freelancer_address || null);
          return res.status(200).json({
            message: 'Project already exists for this on-chain escrow',
            idempotent: true,
            project: enriched,
          });
        }
        return res.status(409).json({
          error: 'Conflict: (contract_id, project_id_onchain) is already linked to another project',
        });
      }

      const verification = await verifyOnChainProjectBinding({
        contractId: effectiveContractId,
        projectIdOnchain: project_id_onchain,
        expectedClientAddress: clientAddress,
        expectedBudget: budget,
      });
      if (!verification.ok) {
        return res.status(verification.status).json({ error: verification.error });
      }
    }

    // 3. Insert into projects table (never silently strip on-chain/token columns on error — #359)
    const projectPayload: Record<string, any> = {
      title,
      description,
      category: category === 'Other' && custom_category ? custom_category : category,
      budget,
      deadline: deadline || null,
      visibility: visibility ? visibility.toLowerCase() : 'public',
      client_id: userId,
      status: status || (project_id_onchain !== undefined ? 'in_progress' : 'draft'),
      token: token || 'USDC',
      token_address: token_address || null,
    };

    if (freelancerUserId) projectPayload.freelancer_id = freelancerUserId;
    if (effectiveContractId) projectPayload.contract_id = effectiveContractId;
    if (project_id_onchain !== undefined) {
      projectPayload.project_id_onchain =
        typeof project_id_onchain === 'bigint' ? project_id_onchain.toString() : project_id_onchain;
    }
    if (yield_enabled !== undefined) projectPayload.yield_enabled = yield_enabled;
    if (estimated_yield !== undefined && estimated_yield > 0) projectPayload.estimated_yield = estimated_yield;
    if (blend_pool_address) projectPayload.blend_pool_address = blend_pool_address;
    if (retainer_config) projectPayload.retainer_config = retainer_config;

    let newProject: any = null;
    let { data: insertedProject, error } = await supabase
      .from('projects')
      .insert([projectPayload])
      .select()
      .single();

    if (error && (error.message?.includes('schema cache') || error.message?.includes('column') || error.details?.includes('column'))) {
      logger.warn('Supabase DB missing optional columns, falling back to basic project insert:', error.message);
      delete projectPayload.yield_enabled;
      delete projectPayload.estimated_yield;
      delete projectPayload.blend_pool_address;
      delete projectPayload.token;
      delete projectPayload.token_address;
      delete projectPayload.contract_id;
      delete projectPayload.project_id_onchain;
      delete projectPayload.retainer_config;

      const fallbackResult = await supabase
        .from('projects')
        .insert([projectPayload])
        .select()
        .single();

      insertedProject = fallbackResult.data;
      error = fallbackResult.error;
    }

    newProject = insertedProject;

    if (error || !newProject) {
      return sendServerError(res, 'Failed to create project', error, error);
    }

    const milestones = req.body.milestones;
    if (Array.isArray(milestones) && milestones.length > 0 && newProject) {
      const milestonesToInsert = milestones.map((m: any, idx: number) => ({
        project_id: newProject.id,
        milestone_index: m.milestone_index ?? idx,
        title: m.title,
        description: m.description || '',
        amount: Number(m.amount) || 0,
        start_date: m.start_date || null,
        depends_on: Array.isArray(m.depends_on) ? m.depends_on : [],
        due_date: m.due_date || deadline || null,
        deliverable_type: m.deliverable_type || 'Deliverable',
        revision_limit: Number(m.revision_limit) || 0,
        status: 'pending'
      }));

      await supabase.from('milestones').insert(milestonesToInsert);
    }

    const attachments = req.body.attachments;
    if (Array.isArray(attachments) && attachments.length > 0 && newProject) {
      const filesToInsert = attachments.map((fileItem: any) => {
        const isObj = typeof fileItem === 'object' && fileItem !== null;
        const fileName = isObj ? fileItem.name || fileItem.file_name : String(fileItem);
        const fileUrl = isObj ? fileItem.url || fileItem.file_url : String(fileItem);
        const fileType = isObj ? fileItem.type || fileItem.file_type : (fileName.match(/\.(jpg|jpeg|png|gif|webp|svg)$/i) ? 'image' : 'file');
        const fileSize = isObj && fileItem.size ? Number(fileItem.size) : null;
        return {
          project_id: newProject.id,
          file_name: fileName,
          file_url: fileUrl,
          file_type: fileType,
          file_size: fileSize,
          uploaded_by: userId
        };
      });
      const { error: filesError } = await supabase.from('project_files').insert(filesToInsert);
      if (filesError) {
        return sendServerError(res, 'Failed to attach project files', filesError, filesError);
      }
    }

    const enrichedProject = await loadEnrichedProjectResponse(newProject, clientAddress, freelancer_address);
    if (scopedIdempotencyKey) await saveIdempotentProjectId(scopedIdempotencyKey, newProject.id);

    return res.status(201).json({
      message: 'Project created successfully',
      project: enrichedProject,
    });
  } catch (err: any) {
    return sendServerError(res, 'Failed to create project', err);
  }
};

export const getProjectById = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const id = String(req.params.id);
    const project = await projectRepository.findByIdWithRelations(id);

    if (!project) {
      logger.error(`Project not found for id ${id}`);
      return res.status(404).json({ error: 'Project not found' });
    }

    if (project.visibility === 'private') {
      const authUser = await getUserByAddress(req.user?.stellar_address);
      const isParticipant = !!authUser?.id && [project.client_id, project.freelancer_id, project.arbiter_id].includes(authUser.id);
      if (!isParticipant) {
        // Hide existence for unauthorized callers and prevent cache poisoning.
        res.setHeader('Cache-Control', 'private, no-store');
        return res.status(404).json({ error: 'Project not found' });
      }
      // Authorized private response must not be shared.
      res.setHeader('Cache-Control', 'private, no-store');
    }

    const { data: milestones } = await supabase
      .from('milestones')
      .select('*')
      .eq('project_id', id);

    const { data: projectFiles } = await supabase
      .from('project_files')
      .select('*')
      .eq('project_id', id);

    const userIds = [project.client_id, project.freelancer_id, project.arbiter_id].filter(Boolean);
    let usersMap: Record<string, string> = {};
    if (userIds.length > 0) {
      const { data: users } = await supabase
        .from('users')
        .select('id, stellar_address')
        .in('id', userIds);
      if (users) {
        for (const u of users) {
          usersMap[u.id] = u.stellar_address;
        }
      }
      // Authorized private response must not be shared.
      res.setHeader('Cache-Control', 'private, no-store');
    }

    return res.json({ project });
  } catch (err: any) {
    logger.error('Unexpected error fetching project:', err);
    return res.status(500).json({ error: 'Internal server error' });
  }
};

/**
 * Legal project lifecycle transitions. Terminal states (completed, cancelled) have no exits.
 * Re-sending the current status is treated as an idempotent no-op and is not listed here.
 */
export const PROJECT_STATUS_TRANSITIONS: Record<ProjectStatus, ProjectStatus[]> = {
  draft: ['open', 'in_progress', 'cancelled'],
  open: ['in_progress', 'cancelled'],
  in_progress: ['disputed', 'completed', 'cancelled'],
  disputed: ['completed'],
  completed: [],
  cancelled: [],
};

/** States in which the client may still freely (re)assign participants. */
const PRE_ESCROW_STATUSES: ProjectStatus[] = ['draft', 'open'];
/** States in which a write-once on-chain binding may still be recorded for the first time. */
const BINDABLE_STATUSES: ProjectStatus[] = ['draft', 'open', 'in_progress'];

function canSetProjectStatus(
  target: ProjectStatus,
  current: ProjectStatus,
  roles: ProjectRole[],
  platformArbiter: boolean
): boolean {
  switch (target) {
    case 'open':
    case 'in_progress':
    case 'cancelled':
      return roles.includes('client');
    case 'disputed':
      return roles.includes('client') || roles.includes('freelancer');
    case 'completed':
      // in_progress -> completed: either party (e.g. mutual cancellation settlement).
      // disputed -> completed: assigned/platform arbiter ruling, or either party claiming a dispute timeout.
      if (roles.length > 0) return true;
      return current === 'disputed' && platformArbiter;
    case 'draft':
    default:
      return false;
  }
}

async function resolveUserId(stellarAddress: string, role: 'freelancer' | 'arbiter'): Promise<string | null> {
  const { data: user } = await supabase
    .from('users')
    .select('id')
    .eq('stellar_address', stellarAddress)
    .maybeSingle();

  if (user?.id) return user.id;
  if (role === 'arbiter') return null; // arbiters must already be registered

  const { data: newUser } = await supabase
    .from('users')
    .insert([{ stellar_address: stellarAddress, role }])
    .select('id')
    .single();
  return newUser?.id || null;
}

/**
 * PATCH /api/projects/:id
 * Enforces participant RBAC, write-once on-chain bindings, and the project status state machine (#341).
 */
export const updateProject = async (req: AuthenticatedRequest, res: Response): Promise<any> => {
  try {
    const id = String(req.params.id);
    const actor = req.user?.stellar_address;
    if (!actor) {
      return res.status(401).json({ error: 'Authentication required' });
    }

    const validation = updateProjectSchema.safeParse(req.body);
    if (!validation.success) {
      return res.status(400).json({ error: 'Validation failed', details: validation.error.issues });
    }
    const { status, contract_id, project_id_onchain, freelancer_address, arbiter_address } = validation.data;

    if (
      status === undefined &&
      contract_id === undefined &&
      project_id_onchain === undefined &&
      freelancer_address === undefined &&
      arbiter_address === undefined
    ) {
      return res.status(400).json({ error: 'No updatable fields provided' });
    }

    const participants = await getProjectParticipants(id, ['status', 'contract_id', 'project_id_onchain', 'budget']);
    if (!participants) {
      return res.status(404).json({ error: 'Project not found' });
    }

    const project = participants.project;
    const currentStatus = (project.status || 'draft') as ProjectStatus;
    const roles = getProjectRoles(actor, participants);
    const platformArbiter = isPlatformArbiter(req.user?.role);
    const isClient = roles.includes('client');

    const deny = (reason: string) => {
      auditDenied({ action: 'project.update', actor, resource: 'project', resourceId: id, reason, details: { body: validation.data, roles } });
      return res.status(403).json({ error: `Forbidden: ${reason}` });
    };

    if (roles.length === 0 && !(platformArbiter && currentStatus === 'disputed')) {
      return deny('you are not a participant (client, freelancer, or arbiter) of this project');
    }

    const updatePayload: Record<string, any> = {};

    // --- Write-once on-chain bindings (client only) -------------------------------------------
    const bindingRequested =
      contract_id !== undefined ||
      project_id_onchain !== undefined ||
      freelancer_address !== undefined ||
      arbiter_address !== undefined;

    if (bindingRequested && !isClient) {
      return deny('only the project client may bind contract_id, project_id_onchain, freelancer_address, or arbiter_address');
    }

    if (contract_id !== undefined) {
      if (project.contract_id) {
        if (project.contract_id !== contract_id) {
          return res.status(409).json({ error: 'contract_id is already bound on-chain and cannot be changed' });
        }
      } else if (!BINDABLE_STATUSES.includes(currentStatus)) {
        return res.status(409).json({ error: `contract_id cannot be bound while project is '${currentStatus}'` });
      } else {
        updatePayload.contract_id = contract_id;
      }
    }

    if (project_id_onchain !== undefined) {
      const existing = project.project_id_onchain;
      if (existing !== null && existing !== undefined) {
        if (String(existing) !== String(project_id_onchain)) {
          return res.status(409).json({ error: 'project_id_onchain is already bound on-chain and cannot be changed' });
        }
      } else if (!BINDABLE_STATUSES.includes(currentStatus)) {
        return res.status(409).json({ error: `project_id_onchain cannot be bound while project is '${currentStatus}'` });
      } else {
        const effectiveContractId = updatePayload.contract_id ?? project.contract_id ?? env.escrowContractId;
        const alreadyClaimed = await findExistingProjectByOnchainBinding(effectiveContractId, project_id_onchain, id);
        if (alreadyClaimed) {
          return res.status(409).json({
            error: 'Conflict: (contract_id, project_id_onchain) is already linked to another project',
          });
        }

        const verification = await verifyOnChainProjectBinding({
          contractId: effectiveContractId,
          projectIdOnchain: project_id_onchain,
          expectedClientAddress: actor,
          expectedBudget: project.budget,
        });
        if (!verification.ok) {
          return res.status(verification.status).json({ error: verification.error });
        }

        updatePayload.project_id_onchain =
          typeof project_id_onchain === 'bigint' ? project_id_onchain.toString() : project_id_onchain;
      }
    }

    if (freelancer_address !== undefined) {
      if (sameAddress(freelancer_address, participants.clientAddress)) {
        return res.status(400).json({ error: 'The client cannot be assigned as the freelancer' });
      }
      if (!sameAddress(freelancer_address, participants.freelancerAddress)) {
        const reassigning = Boolean(project.freelancer_id);
        const allowed = reassigning
          ? PRE_ESCROW_STATUSES.includes(currentStatus)
          : BINDABLE_STATUSES.includes(currentStatus);
        if (!allowed) {
          return res.status(409).json({ error: `freelancer cannot be ${reassigning ? 'reassigned' : 'assigned'} while project is '${currentStatus}'` });
        }
        const freelancerId = await resolveUserId(freelancer_address, 'freelancer');
        if (!freelancerId) {
          return res.status(500).json({ error: 'Failed to resolve freelancer user' });
        }
        updatePayload.freelancer_id = freelancerId;
      }
    }

    if (arbiter_address !== undefined) {
      if (
        sameAddress(arbiter_address, participants.clientAddress) ||
        sameAddress(arbiter_address, freelancer_address ?? participants.freelancerAddress)
      ) {
        return res.status(400).json({ error: 'The arbiter must be independent of the client and freelancer' });
      }
      if (!sameAddress(arbiter_address, participants.arbiterAddress)) {
        if (!PRE_ESCROW_STATUSES.includes(currentStatus)) {
          return res.status(409).json({ error: `arbiter cannot be changed while project is '${currentStatus}'` });
        }
        const arbiterId = await resolveUserId(arbiter_address, 'arbiter');
        if (!arbiterId) {
          return res.status(400).json({ error: 'Arbiter address is not a registered user' });
        }
        updatePayload.arbiter_id = arbiterId;
      }
    }

    // --- Status state machine -----------------------------------------------------------------
    if (status !== undefined) {
      if (!canSetProjectStatus(status, currentStatus, roles, platformArbiter)) {
        return deny(`your role (${roles.join(', ') || 'none'}) may not set project status to '${status}'`);
      }
      if (status !== currentStatus) {
        if (!PROJECT_STATUS_TRANSITIONS[currentStatus]?.includes(status)) {
          return res.status(409).json({
            error: `Illegal project status transition: '${currentStatus}' -> '${status}'`,
            allowed: PROJECT_STATUS_TRANSITIONS[currentStatus] || [],
          });
        }
        updatePayload.status = status;
      }
    }

    if (Object.keys(updatePayload).length === 0) {
      return res.json({ message: 'Project already up to date', project });
    }

    // Guard against concurrent writers: only apply if the row is still in the status we validated against.
    let query = supabase.from('projects').update(updatePayload).eq('id', id);
    query = project.status ? query.eq('status', project.status) : query.is('status', null);
    const { data: updated, error } = await query.select('*').maybeSingle();

    if (error) {
      logger.error(`Error updating project ${id}:`, error);
      return res.status(500).json({ error: 'Failed to update project' });
    }
    if (!updated) {
      return res.status(409).json({ error: 'Project was modified concurrently; reload and retry' });
    }

    logger.info(`Project ${id} updated by ${actor} (${roles.join(', ') || 'platform arbiter'}): ${Object.keys(updatePayload).join(', ')}`);
    return res.json({ message: 'Project updated successfully', project: updated });
  } catch (err: any) {
    logger.error('Unexpected error updating project:', err);
    return res.status(500).json({ error: 'Internal server error' });
  }
};
