import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import request from 'supertest';
import { Keypair, Networks, Transaction, WebAuth } from '@stellar/stellar-sdk';
import jwt from 'jsonwebtoken';
import http from 'http';
import { app, redactSensitiveUrl } from '../app.js';
import { clearSseTickets, issueSseTicket } from '../modules/auth/sseTicketStore.js';
import { env } from '../config/env.js';
import { serverKeypair } from '../config/stellar.js';
import { supabase } from '../config/supabase.js';

describe('Stellar SEP-0010 Cryptographic Web Authentication', () => {
  const clientKeypair = Keypair.random();
  const clientAddress = clientKeypair.publicKey();

  it('publishes the active signing key and a usable web-auth endpoint in stellar.toml', async () => {
    const origin = 'https://wallet.example';
    const discovery = await request(app)
      .get('/.well-known/stellar.toml')
      .set('Origin', origin)
      .expect(200)
      .expect('Content-Type', /^text\/plain/)
      .expect('Access-Control-Allow-Origin', '*');

    const challenge = await request(app)
      .get('/api/auth/challenge')
      .query({ account: clientAddress })
      .expect(200);
    const endpoint = new URL(`https://${env.stellarHomeDomain}/api/auth`);
    expect(discovery.text).toBe([
      `NETWORK_PASSPHRASE = ${JSON.stringify(env.stellarNetworkPassphrase)}`,
      `SIGNING_KEY = "${challenge.body.server_public_key}"`,
      `WEB_AUTH_ENDPOINT = "${endpoint.href}"`,
      '',
    ].join('\n'));
    expect(discovery.headers['access-control-allow-credentials']).toBeUndefined();

    await request(app)
      .options(endpoint.pathname)
      .set('Origin', origin)
      .set('Access-Control-Request-Method', 'POST')
      .set('Access-Control-Request-Headers', 'content-type')
      .expect(204)
      .expect('Access-Control-Allow-Origin', '*');

    const advertisedChallenge = await request(app)
      .get(endpoint.pathname)
      .query({ account: clientAddress })
      .set('Origin', origin)
      .expect(200)
      .expect('Access-Control-Allow-Origin', '*');
    expect(advertisedChallenge.body.server_public_key).toBe(challenge.body.server_public_key);
    expect(advertisedChallenge.body.network_passphrase).toBe(env.stellarNetworkPassphrase);
  });

  describe('GET /api/auth/challenge', () => {
    it('returns 400 if account parameter is missing', async () => {
      const res = await request(app).get('/api/auth/challenge');
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 if account parameter is not a valid Stellar Ed25519 address', async () => {
      const res = await request(app).get('/api/auth/challenge?account=not-a-valid-address');
      expect(res.status).toBe(400);
      expect(res.body.error).toContain('Invalid Stellar public key format');
    });

    it('generates a valid SEP-0010 challenge transaction for a valid Stellar address', async () => {
      const res = await request(app).get(`/api/auth/challenge?account=${clientAddress}`);
      expect(res.status).toBe(200);
      expect(res.body).toHaveProperty('transaction');
      expect(res.body).toHaveProperty('network');
      expect(res.body).toHaveProperty('server_public_key', serverKeypair.publicKey());
      expect(res.body.expires_in).toBe(300);

      // Verify that transaction XDR parses and contains server signature
      const tx = new Transaction(res.body.transaction, env.stellarNetworkPassphrase);
      expect(tx.signatures.length).toBeGreaterThanOrEqual(1);
    });
  });

  describe('POST /api/auth/verify', () => {
    it('returns 400 if transaction XDR is missing in request body', async () => {
      const res = await request(app).post('/api/auth/verify').send({});
      expect(res.status).toBe(400);
      expect(res.body.error).toContain('Signed transaction XDR is required');
    });

    it('returns 400 if transaction XDR is malformed or invalid', async () => {
      const res = await request(app)
        .post('/api/auth/verify')
        .send({ transaction: 'invalid-xdr-string' });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 401 if transaction is signed by the wrong account', async () => {
      // 1. Get challenge for clientAddress
      const challengeRes = await request(app).get(`/api/auth/challenge?account=${clientAddress}`);
      const challengeXdr = challengeRes.body.transaction;

      // 2. Sign with an attacker keypair instead of clientKeypair
      const attackerKeypair = Keypair.random();
      const tx = new Transaction(challengeXdr, env.stellarNetworkPassphrase);
      tx.sign(attackerKeypair);
      const attackerSignedXdr = tx.toXDR();

      // 3. Verify must reject
      const verifyRes = await request(app)
        .post('/api/auth/verify')
        .send({ transaction: attackerSignedXdr });

      expect(verifyRes.status).toBe(401);
      expect(verifyRes.body.error).toContain('Signature verification failed');
    });

    it('successfully verifies a valid signed challenge and issues a secure JWT cookie', async () => {
      // 1. Get challenge
      const challengeRes = await request(app).get(`/api/auth/challenge?account=${clientAddress}`);
      const challengeXdr = challengeRes.body.transaction;

      // 2. Sign with correct clientKeypair
      const tx = new Transaction(challengeXdr, env.stellarNetworkPassphrase);
      tx.sign(clientKeypair);
      const signedXdr = tx.toXDR();

      // Mock user in Supabase
      vi.spyOn(supabase, 'from').mockReturnValue({
        select: vi.fn().mockReturnThis(),
        eq: vi.fn().mockReturnThis(),
        single: vi.fn().mockResolvedValue({
          data: {
            id: 'mock-user-id',
            stellar_address: clientAddress,
            email: 'test@example.com',
            role: 'user',
            is_client: true,
            is_freelancer: true,
          },
          error: null,
        }),
      } as any);

      // 3. Submit for verification
      const verifyRes = await request(app)
        .post('/api/auth/verify')
        .send({ transaction: signedXdr });

      expect(verifyRes.status).toBe(200);
      expect(verifyRes.body).toHaveProperty('token');
      expect(verifyRes.body).toHaveProperty('user');
      expect(verifyRes.body.user.stellar_address).toBe(clientAddress);

      // Verify Set-Cookie header contains httpOnly token
      const cookies = verifyRes.headers['set-cookie'];
      expect(cookies).toBeDefined();
      const tokenCookie = (Array.isArray(cookies) ? cookies : [cookies]).find((c: string) => c.startsWith('token='));
      expect(tokenCookie).toBeDefined();
      expect(tokenCookie).toContain('HttpOnly');

      // Verify JWT payload
      const decoded = jwt.verify(verifyRes.body.token, env.jwtSecret) as any;
      expect(decoded.sub).toBe(clientAddress);

      vi.restoreAllMocks();
    });
  });

  describe('Session Security & Protected Endpoints', () => {
    it('GET /api/auth/me returns 401 without authentication', async () => {
      const res = await request(app).get('/api/auth/me');
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('Authentication required');
    });

    it('GET /api/auth/me returns user profile when authenticated via Bearer token', async () => {
      const token = jwt.sign(
        { sub: clientAddress, role: 'user', is_client: true, is_freelancer: true },
        env.jwtSecret,
        { expiresIn: '1h' }
      );

      vi.spyOn(supabase, 'from').mockReturnValue({
        select: vi.fn().mockReturnThis(),
        eq: vi.fn().mockReturnThis(),
        single: vi.fn().mockResolvedValue({
          data: {
            stellar_address: clientAddress,
            role: 'user',
            is_client: true,
            is_freelancer: true,
          },
          error: null,
        }),
      } as any);

      const res = await request(app)
        .get('/api/auth/me')
        .set('Authorization', `Bearer ${token}`);

      expect(res.status).toBe(200);
      expect(res.body.user.stellar_address).toBe(clientAddress);

      vi.restoreAllMocks();
    });

    it('POST /api/auth/logout successfully clears cookies', async () => {
      const res = await request(app).post('/api/auth/logout');
      expect(res.status).toBe(200);
      expect(res.body.message).toContain('Logged out');
    });

    it('POST /api/projects rejects unauthenticated requests with 401', async () => {
      const res = await request(app).post('/api/projects').send({
        title: 'Unauthorized Project',
      });
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('Authentication required');
    });

    it('POST /api/milestones rejects unauthenticated requests with 401', async () => {
      const res = await request(app).post('/api/milestones').send({
        title: 'Unauthorized Milestone',
      });
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('Authentication required');
    });

    it('POST /api/proposals rejects unauthenticated requests with 401', async () => {
      const res = await request(app).post('/api/proposals').send({
        project_id: '123',
      });
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('Authentication required');
    });

    it('GET /api/projects/:projectId/messages rejects unauthenticated requests with 401', async () => {
      const res = await request(app).get('/api/projects/123/messages');
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('Authentication required');
    });
  });

  describe('SEP-0010 challenge replay protection (#346)', () => {
    const replayKeypair = Keypair.random();
    const replayAddress = replayKeypair.publicKey();

    async function signedChallenge(kp: Keypair = replayKeypair): Promise<string> {
      const challengeRes = await request(app).get(`/api/auth/challenge?account=${kp.publicKey()}`);
      const tx = new Transaction(challengeRes.body.transaction, env.stellarNetworkPassphrase);
      tx.sign(kp);
      return tx.toXDR();
    }

    function mockUsersTable(opts: { existing: boolean }) {
      let inserted: any = null;
      const builder: any = {
        select: vi.fn().mockReturnThis(),
        eq: vi.fn().mockReturnThis(),
        insert: vi.fn((rows: any[]) => {
          inserted = { id: 'new-user-id', ...rows[0] };
          return builder;
        }),
        single: vi.fn(async () => {
          if (inserted) return { data: inserted, error: null };
          if (opts.existing) {
            return { data: { id: 'u1', stellar_address: replayAddress, role: 'user' }, error: null };
          }
          return { data: null, error: { code: 'PGRST116', message: 'no rows' } };
        }),
      };
      vi.spyOn(supabase, 'from').mockReturnValue(builder);
      return builder;
    }

    afterEach(() => vi.restoreAllMocks());

    it('accepts a signed challenge once (200) and rejects an immediate replay (401)', async () => {
      const signedXdr = await signedChallenge();
      mockUsersTable({ existing: true });

      const first = await request(app).post('/api/auth/verify').send({ transaction: signedXdr });
      expect(first.status).toBe(200);
      expect(first.body).toHaveProperty('token');

      const replay = await request(app).post('/api/auth/verify').send({ transaction: signedXdr });
      expect(replay.status).toBe(401);
      expect(replay.body.error).toContain('Replay detected');
      expect(replay.body).not.toHaveProperty('token');
    });

    it('rejects concurrent submissions of the same signed challenge except one', async () => {
      const signedXdr = await signedChallenge();
      mockUsersTable({ existing: true });

      const results = await Promise.all(
        [1, 2, 3].map(() => request(app).post('/api/auth/verify').send({ transaction: signedXdr }))
      );
      expect(results.map((r) => r.status).sort()).toEqual([200, 401, 401]);
    });

    it('allows exactly one registration follow-up with email, then rejects replays', async () => {
      const signedXdr = await signedChallenge();
      mockUsersTable({ existing: false });

      const needsEmail = await request(app).post('/api/auth/verify').send({ transaction: signedXdr });
      expect(needsEmail.status).toBe(403);
      expect(needsEmail.body.requiresRegistration).toBe(true);

      const replayNoEmail = await request(app).post('/api/auth/verify').send({ transaction: signedXdr });
      expect(replayNoEmail.status).toBe(401);
      expect(replayNoEmail.body.error).toContain('Replay detected');

      const register = await request(app)
        .post('/api/auth/verify')
        .send({ transaction: signedXdr, email: 'new@example.com' });
      expect(register.status).toBe(201);
      expect(register.body).toHaveProperty('token');

      const replayRegister = await request(app)
        .post('/api/auth/verify')
        .send({ transaction: signedXdr, email: 'new@example.com' });
      expect(replayRegister.status).toBe(401);
      expect(replayRegister.body.error).toContain('Replay detected');
    });

    it('rejects a validly signed challenge that this server never issued', async () => {
      const forgedXdr = WebAuth.buildChallengeTx(
        serverKeypair,
        replayAddress,
        env.stellarHomeDomain,
        300,
        env.stellarNetworkPassphrase,
        env.stellarHomeDomain
      );
      const tx = new Transaction(forgedXdr, env.stellarNetworkPassphrase);
      tx.sign(replayKeypair);
      mockUsersTable({ existing: true });

      const res = await request(app).post('/api/auth/verify').send({ transaction: tx.toXDR() });
      expect(res.status).toBe(401);
      expect(res.body.error).toContain('not recognized');
    });

    it('does not consume the challenge when the signature is invalid', async () => {
      const challengeRes = await request(app).get(`/api/auth/challenge?account=${replayAddress}`);
      const badTx = new Transaction(challengeRes.body.transaction, env.stellarNetworkPassphrase);
      badTx.sign(Keypair.random());
      const bad = await request(app).post('/api/auth/verify').send({ transaction: badTx.toXDR() });
      expect(bad.status).toBe(401);

      const goodTx = new Transaction(challengeRes.body.transaction, env.stellarNetworkPassphrase);
      goodTx.sign(replayKeypair);
      mockUsersTable({ existing: true });
      const good = await request(app).post('/api/auth/verify').send({ transaction: goodTx.toXDR() });
      expect(good.status).toBe(200);
    });
  });
});
