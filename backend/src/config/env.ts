import dotenv from 'dotenv';
import { StrKey } from '@stellar/stellar-sdk';

// Load environment variables from .env file
dotenv.config();

export const DEFAULT_DEV_JWT_SECRET = 'trustpay_escrow_jwt_secret_dev_key_stellar_sep10';
export const DEFAULT_LOCALHOST_CORS_ORIGINS = [
  'http://localhost:3000',
  'http://127.0.0.1:3000',
  'http://localhost:3001',
  'http://127.0.0.1:3001',
];

export function parseCorsOrigins(raw?: string): string[] {
  if (raw === undefined || raw.trim() === '') {
    return [...DEFAULT_LOCALHOST_CORS_ORIGINS];
  }
  const origins = raw
    .split(',')
    .map((o) => o.trim())
    .filter(Boolean);
  if (origins.includes('*')) {
    throw new Error('CORS_ORIGINS cannot contain wildcard "*" when credentials: true');
  }
  return origins;
}

function parseDbPoolMax(raw = '10'): number {
  const max = Number(raw);
  if (!/^\d+$/.test(raw) || !Number.isSafeInteger(max) || max < 1) {
    throw new Error('DB_POOL_MAX must be a positive integer');
  }
  return max;
}

interface Config {
  port: number;
  nodeEnv: string;
  supabaseUrl: string;
  supabaseServiceKey: string;
  databaseUrl: string;
  dbPoolMax: number;
  directUrl: string;
  redisUrl: string;
  redisEnabled: boolean;
  stellarNetworkPassphrase: string;
  stellarServerSecret: string;
  stellarHomeDomain: string;
  jwtSecret: string;
  jwtExpiresIn: string;
  sorobanRpcUrl: string;
  escrowContractId: string;
  blendPoolContractId: string;
  blendCacheTtlSeconds: number;
  blendRpcTimeoutMs: number;
  indexerPollIntervalMs: number;
  indexerEnabled: boolean;
  corsOrigins: string[];
  corsCookieSameSite: 'lax' | 'strict' | 'none';
  maxJsonBodySize: string;
}

export const env: Config = {
  port: parseInt(process.env.PORT || '3001', 10),
  nodeEnv: process.env.NODE_ENV || 'development',
  supabaseUrl: process.env.SUPABASE_URL || 'https://placeholder.supabase.co',
  supabaseServiceKey: process.env.SUPABASE_SERVICE_KEY || 'placeholder_service_key',
  databaseUrl: process.env.DATABASE_URL?.trim() || '',
  dbPoolMax: parseDbPoolMax(process.env.DB_POOL_MAX),
  directUrl: process.env.DIRECT_URL || process.env.DATABASE_URL || '',
  redisUrl: process.env.REDIS_URL || '',
  redisEnabled: process.env.REDIS_ENABLED === 'true' || Boolean(process.env.REDIS_URL),
  stellarNetworkPassphrase: process.env.STELLAR_NETWORK_PASSPHRASE || 'Test SDF Network ; September 2015',
  stellarServerSecret: process.env.STELLAR_SERVER_SECRET || '',
  stellarHomeDomain: process.env.STELLAR_HOME_DOMAIN || 'localhost',
  jwtSecret: process.env.JWT_SECRET || DEFAULT_DEV_JWT_SECRET,
  jwtExpiresIn: process.env.JWT_EXPIRES_IN || '7d',
  sorobanRpcUrl: process.env.SOROBAN_RPC_URL || 'https://soroban-testnet.stellar.org',
  escrowContractId: process.env.ESCROW_CONTRACT_ID || 'CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC',
  blendPoolContractId: process.env.BLEND_POOL_CONTRACT_ID || '',
  blendCacheTtlSeconds: parseInt(process.env.BLEND_CACHE_TTL_SECONDS || '300', 10),
  blendRpcTimeoutMs: parseInt(process.env.BLEND_RPC_TIMEOUT_MS || '5000', 10),
  indexerPollIntervalMs: parseInt(process.env.INDEXER_POLL_INTERVAL_MS || '5000', 10),
  indexerEnabled: process.env.INDEXER_ENABLED !== 'false',
  corsOrigins: parseCorsOrigins(process.env.CORS_ORIGINS),
  corsCookieSameSite:
    (process.env.CORS_COOKIE_SAMESITE as 'lax' | 'strict' | 'none' | undefined) || 'lax',
  maxJsonBodySize: process.env.MAX_JSON_BODY_SIZE || '1mb',
};

export function validateEnv(source: NodeJS.ProcessEnv = process.env): void {
  const nodeEnv = source.NODE_ENV || 'development';
  if (nodeEnv !== 'production') {
    for (const key of ['supabaseUrl', 'supabaseServiceKey'] as const) {
      const value = env[key];
      if (!value || (typeof value === 'string' && value.includes('placeholder'))) {
        console.warn(`[WARN] Environment variable for ${key} is using a placeholder or is missing!`);
      }
    }
    return;
  }

  const errors: string[] = [];
  const jwtSecret = source.JWT_SECRET || '';
  if (!jwtSecret || jwtSecret === DEFAULT_DEV_JWT_SECRET || jwtSecret.length < 32) {
    errors.push('JWT_SECRET must be set to a strong non-default secret (>= 32 chars) in production');
  }

  const stellarSecret = source.STELLAR_SERVER_SECRET || '';
  if (!stellarSecret || !StrKey.isValidEd25519SecretSeed(stellarSecret)) {
    errors.push('STELLAR_SERVER_SECRET must be a valid Stellar Ed25519 secret seed in production');
  }

  const supabaseUrl = source.SUPABASE_URL || '';
  const supabaseServiceKey = source.SUPABASE_SERVICE_KEY || '';
  const databaseUrl = source.DATABASE_URL?.trim() || '';
  if (!supabaseUrl || supabaseUrl.includes('placeholder')) {
    errors.push('SUPABASE_URL must be configured without placeholder values in production');
  }
  if (!supabaseServiceKey || supabaseServiceKey.includes('placeholder')) {
    errors.push('SUPABASE_SERVICE_KEY must be configured without placeholder values in production');
  }
  if (!databaseUrl || databaseUrl.includes('placeholder')) {
    errors.push('DATABASE_URL must be configured without placeholder values in production');
  }

  if (errors.length > 0) {
    throw new Error(`Invalid production environment configuration:\n- ${errors.join('\n- ')}`);
  }
}

validateEnv();
