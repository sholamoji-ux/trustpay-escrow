import { PrismaClient } from '@prisma/client';
import { PrismaPg } from '@prisma/adapter-pg';
import pg from 'pg';
import { logger } from '../shared/utils/logger.js';
import { env } from './env.js';

interface PrismaState {
  prisma: PrismaClient;
  pool?: pg.Pool;
  shutdown?: Promise<void>;
}

function createPrismaState(): PrismaState {
  const pool = env.databaseUrl
    ? new pg.Pool({
        connectionString: env.databaseUrl,
        max: env.dbPoolMax,
        idleTimeoutMillis: 30_000,
        connectionTimeoutMillis: 5_000,
        query_timeout: 30_000,
        ssl: env.nodeEnv === 'production' ? true : undefined,
      })
    : undefined;

  pool?.on('error', (error) => logger.error('Unexpected error on idle PostgreSQL client:', error));
  const prisma = new PrismaClient({
    adapter: pool
      ? new PrismaPg(pool)
      : {
          provider: 'postgres',
          adapterName: '@prisma/adapter-pg',
          async connect() {
            throw new Error('DATABASE_URL must be configured before accessing PostgreSQL');
          },
        },
    log: env.nodeEnv === 'development' ? ['warn', 'error'] : ['error'],
  });

  return { prisma, pool };
}

const globalForPrisma = globalThis as typeof globalThis & { trustPayPrisma?: PrismaState };
const state = (globalForPrisma.trustPayPrisma ??= createPrismaState());

export const { prisma } = state;

export async function checkPrismaConnection(): Promise<boolean> {
  if (!state.pool) return false;

  try {
    await prisma.$queryRaw`SELECT 1`;
    return true;
  } catch (error) {
    logger.warn('Prisma database connection check warning:', error);
    return false;
  }
}

export function disconnectPrisma(): Promise<void> {
  return (state.shutdown ??= (async () => {
    try {
      try {
        await prisma.$disconnect();
      } finally {
        await state.pool?.end();
      }
      logger.info('Prisma client and connection pool disconnected successfully.');
    } catch (error) {
      logger.error('Error disconnecting Prisma client:', error);
    }
  })());
}

export default prisma;
