import express from 'express';
import cors from 'cors';
import helmet from 'helmet';
import rateLimit from 'express-rate-limit';
import morgan from 'morgan';
import cookieParser from 'cookie-parser';

import { logger, stream } from './shared/utils/logger.js';
import { correlationMiddleware, getRequestId } from './shared/middleware/correlation.js';
import { csrfProtection } from './shared/middleware/csrf.js';
import { AppError } from './shared/utils/errors.js';
import analyticsRouter from './modules/analytics/analytics.routes.js';
import authRouter from './modules/auth/auth.routes.js';
import { serveStellarToml } from './modules/auth/stellarToml.routes.js';
import projectsRouter from './modules/projects/project.routes.js';
import milestonesRouter from './modules/milestones/milestone.routes.js';
import usersRouter from './modules/users/user.routes.js';
import proposalsRouter from './modules/proposals/proposal.routes.js';
import notificationsRouter from './modules/notifications/notification.routes.js';
import messageRouter from './modules/messages/message.router.js';
import disputesRouter from './modules/disputes/dispute.routes.js';
import blendRouter from './modules/blend/blend.routes.js';
import { redisCache } from './config/redis.js';
import { prisma } from './config/prisma.js';
import { env } from './config/env.js';
import { defaultIndexer } from './services/indexer.service.js';
import { realtimeService } from './services/realtime.service.js';
import { getOpenApiSpec, renderApiDocsHtml } from './docs/openapi.js';

export const app = express();
app.set('trust proxy', 1);
app.set('query parser', 'extended');

const corsOptions: cors.CorsOptions = {
  origin: (origin, callback) => {
    if (!origin || env.corsOrigins.includes(origin)) {
      callback(null, true);
    } else {
      callback(null, false);
    }
  },
  methods: ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'],
  allowedHeaders: [
    'Content-Type',
    'Authorization',
    'X-Request-Id',
    'X-Requested-With',
    'X-CSRF-Token',
  ],
  credentials: true,
};

export function redactSensitiveUrl(rawUrl: string): string {
  if (!rawUrl || !rawUrl.includes('?')) return rawUrl;
  return rawUrl.replace(/([?&](?:token|ticket)=)[^&#]*/gi, '$1[REDACTED]');
}

morgan.token('redacted-url', (req: express.Request) =>
  redactSensitiveUrl(req.originalUrl || req.url || '')
);

const MORGAN_REDACTED_COMBINED =
  ':remote-addr - :remote-user [:date[clf]] ":method :redacted-url HTTP/:http-version" :status :res[content-length] ":referrer" ":user-agent"';

app.use(correlationMiddleware);
app.use(cookieParser());
app.use(morgan(MORGAN_REDACTED_COMBINED, { stream }));
app.use(helmet());

app.use('/.well-known/stellar.toml', helmet.crossOriginResourcePolicy({ policy: 'cross-origin' }));
const stellarTomlCors = cors({ origin: '*', methods: ['GET'] });
app.options('/.well-known/stellar.toml', stellarTomlCors);
app.get('/.well-known/stellar.toml', stellarTomlCors, serveStellarToml);
app.use(cors((req, callback) => {
  const authPath = /^\/api\/auth\/?$/i.test(req.path);
  callback(null, authPath ? { origin: '*', methods: ['GET', 'POST'] } : corsOptions);
}));

const limiter = rateLimit({
  windowMs: 15 * 60 * 1000,
  max: 300,
  message: 'Too many requests from this IP, please try again after 15 minutes',
  standardHeaders: true,
  legacyHeaders: false,
});

const authLimiter = rateLimit({
  windowMs: 15 * 60 * 1000,
  max: 30,
  standardHeaders: true,
  legacyHeaders: false,
});

app.use(limiter);
app.use(express.json({ limit: env.maxJsonBodySize }));
app.use(express.urlencoded({ limit: env.maxJsonBodySize, extended: true }));
app.use(csrfProtection);

// OpenAPI 3.1 Specification & Non-Production Interactive Docs (#482)
app.get('/api/openapi.json', (_req, res) => {
  res.json(getOpenApiSpec());
});

if (env.nodeEnv !== 'production') {
  app.get('/api/docs', (_req, res) => {
    res.setHeader(
      'Content-Security-Policy',
      "default-src 'self'; script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; img-src 'self' data: https:; font-src 'self' data: https://cdn.jsdelivr.net https://fonts.gstatic.com; connect-src 'self'"
    );
    res.type('text/html').send(renderApiDocsHtml('/api/openapi.json'));
  });
}

// Feature Domain Module Routes
export const apiRouters = [
  ['/api/analytics', analyticsRouter],
  ['/api/auth', authRouter],
  ['/api/projects', projectsRouter],
  ['/api/milestones', milestonesRouter],
  ['/api/users', usersRouter],
  ['/api/proposals', proposalsRouter],
  ['/api/notifications', notificationsRouter],
  ['/api/disputes', disputesRouter],
  ['/api/blend', blendRouter],
  ['/api', messageRouter],
] as const;

for (const [path, router] of apiRouters) {
  if (path === '/api/auth') app.use(path, authLimiter, router);
  else app.use(path, router);
}

// Health Check Endpoint (fast liveness)
app.get('/health', (_req, res) => {
  res.json({
    status: 'ok',
    architecture: 'Modular Domain Architecture',
    uptime: process.uptime(),
    memory: process.memoryUsage(),
    cache: redisCache.isReady() ? 'connected' : 'bypassed',
    realtime: realtimeService.getStats(),
    indexer: defaultIndexer.getStats(),
    message: 'TrustPay Escrow API is running securely',
  });
});

async function withTimeout<T>(promise: Promise<T>, ms = 1500): Promise<T> {
  return Promise.race([
    promise,
    new Promise<never>((_, reject) =>
      setTimeout(() => reject(new Error('Probe timed out')), ms),
    ),
  ]);
}

// Deep Readiness Probe
app.get('/health/ready', async (_req, res) => {
  const checks: Record<string, { status: 'up' | 'down' | 'skipped'; latencyMs?: number }> = {};

  const dbStart = Date.now();
  try {
    await withTimeout(prisma.$queryRaw`SELECT 1`, 1500);
    checks.database = { status: 'up', latencyMs: Date.now() - dbStart };
  } catch {
    checks.database = { status: 'down', latencyMs: Date.now() - dbStart };
  }

  if (env.redisEnabled) {
    checks.redis = { status: redisCache.isReady() ? 'up' : 'down' };
  } else {
    checks.redis = { status: 'skipped' };
  }

  const rpcStart = Date.now();
  try {
    const rpcRes = await fetch(env.sorobanRpcUrl, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getHealth' }),
      signal: AbortSignal.timeout(1500),
    });
    checks.sorobanRpc = {
      status: rpcRes.ok ? 'up' : 'down',
      latencyMs: Date.now() - rpcStart,
    };
  } catch {
    checks.sorobanRpc = { status: 'down', latencyMs: Date.now() - rpcStart };
  }

  const healthy = checks.database.status === 'up';
  res.status(healthy ? 200 : 503).json({
    status: healthy ? 'ready' : 'degraded',
    checks,
    indexer: defaultIndexer.getStats(),
  });
});

app.use('/api', (_req, res) => {
  res.status(404).json({ error: 'Route not found' });
});

// Centralized Catch-All Error Handler Middleware
app.use((err: any, req: express.Request, res: express.Response, next: express.NextFunction) => {
  if (res.headersSent) return next(err);

  const requestId = getRequestId();
  const statusCode = err instanceof AppError ? err.statusCode : err.status || err.statusCode || 500;
  logger.error(`Unhandled error: ${err.message}`, {
    requestId,
    statusCode,
    stack: err.stack,
  });

  if (err.type === 'entity.too.large' || statusCode === 413) {
    return res.status(413).json({
      error: 'Payload too large',
      ...(requestId ? { requestId } : {}),
    });
  }

  if (statusCode < 500) {
    return res.status(statusCode).json({
      error: err.message || 'Bad request',
      ...(err.details !== undefined ? { details: err.details } : {}),
      ...(requestId ? { requestId } : {}),
    });
  }

  if (process.env.NODE_ENV === 'production') {
    return res.status(statusCode).json({
      error: 'Internal server error',
      ...(requestId ? { requestId } : {}),
    });
  }

  return res.status(statusCode).json({
    error: err.message || 'Something went wrong on the server!',
    details: err.type || err.name || 'ServerError',
    ...(requestId ? { requestId } : {}),
  });
});
