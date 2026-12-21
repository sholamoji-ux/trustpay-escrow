import pg from 'pg';
import { afterEach, expect, it, vi } from 'vitest';

const { error } = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('../shared/utils/logger.js', () => ({
  logger: { error, info: vi.fn(), warn: vi.fn() },
}));

afterEach(() => {
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

it('reuses the configured pool and handles an idle client error', async () => {
  vi.stubEnv('DATABASE_URL', 'postgresql://example.invalid/trustpay');
  vi.stubEnv('DB_POOL_MAX', '4');

  const on = vi.spyOn(pg.Pool.prototype, 'on');
  const first = await import('../config/prisma.js');
  const pool = on.mock.contexts[on.mock.calls.findIndex(([event]) => event === 'error')] as pg.Pool;

  expect(pool).toBeDefined();
  expect(pool.options).toMatchObject({
    max: 4,
    idleTimeoutMillis: 30_000,
    connectionTimeoutMillis: 5_000,
    query_timeout: 30_000,
  });

  vi.resetModules();
  const reloaded = await import('../config/prisma.js');
  expect(reloaded.prisma).toBe(first.prisma);
  expect(on.mock.calls.filter(([event]) => event === 'error')).toHaveLength(1);

  const idleError = new Error('idle connection dropped');
  expect(() => pool.emit('error', idleError)).not.toThrow();
  expect(error).toHaveBeenCalledWith('Unexpected error on idle PostgreSQL client:', idleError);

  const end = vi.spyOn(pool, 'end');
  await Promise.all([first.disconnectPrisma(), reloaded.disconnectPrisma()]);
  expect(end).toHaveBeenCalledOnce();
});
