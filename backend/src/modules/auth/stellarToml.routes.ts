import type { RequestHandler } from 'express';
import { env } from '../../config/env.js';
import { serverKeypair } from '../../config/stellar.js';

function tomlString(value: string): string {
  return JSON.stringify(value).replaceAll('\u007f', '\\u007f');
}

export const serveStellarToml: RequestHandler = (_req, res) => {
  const authEndpoint = new URL('/api/auth', `https://${env.stellarHomeDomain}`);
  const toml = [
    `NETWORK_PASSPHRASE = ${tomlString(env.stellarNetworkPassphrase)}`,
    `SIGNING_KEY = ${tomlString(serverKeypair.publicKey())}`,
    `WEB_AUTH_ENDPOINT = ${tomlString(authEndpoint.href)}`,
  ].join('\n');

  res.type('text/plain').send(`${toml}\n`);
};
