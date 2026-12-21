import { z } from 'zod';
import {
  apiErrorSchema,
  authVerifySchema,
  connectWalletSchema,
  counterOfferSchema,
  createDisputeSchema,
  createMilestonesRequestSchema,
  disputeEvidenceSchema,
  milestoneSchema,
  notificationPreferencesSchema,
  presignedUploadSchema,
  PROJECT_STATUSES,
  projectAttachmentSchema,
  projectSchema,
  proposalSchema,
  requestRevisionSchema,
  resolveDisputeSchema,
  reviewSchema,
  sendMessageSchema,
  updateMilestoneStatusSchema,
  updateProjectSchema,
  updateProposalStatusSchema,
} from '../shared/utils/validators.js';

export type JsonSchemaObject = Record<string, unknown>;

export interface OpenApiDocument {
  openapi: '3.1.0';
  jsonSchemaDialect: string;
  info: {
    title: string;
    version: string;
    description: string;
    license: { name: string };
  };
  servers: Array<{ url: string; description: string }>;
  tags: Array<{ name: string; description: string }>;
  components: {
    securitySchemes: Record<string, Record<string, unknown>>;
    schemas: Record<string, JsonSchemaObject>;
  };
  paths: Record<string, Record<string, Record<string, unknown>>>;
}

export interface DiscoveredRoute {
  method: string;
  path: string;
}

const SEP10_SECURITY = [{ cookieAuth: [] }, { bearerAuth: [] }];
const SSE_SECURITY = [{ cookieAuth: [] }, { bearerAuth: [] }, { sseTicketAuth: [] }];
const OPTIONAL_SEP10_SECURITY = [{}, { cookieAuth: [] }, { bearerAuth: [] }];

/**
 * Converts a Zod v4 schema into an OpenAPI 3.1 / JSON Schema Draft 2020-12 schema object
 * using native `z.toJSONSchema()` in `io: 'input'` mode so request payloads with transforms
 * and bigints serialize cleanly without duplicating definitions (#482).
 */
export function zodToOpenApiSchema(schema: z.ZodType<any, any>): JsonSchemaObject {
  const raw = z.toJSONSchema(schema, {
    target: 'draft-2020-12',
    io: 'input',
    unrepresentable: 'any',
  }) as JsonSchemaObject;
  const { $schema: _ignored, ...rest } = raw;
  return rest;
}

function jsonRequestBody(schemaName: string, description: string, required = true) {
  return {
    required,
    description,
    content: {
      'application/json': {
        schema: { $ref: `#/components/schemas/${schemaName}` },
      },
    },
  };
}

function errorResponse(description: string) {
  return {
    description,
    content: {
      'application/json': {
        schema: { $ref: '#/components/schemas/ApiError' },
      },
    },
  };
}

function jsonResponse(description: string, schema: JsonSchemaObject = { type: 'object' }) {
  return {
    description,
    content: {
      'application/json': {
        schema,
      },
    },
  };
}

function pathParam(name: string, description: string) {
  return {
    name,
    in: 'path',
    required: true,
    description,
    schema: { type: 'string' },
  };
}

function queryParam(
  name: string,
  description: string,
  schema: JsonSchemaObject = { type: 'string' },
  required = false
) {
  return {
    name,
    in: 'query',
    required,
    description,
    schema,
  };
}

/**
 * Programmatically builds the OpenAPI 3.1.0 specification directly from the shared Zod
 * validators in `shared/utils/validators.ts` (#482).
 */
export function generateOpenApiSpec(options: { serverUrl?: string } = {}): OpenApiDocument {
  const serverUrl = options.serverUrl || '/';
  const webAuth = {
    get: {
      tags: ['Auth'],
      summary: 'Issue a Stellar SEP-0010 authentication challenge transaction',
      parameters: [
        queryParam('account', 'Stellar Ed25519 public key (G...) to authenticate'),
        queryParam('address', 'Alias for account query parameter'),
      ],
      responses: {
        '200': jsonResponse('Server-signed SEP-0010 challenge XDR'),
        '400': errorResponse('Missing or invalid Stellar public key'),
      },
    },
    post: {
      tags: ['Auth'],
      summary: 'Verify a client-signed SEP-0010 challenge XDR and establish a session',
      requestBody: jsonRequestBody('AuthVerifyRequest', 'Signed SEP-0010 challenge XDR and optional registration email'),
      responses: {
        '200': jsonResponse('Existing user authenticated; sets HttpOnly JWT cookie and returns token'),
        '201': jsonResponse('New user registered and authenticated'),
        '400': errorResponse('Invalid challenge transaction XDR'),
        '401': errorResponse('Invalid signature or replayed/expired challenge'),
        '403': jsonResponse('Signature verified; registration email required'),
      },
    },
  };

  return {
    openapi: '3.1.0',
    jsonSchemaDialect: 'https://json-schema.org/draft/2020-12/schema',
    info: {
      title: 'TrustPay Escrow API',
      version: '1.0.0',
      description:
        'Open-source Stellar / Soroban milestone escrow API with SEP-0010 Web Authentication, ' +
        'CSRF protection on cookie-authenticated mutations, real-time SSE streams, dispute resolution, and Blend yield analytics.',
      license: { name: 'MIT' },
    },
    servers: [
      {
        url: serverUrl,
        description: 'Active TrustPay Escrow API server',
      },
    ],
    tags: [
      { name: 'Auth', description: 'Stellar SEP-0010 cryptographic challenge-response authentication & SSE tickets' },
      { name: 'Projects', description: 'Escrow project lifecycle, file uploads, and mutual reviews' },
      { name: 'Milestones', description: 'Milestone creation, submission/approval FSM transitions, and revision requests' },
      { name: 'Proposals', description: 'Freelancer proposals and two-way counter-offer negotiation' },
      { name: 'Disputes', description: 'Escrow dispute lifecycle, evidence submission, and arbiter resolution' },
      { name: 'Messages', description: 'Participant-authorized project messaging and real-time SSE chat streams' },
      { name: 'Notifications', description: 'User notifications and real-time SSE push gateway' },
      { name: 'Users', description: 'Wallet connection, notification preferences, and public reputation scorecards' },
      { name: 'Analytics', description: 'Public escrow TVL and settlement volume analytics' },
      { name: 'Blend', description: 'Blend Protocol DeFi yield pool rates and utilization metrics' },
      { name: 'System', description: 'Health probes and OpenAPI documentation endpoints' },
    ],
    components: {
      securitySchemes: {
        cookieAuth: {
          type: 'apiKey',
          in: 'cookie',
          name: 'token',
          description:
            'HttpOnly JWT session cookie issued by POST /api/auth/verify after Stellar SEP-0010 verification. ' +
            'Mutating requests authenticated via cookies must pass CSRF Origin/Referer and JSON/custom-header checks.',
        },
        bearerAuth: {
          type: 'http',
          scheme: 'bearer',
          bearerFormat: 'JWT',
          description: 'SEP-0010 JWT passed via the Authorization: Bearer <jwt> header.',
        },
        sseTicketAuth: {
          type: 'apiKey',
          in: 'query',
          name: 'ticket',
          description: 'Single-use 30-second opaque SSE stream ticket minted by POST /api/auth/sse-ticket.',
        },
      },
      schemas: {
        ApiError: zodToOpenApiSchema(apiErrorSchema),
        AuthVerifyRequest: zodToOpenApiSchema(authVerifySchema),
        CreateProjectRequest: zodToOpenApiSchema(projectSchema),
        UpdateProjectRequest: zodToOpenApiSchema(updateProjectSchema),
        ProjectAttachment: zodToOpenApiSchema(projectAttachmentSchema),
        PresignedUploadRequest: zodToOpenApiSchema(presignedUploadSchema),
        MilestoneInput: zodToOpenApiSchema(milestoneSchema),
        CreateMilestonesRequest: zodToOpenApiSchema(createMilestonesRequestSchema),
        UpdateMilestoneStatusRequest: zodToOpenApiSchema(updateMilestoneStatusSchema),
        RequestRevisionRequest: zodToOpenApiSchema(requestRevisionSchema),
        CreateProposalRequest: zodToOpenApiSchema(proposalSchema),
        UpdateProposalStatusRequest: zodToOpenApiSchema(updateProposalStatusSchema),
        CounterOfferRequest: zodToOpenApiSchema(counterOfferSchema),
        CreateReviewRequest: zodToOpenApiSchema(reviewSchema),
        CreateDisputeRequest: zodToOpenApiSchema(createDisputeSchema),
        DisputeEvidenceRequest: zodToOpenApiSchema(disputeEvidenceSchema),
        ResolveDisputeRequest: zodToOpenApiSchema(resolveDisputeSchema),
        ConnectWalletRequest: zodToOpenApiSchema(connectWalletSchema),
        NotificationPreferencesRequest: zodToOpenApiSchema(notificationPreferencesSchema),
        SendMessageRequest: zodToOpenApiSchema(sendMessageSchema),
      },
    },
    paths: {
      '/api/analytics': {
        get: {
          tags: ['Analytics'],
          summary: 'Get escrow TVL and settlement analytics',
          parameters: [
            queryParam('days', 'Rolling time window in days', { type: 'integer', enum: [30, 90, 365] }),
          ],
          responses: {
            '200': jsonResponse('Locked capital and daily settlement metrics'),
            '400': errorResponse('Invalid days window'),
            '500': errorResponse('Internal server error'),
          },
        },
      },

      '/.well-known/stellar.toml': {
        get: {
          tags: ['Auth'],
          summary: 'Discover the Stellar network, signing key, and web authentication URL',
          responses: {
            '200': {
              description: 'SEP-0001 Stellar discovery document',
              content: { 'text/plain': { schema: { type: 'string' } } },
            },
          },
        },
      },

      '/api/auth': webAuth,
      '/api/auth/challenge': { get: webAuth.get },
      '/api/auth/verify': { post: webAuth.post },

      '/api/auth/me': {
        get: {
          tags: ['Auth'],
          summary: 'Get the authenticated user profile',
          security: SEP10_SECURITY,
          responses: {
            '200': jsonResponse('Authenticated user profile'),
            '401': errorResponse('Authentication required'),
          },
        },
      },

      '/api/auth/sse-ticket': {
        post: {
          tags: ['Auth'],
          summary: 'Mint a 30-second single-use opaque ticket for SSE EventSource connections',
          security: SEP10_SECURITY,
          responses: {
            '200': jsonResponse('Opaque SSE ticket and expiry in seconds'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('CSRF validation failed'),
          },
        },
      },

      '/api/auth/logout': {
        post: {
          tags: ['Auth'],
          summary: 'Clear active session cookies',
          responses: {
            '200': jsonResponse('Logged out successfully'),
            '403': errorResponse('CSRF validation failed'),
          },
        },
      },

      '/api/projects': {
        get: {
          tags: ['Projects'],
          summary: 'List and filter escrow projects',
          security: OPTIONAL_SEP10_SECURITY,
          parameters: [
            queryParam('page', 'Page number (1-indexed)', { type: 'integer', minimum: 1 }),
            queryParam('limit', 'Items per page (1-100)', { type: 'integer', minimum: 1, maximum: 100 }),
            queryParam('client_address', 'Filter by client Stellar G... address'),
            queryParam('freelancer_address', 'Filter by freelancer Stellar G... address'),
            queryParam('q', 'Search term across title and description'),
            queryParam('category', 'Filter by project category'),
            queryParam('status', 'Filter by project status', { type: 'string', enum: [...PROJECT_STATUSES] }),
            queryParam('token', 'Filter by settlement token (USDC, EURC, XLM, PYUSD)'),
            queryParam('min_budget', 'Minimum project budget', { type: 'number', minimum: 0 }),
            queryParam('max_budget', 'Maximum project budget', { type: 'number', minimum: 0 }),
            queryParam('yield_enabled', 'Filter by Blend yield opt-in', { type: 'string', enum: ['true', 'false'] }),
            queryParam('sort', 'Sort order', {
              type: 'string',
              enum: ['newest', 'budget_desc', 'budget_asc', 'deadline_asc'],
            }),
          ],
          responses: {
            '200': jsonResponse('Paginated list of accessible projects'),
            '400': errorResponse('Invalid filter parameter'),
          },
        },
        post: {
          tags: ['Projects'],
          summary: 'Create a new escrow project',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('CreateProjectRequest', 'Project payload and optional initial milestones'),
          responses: {
            '201': jsonResponse('Project created'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/projects/{id}': {
        get: {
          tags: ['Projects'],
          summary: 'Fetch project details with milestones and attachments',
          security: OPTIONAL_SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          responses: {
            '200': jsonResponse('Project detail payload'),
            '403': errorResponse('Forbidden for private project'),
            '404': errorResponse('Project not found'),
          },
        },
        patch: {
          tags: ['Projects'],
          summary: 'Update project status, on-chain escrow IDs, or assigned participants',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          requestBody: jsonRequestBody('UpdateProjectRequest', 'Project update fields'),
          responses: {
            '200': jsonResponse('Updated project record'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
            '404': errorResponse('Project not found'),
          },
        },
      },

      '/api/projects/{id}/audit-log': {
        get: {
          tags: ['Projects'],
          summary: 'Fetch project lifecycle audit entries and chain integrity status',
          security: OPTIONAL_SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          responses: {
            '200': jsonResponse('Ordered audit entries and chainValid integrity flag'),
            '404': errorResponse('Project not found or private project is inaccessible'),
          },
        },
      },

      '/api/projects/{id}/files/upload-url': {
        post: {
          tags: ['Projects'],
          summary: 'Generate a presigned upload URL bound to a SHA-256 commitment',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          requestBody: jsonRequestBody('PresignedUploadRequest', 'File metadata and SHA-256 digest'),
          responses: {
            '201': jsonResponse('Presigned upload URL and metadata'),
            '400': errorResponse('Invalid file name, MIME type, size, or SHA-256'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/projects/{id}/reviews': {
        get: {
          tags: ['Projects'],
          summary: 'List mutual reviews submitted for a project',
          security: OPTIONAL_SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          responses: {
            '200': jsonResponse('Project reviews'),
            '404': errorResponse('Project not found'),
          },
        },
        post: {
          tags: ['Projects'],
          summary: 'Submit a mutual review on a completed escrow project',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Project UUID')],
          requestBody: jsonRequestBody('CreateReviewRequest', 'Rating, commentary, skills, and optional wallet signature'),
          responses: {
            '201': jsonResponse('Review created'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
            '409': errorResponse('Duplicate review or project not completed'),
          },
        },
      },

      '/api/milestones': {
        post: {
          tags: ['Milestones'],
          summary: 'Create one or more milestones for a project (enforces budget sum & acyclic DAG)',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('CreateMilestonesRequest', 'Target projectId and array of milestones'),
          responses: {
            '201': jsonResponse('Milestones created'),
            '400': errorResponse('Validation, budget sum, or dependency cycle error'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Only the project client may create milestones'),
          },
        },
      },

      '/api/milestones/{id}/status': {
        patch: {
          tags: ['Milestones'],
          summary: 'Transition a milestone status (submit, approve, dispute)',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Milestone UUID')],
          requestBody: jsonRequestBody('UpdateMilestoneStatusRequest', 'Target milestone status and deliverable metadata'),
          responses: {
            '200': jsonResponse('Milestone status updated'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Role not permitted for transition or CSRF validation failed'),
            '409': errorResponse('Invalid FSM transition or unmet dependency'),
          },
        },
      },

      '/api/milestones/{id}/request-revision': {
        post: {
          tags: ['Milestones'],
          summary: 'Request deliverable revisions on a submitted milestone',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Milestone UUID')],
          requestBody: jsonRequestBody('RequestRevisionRequest', 'Revision notes, checklist, and optional attachments'),
          responses: {
            '200': jsonResponse('Revision requested'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Only the project client may request revisions'),
            '409': errorResponse('Revision limit exhausted or invalid status'),
          },
        },
      },

      '/api/users/connect': {
        post: {
          tags: ['Users'],
          summary: 'Verify wallet ownership against active SEP-0010 session and load or register profile',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('ConnectWalletRequest', 'Stellar public key and optional registration email'),
          responses: {
            '200': jsonResponse('Authenticated user profile'),
            '201': jsonResponse('New user registered'),
            '400': errorResponse('Invalid Stellar public key'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Address mismatch, registration required, or CSRF validation failed'),
          },
        },
      },

      '/api/users/me/notification-preferences': {
        get: {
          tags: ['Users'],
          summary: 'Get authenticated user notification preferences',
          security: SEP10_SECURITY,
          responses: {
            '200': jsonResponse('Notification interval and channel preferences'),
            '401': errorResponse('Authentication required'),
          },
        },
        put: {
          tags: ['Users'],
          summary: 'Update authenticated user notification preferences',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('NotificationPreferencesRequest', 'Notification intervals and channel toggles'),
          responses: {
            '200': jsonResponse('Notification preferences saved'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('CSRF validation failed'),
          },
        },
      },

      '/api/users/{address}/reputation': {
        get: {
          tags: ['Users'],
          summary: 'Get public reputation scorecard for a Stellar address',
          parameters: [pathParam('address', 'Stellar G... public key')],
          responses: {
            '200': jsonResponse('Reputation scorecard and aggregated review ratings'),
            '400': errorResponse('Invalid Stellar address'),
          },
        },
      },

      '/api/proposals': {
        post: {
          tags: ['Proposals'],
          summary: 'Submit a freelancer proposal on an open project',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('CreateProposalRequest', 'Proposal cover note and portfolio'),
          responses: {
            '201': jsonResponse('Proposal submitted'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/proposals/project/{projectId}': {
        get: {
          tags: ['Proposals'],
          summary: 'List proposals submitted for a project',
          parameters: [pathParam('projectId', 'Project UUID')],
          responses: {
            '200': jsonResponse('Project proposals'),
          },
        },
      },

      '/api/proposals/freelancer/{address}': {
        get: {
          tags: ['Proposals'],
          summary: 'List proposals submitted by a freelancer',
          parameters: [pathParam('address', 'Freelancer Stellar G... address')],
          responses: {
            '200': jsonResponse('Freelancer proposals'),
          },
        },
      },

      '/api/proposals/{id}/counter-offer': {
        patch: {
          tags: ['Proposals'],
          summary: 'Submit, accept, or decline a two-way milestone counter-offer',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Proposal UUID')],
          requestBody: jsonRequestBody('CounterOfferRequest', 'Counter-offer action and proposed milestone terms'),
          responses: {
            '200': jsonResponse('Counter-offer processed'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/proposals/{id}/status': {
        patch: {
          tags: ['Proposals'],
          summary: 'Accept or deny a proposal',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Proposal UUID')],
          requestBody: jsonRequestBody('UpdateProposalStatusRequest', 'Target proposal status and optional escrow tx hashes'),
          responses: {
            '200': jsonResponse('Proposal status updated'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Only the project client may update proposal status'),
          },
        },
      },

      '/api/notifications/stream': {
        get: {
          tags: ['Notifications'],
          summary: 'Subscribe to the authenticated user real-time notification SSE stream',
          security: SSE_SECURITY,
          parameters: [
            queryParam('ticket', 'Single-use SSE stream ticket minted by POST /api/auth/sse-ticket'),
          ],
          responses: {
            '200': {
              description: 'Server-Sent Events stream',
              content: { 'text/event-stream': { schema: { type: 'string' } } },
            },
            '401': errorResponse('Authentication or valid SSE ticket required'),
          },
        },
      },

      '/api/notifications/stream/{address}': {
        get: {
          tags: ['Notifications'],
          summary: 'Subscribe to real-time notification SSE stream for the specified authenticated address',
          security: SSE_SECURITY,
          parameters: [
            pathParam('address', 'Stellar G... public key matching the authenticated user'),
            queryParam('ticket', 'Single-use SSE stream ticket minted by POST /api/auth/sse-ticket'),
          ],
          responses: {
            '200': {
              description: 'Server-Sent Events stream',
              content: { 'text/event-stream': { schema: { type: 'string' } } },
            },
            '401': errorResponse('Authentication or valid SSE ticket required'),
            '403': errorResponse('Forbidden: cannot subscribe to another user stream'),
          },
        },
      },

      '/api/notifications/{address}': {
        get: {
          tags: ['Notifications'],
          summary: 'List notifications for the authenticated user',
          security: SEP10_SECURITY,
          parameters: [
            pathParam('address', 'Stellar G... public key matching the authenticated user'),
            queryParam('limit', 'Maximum number of notifications to return', { type: 'integer', minimum: 1, maximum: 100 }),
          ],
          responses: {
            '200': jsonResponse('User notifications'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden: cannot view another user notifications'),
          },
        },
      },

      '/api/notifications/{id}/read': {
        patch: {
          tags: ['Notifications'],
          summary: 'Mark a single notification as read',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Notification UUID')],
          responses: {
            '200': jsonResponse('Notification marked as read'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
            '404': errorResponse('Notification not found'),
          },
        },
      },

      '/api/notifications/read-all/{address}': {
        patch: {
          tags: ['Notifications'],
          summary: 'Mark all notifications as read for the authenticated user',
          security: SEP10_SECURITY,
          parameters: [pathParam('address', 'Stellar G... public key matching the authenticated user')],
          responses: {
            '200': jsonResponse('All notifications marked as read'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/notifications/{id}': {
        delete: {
          tags: ['Notifications'],
          summary: 'Delete a notification',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Notification UUID')],
          responses: {
            '200': jsonResponse('Notification deleted'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
            '404': errorResponse('Notification not found'),
          },
        },
      },

      '/api/disputes': {
        post: {
          tags: ['Disputes'],
          summary: 'Open an escrow dispute on an active project or milestone',
          security: SEP10_SECURITY,
          requestBody: jsonRequestBody('CreateDisputeRequest', 'Project ID, optional milestone ID, and dispute reason'),
          responses: {
            '201': jsonResponse('Dispute opened'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Only the project client or freelancer may open a dispute'),
            '409': errorResponse('Open dispute already exists or invalid project status'),
          },
        },
        get: {
          tags: ['Disputes'],
          summary: 'List disputes accessible to the authenticated participant or arbiter',
          security: SEP10_SECURITY,
          responses: {
            '200': jsonResponse('Accessible disputes'),
            '401': errorResponse('Authentication required'),
          },
        },
      },

      '/api/disputes/{id}': {
        get: {
          tags: ['Disputes'],
          summary: 'Get dispute details and evidence attachments',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Dispute UUID')],
          responses: {
            '200': jsonResponse('Dispute record with evidence'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden'),
            '404': errorResponse('Dispute not found'),
          },
        },
      },

      '/api/disputes/{id}/evidence': {
        post: {
          tags: ['Disputes'],
          summary: 'Attach evidence to an open dispute',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Dispute UUID')],
          requestBody: jsonRequestBody('DisputeEvidenceRequest', 'Safe attachment URL, file metadata, and description'),
          responses: {
            '201': jsonResponse('Evidence attached'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden or CSRF validation failed'),
          },
        },
      },

      '/api/disputes/{id}/resolve': {
        patch: {
          tags: ['Disputes'],
          summary: 'Resolve an open dispute (arbiter only)',
          security: SEP10_SECURITY,
          parameters: [pathParam('id', 'Dispute UUID')],
          requestBody: jsonRequestBody('ResolveDisputeRequest', 'Arbiter resolution details'),
          responses: {
            '200': jsonResponse('Dispute resolved'),
            '400': errorResponse('Validation failed'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Only an authorized arbiter may resolve disputes'),
          },
        },
      },

      '/api/blend/pools': {
        get: {
          tags: ['Blend'],
          summary: 'Get cached Blend Protocol pool APY, utilization, and supported tokens',
          responses: {
            '200': jsonResponse('Blend pool rates and cache status'),
            '500': errorResponse('Failed to retrieve Blend pool rates'),
          },
        },
      },

      '/api/projects/{projectId}/messages': {
        get: {
          tags: ['Messages'],
          summary: 'Fetch paginated chat history for a project (participants only)',
          security: SEP10_SECURITY,
          parameters: [
            pathParam('projectId', 'Project UUID'),
            queryParam('limit', 'Maximum messages to return (1-100)', { type: 'integer', minimum: 1, maximum: 100 }),
            queryParam('before', 'ISO-8601 timestamp cursor for backward pagination'),
          ],
          responses: {
            '200': jsonResponse('Project messages and nextCursor'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Not an authorized project participant'),
            '404': errorResponse('Project not found'),
          },
        },
        post: {
          tags: ['Messages'],
          summary: 'Send a message to another participant in a project',
          security: SEP10_SECURITY,
          parameters: [pathParam('projectId', 'Project UUID')],
          requestBody: jsonRequestBody('SendMessageRequest', 'Receiver address and message content'),
          responses: {
            '201': jsonResponse('Message sent'),
            '400': errorResponse('Invalid message payload or receiver'),
            '401': errorResponse('Authentication required'),
            '403': errorResponse('Forbidden, spoofed sender, or CSRF validation failed'),
            '413': errorResponse('Message exceeds maximum length'),
          },
        },
      },

      '/api/projects/{projectId}/messages/stream': {
        get: {
          tags: ['Messages'],
          summary: 'Subscribe to real-time SSE stream for project messages and on-chain events',
          security: SSE_SECURITY,
          parameters: [
            pathParam('projectId', 'Project UUID'),
            queryParam('ticket', 'Single-use SSE stream ticket minted by POST /api/auth/sse-ticket'),
          ],
          responses: {
            '200': {
              description: 'Server-Sent Events stream',
              content: { 'text/event-stream': { schema: { type: 'string' } } },
            },
            '401': errorResponse('Authentication or valid SSE ticket required'),
            '403': errorResponse('Not an authorized project participant'),
            '404': errorResponse('Project not found'),
          },
        },
      },

      '/api/openapi.json': {
        get: {
          tags: ['System'],
          summary: 'Retrieve the live OpenAPI 3.1.0 specification derived from Zod schemas',
          responses: {
            '200': jsonResponse('OpenAPI 3.1.0 JSON specification'),
          },
        },
      },

      '/api/docs': {
        get: {
          tags: ['System'],
          summary: 'Interactive Scalar API reference viewer (available when NODE_ENV !== production)',
          responses: {
            '200': {
              description: 'Interactive HTML API explorer',
              content: { 'text/html': { schema: { type: 'string' } } },
            },
          },
        },
      },

      '/health': {
        get: {
          tags: ['System'],
          summary: 'Fast liveness probe',
          responses: {
            '200': jsonResponse('API liveness and subsystem status'),
          },
        },
      },

      '/health/ready': {
        get: {
          tags: ['System'],
          summary: 'Deep readiness probe (PostgreSQL, Redis, Soroban RPC)',
          responses: {
            '200': jsonResponse('All critical dependencies ready'),
            '503': jsonResponse('Service degraded'),
          },
        },
      },
    },
  };
}

let cachedSpec: OpenApiDocument | null = null;

export function getOpenApiSpec(): OpenApiDocument {
  if (!cachedSpec) {
    cachedSpec = generateOpenApiSpec();
  }
  return cachedSpec;
}

/**
 * Renders a lightweight Scalar API Reference HTML viewer pointing to `/api/openapi.json`.
 */
export function renderApiDocsHtml(specUrl = '/api/openapi.json'): string {
  const safeSpecUrl = specUrl.replace(/["'<>]/g, '');
  return `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>TrustPay Escrow API Reference</title>
  </head>
  <body>
    <script id="api-reference" data-url="${safeSpecUrl}"></script>
    <script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
  </body>
</html>`;
}

function extractMountPath(layer: any): string {
  if (!layer?.regexp || layer.regexp.fast_slash) return '';
  const source: string = layer.regexp.source || '';
  return source
    .replace(/^\^/, '')
    .replace(/\\\/\?\(\?=\\\/\|\$\)$/, '')
    .replace(/\(\?=\\\/\|\$\)$/, '')
    .replace(/\\\//g, '/')
    .replace(/\/+$/, '');
}

function normalizeOpenApiPath(prefix: string, routePath: string): string {
  const joined = `${prefix}/${routePath}`.replace(/\/+/g, '/');
  const trimmed = joined.length > 1 ? joined.replace(/\/+$/, '') : joined;
  return trimmed.replace(/:([A-Za-z0-9_]+)/g, '{$1}');
}

function walkExpressStack(stack: any[], prefix: string, out: DiscoveredRoute[]): void {
  for (const layer of stack) {
    if (layer?.route) {
      const routePaths = Array.isArray(layer.route.path) ? layer.route.path : [layer.route.path];
      const methods = Object.keys(layer.route.methods || {}).filter(
        (m) => m !== '_all' && Boolean(layer.route.methods[m])
      );
      for (const rp of routePaths) {
        if (typeof rp !== 'string') continue;
        const fullPath = normalizeOpenApiPath(prefix, rp);
        for (const method of methods) {
          out.push({ method: method.toLowerCase(), path: fullPath });
        }
      }
    } else if (layer?.name === 'router' && Array.isArray(layer?.handle?.stack)) {
      const mountPath = extractMountPath(layer);
      const nextPrefix = mountPath ? `${prefix}/${mountPath}`.replace(/\/+/g, '/') : prefix;
      walkExpressStack(layer.handle.stack, nextPrefix, out);
    }
  }
}

/**
 * Introspects a mounted Express application and returns every registered `{ method, path }`
 * normalized to OpenAPI path template syntax (e.g. `/api/projects/{id}`).
 */
export function extractExpressRoutes(expressApp: unknown, prefix = ''): DiscoveredRoute[] {
  const appAny = expressApp as any;
  const stack: any[] = appAny?._router?.stack ?? appAny?.router?.stack ?? appAny?.stack ?? [];
  const discovered: DiscoveredRoute[] = [];
  walkExpressStack(stack, prefix, discovered);
  return discovered;
}
