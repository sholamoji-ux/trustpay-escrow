import { Keypair, StrKey } from '@stellar/stellar-sdk';
import { env } from './env.js';
import { logger } from '../shared/utils/logger.js';

let serverKeypair: Keypair;

if (env.stellarServerSecret && StrKey.isValidEd25519SecretSeed(env.stellarServerSecret)) {
  serverKeypair = Keypair.fromSecret(env.stellarServerSecret);
  logger.info(`Loaded server Stellar signing keypair: ${serverKeypair.publicKey()}`);
} else if (env.nodeEnv === 'production') {
  throw new Error('STELLAR_SERVER_SECRET must be a valid Ed25519 secret seed in production');
} else {
  if (env.stellarServerSecret) {
    logger.warn('Invalid STELLAR_SERVER_SECRET; using an ephemeral signing keypair');
  }
  serverKeypair = Keypair.random();
  logger.info(`Initialized ephemeral server Stellar signing keypair: ${serverKeypair.publicKey()}`);
}

export { serverKeypair };
