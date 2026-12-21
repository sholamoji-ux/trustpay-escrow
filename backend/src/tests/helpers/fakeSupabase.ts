import { randomUUID } from 'crypto';

/**
 * Minimal in-memory stand-in for the Supabase query builder used by the controllers.
 * Supports select/insert/update/delete with eq/neq/in/is filters, single/maybeSingle,
 * and simple `alias:fk(...)` embedded relations. Column projections are ignored (full rows
 * are returned), which is sufficient for authorization and state-machine tests.
 */

type Row = Record<string, any>;
type Filter = (row: Row) => boolean;

const RELATION_RE = /(\w+):(\w+)\([^)]*\)/g;

class FakeQuery implements PromiseLike<{ data: any; error: any; count?: number }> {
  private filters: Filter[] = [];
  private op: 'select' | 'insert' | 'upsert' | 'update' | 'delete' = 'select';
  private payload: any = null;
  private upsertOptions: { onConflict?: string; ignoreDuplicates?: boolean } = {};
  private columns = '*';
  private mode: 'many' | 'single' | 'maybeSingle' = 'many';

  constructor(private readonly db: FakeSupabase, private readonly table: string) {}

  select(columns = '*') {
    this.columns = columns;
    return this;
  }
  insert(rows: Row | Row[]) {
    this.op = 'insert';
    this.payload = Array.isArray(rows) ? rows : [rows];
    return this;
  }
  upsert(rows: Row | Row[], options: { onConflict?: string; ignoreDuplicates?: boolean } = {}) {
    this.op = 'upsert';
    this.payload = Array.isArray(rows) ? rows : [rows];
    this.upsertOptions = options;
    return this;
  }
  update(values: Row) {
    this.op = 'update';
    this.payload = values;
    return this;
  }
  delete() {
    this.op = 'delete';
    return this;
  }
  eq(col: string, val: any) {
    this.filters.push((r) => r[col] === val);
    return this;
  }
  neq(col: string, val: any) {
    this.filters.push((r) => r[col] !== val);
    return this;
  }
  in(col: string, vals: any[]) {
    this.filters.push((r) => vals.includes(r[col]));
    return this;
  }
  is(col: string, val: any) {
    this.filters.push((r) => (val === null ? r[col] === null || r[col] === undefined : r[col] === val));
    return this;
  }
  not(col: string, op: 'is', val: any) {
    this.filters.push((r) => (val === null ? r[col] != null : r[col] !== val));
    return this;
  }
  order() {
    return this;
  }
  range() {
    return this;
  }
  limit() {
    this.db.log.push({ table: this.table, op: 'limit', payload: null, count: 0 });
    return this;
  }
  single() {
    this.mode = 'single';
    return this;
  }
  maybeSingle() {
    this.mode = 'maybeSingle';
    return this;
  }

  private embed(row: Row): Row {
    const out = { ...row };
    for (const [, alias, fk] of this.columns.matchAll(RELATION_RE)) {
      const related = this.db.table(alias).find((r) => r.id === row[fk]);
      if (alias === 'projects' && related && this.columns.includes('client:client_id(')) {
        const users = this.db.table('users');
        out[alias] = {
          ...related,
          client: users.find((user) => user.id === related.client_id) ?? null,
          freelancer: users.find((user) => user.id === related.freelancer_id) ?? null,
        };
      } else {
        out[alias] = related ? { ...related } : null;
      }
    }
    return out;
  }

  private execute(): { data: any; error: any } {
    const injected = this.db.takeFailure(this.table, this.op);
    if (injected) {
      this.db.log.push({ table: this.table, op: this.op, payload: this.payload, count: 0 });
      return { data: null, error: injected };
    }
    const rows = this.db.table(this.table);
    const match = (r: Row) => this.filters.every((f) => f(r));
    let result: Row[];

    switch (this.op) {
      case 'insert': {
        result = this.payload.map((r: Row) => ({ id: randomUUID(), ...r }));
        rows.push(...result);
        break;
      }
      case 'upsert': {
        const key = this.upsertOptions.onConflict ?? 'id';
        result = [];
        for (const r of this.payload as Row[]) {
          const existing = rows.find((row) => row[key] === r[key]);
          if (existing) {
            if (!this.upsertOptions.ignoreDuplicates) {
              Object.assign(existing, r);
              result.push(existing);
            }
          } else {
            const inserted = { id: randomUUID(), ...r };
            rows.push(inserted);
            result.push(inserted);
          }
        }
        break;
      }
      case 'update': {
        result = rows.filter(match);
        result.forEach((r) => Object.assign(r, this.payload));
        break;
      }
      case 'delete': {
        result = rows.filter(match);
        this.db.setTable(this.table, rows.filter((r) => !match(r)));
        break;
      }
      default:
        result = rows.filter(match);
    }

    this.db.log.push({ table: this.table, op: this.op, payload: this.payload, count: result.length });
    const data = result.map((r) => this.embed(r));

    if (this.mode === 'many') return { data, error: null };
    if (data.length === 1) return { data: data[0], error: null };
    if (data.length === 0 && this.mode === 'maybeSingle') return { data: null, error: null };
    return { data: null, error: { code: 'PGRST116', message: `expected 1 row, got ${data.length}` } };
  }

  then<T1 = any, T2 = never>(
    onFulfilled?: ((value: { data: any; error: any }) => T1 | PromiseLike<T1>) | null,
    onRejected?: ((reason: any) => T2 | PromiseLike<T2>) | null
  ): PromiseLike<T1 | T2> {
    return Promise.resolve().then(() => this.execute()).then(onFulfilled, onRejected);
  }
}

export class FakeSupabase {
  private tables: Record<string, Row[]> = {};
  log: Array<{ table: string; op: string; payload: any; count: number }> = [];
  private failures: Array<{ table: string; op: string; error: any }> = [];

  /** Makes the next `op` against `table` resolve with `error` instead of touching data. */
  failNext(table: string, op: string, error: any = { code: '23505', message: 'simulated failure' }) {
    this.failures.push({ table, op, error });
  }

  takeFailure(table: string, op: string): any | null {
    const idx = this.failures.findIndex((f) => f.table === table && f.op === op);
    if (idx === -1) return null;
    return this.failures.splice(idx, 1)[0].error;
  }

  reset(seed: Record<string, Row[]> = {}) {
    this.tables = Object.fromEntries(
      Object.entries(seed).map(([k, rows]) => [k, rows.map((r) => ({ ...r }))])
    );
    this.log = [];
    this.failures = [];
  }

  table(name: string): Row[] {
    if (!this.tables[name]) this.tables[name] = [];
    return this.tables[name];
  }

  setTable(name: string, rows: Row[]) {
    this.tables[name] = rows;
  }

  row(name: string, id: string): Row | undefined {
    return this.table(name).find((r) => r.id === id);
  }

  from(table: string) {
    return new FakeQuery(this, table);
  }

  storage = {
    from: (bucket: string) => ({
      createSignedUploadUrl: async (path: string) => {
        const injected = this.takeFailure(`storage:${bucket}`, 'createSignedUploadUrl');
        if (injected) {
          return { data: null, error: injected };
        }
        const token = `signed-token-${randomUUID()}`;
        return {
          data: {
            signedUrl: `https://placeholder.supabase.co/storage/v1/upload/sign/${bucket}/${path}?token=${token}`,
            token,
            path,
          },
          error: null,
        };
      },
    }),
  };
}

export const fakeSupabase = new FakeSupabase();
