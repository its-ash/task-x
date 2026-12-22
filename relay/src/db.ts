import { createHash, randomBytes } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';

export type DeviceKind = 'machine' | 'mobile';

export interface DeviceRow {
  id: string;
  group_id: string;
  kind: DeviceKind;
  name: string;
  push_token: string | null;
  created_at: number;
  last_seen: number;
  revoked_at: number | null;
}

const PAIR_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
const PAIR_TTL_MS = 5 * 60 * 1000;

export function hashToken(token: string): string {
  return createHash('sha256').update(token).digest('hex');
}

function newToken(): string {
  return randomBytes(32).toString('base64url');
}

function newId(prefix: string): string {
  return `${prefix}_${randomBytes(9).toString('base64url')}`;
}

function newPairCode(): string {
  const bytes = randomBytes(6);
  let out = '';
  for (let i = 0; i < 6; i++) out += PAIR_ALPHABET[bytes[i] % PAIR_ALPHABET.length];
  return out;
}

export class RelayDb {
  private readonly db: DatabaseSync;

  constructor(dbPath: string) {
    if (dbPath !== ':memory:') mkdirSync(path.dirname(dbPath), { recursive: true });
    this.db = new DatabaseSync(dbPath);
    this.db.exec(`
      PRAGMA journal_mode = WAL;
      PRAGMA foreign_keys = ON;
      CREATE TABLE IF NOT EXISTS groups (
        id TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS devices (
        id TEXT PRIMARY KEY,
        group_id TEXT NOT NULL REFERENCES groups(id),
        kind TEXT NOT NULL CHECK(kind IN ('machine', 'mobile')),
        name TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        push_token TEXT,
        created_at INTEGER NOT NULL,
        last_seen INTEGER NOT NULL,
        revoked_at INTEGER
      );
      CREATE INDEX IF NOT EXISTS idx_devices_group ON devices(group_id);
      CREATE TABLE IF NOT EXISTS pairings (
        code TEXT PRIMARY KEY,
        group_id TEXT NOT NULL REFERENCES groups(id),
        created_by TEXT NOT NULL,
        expires_at INTEGER NOT NULL,
        claimed_at INTEGER
      );
    `);
  }

  close(): void {
    this.db.close();
  }

  registerMachine(name: string): { token: string; deviceId: string; groupId: string } {
    const now = Date.now();
    const groupId = newId('grp');
    const deviceId = newId('mac');
    const token = newToken();
    this.db.prepare('INSERT INTO groups (id, created_at) VALUES (?, ?)').run(groupId, now);
    this.db
      .prepare('INSERT INTO devices (id, group_id, kind, name, token_hash, created_at, last_seen) VALUES (?, ?, ?, ?, ?, ?, ?)')
      .run(deviceId, groupId, 'machine', name.slice(0, 80) || 'VS Code', hashToken(token), now, now);
    return { token, deviceId, groupId };
  }

  authToken(token: string): DeviceRow | undefined {
    if (!token || token.length < 16) return undefined;
    const row = this.db
      .prepare('SELECT id, group_id, kind, name, push_token, created_at, last_seen, revoked_at FROM devices WHERE token_hash = ? AND revoked_at IS NULL')
      .get(hashToken(token)) as DeviceRow | undefined;
    if (row) {
      this.db.prepare('UPDATE devices SET last_seen = ? WHERE id = ?').run(Date.now(), row.id);
    }
    return row;
  }

  createPairing(groupId: string, createdBy: string): { code: string; expiresAt: number } {
    const now = Date.now();
    this.db.prepare('DELETE FROM pairings WHERE expires_at < ? OR claimed_at IS NOT NULL').run(now);
    const expiresAt = now + PAIR_TTL_MS;
    for (let i = 0; i < 8; i++) {
      const code = newPairCode();
      try {
        this.db
          .prepare('INSERT INTO pairings (code, group_id, created_by, expires_at) VALUES (?, ?, ?, ?)')
          .run(code, groupId, createdBy, expiresAt);
        return { code, expiresAt };
      } catch {
        // retry on rare collision
      }
    }
    throw new Error('Could not generate pairing code');
  }

  claimPairing(rawCode: string, deviceName: string, kind: DeviceKind = 'mobile'): { token: string; deviceId: string; groupId: string } | undefined {
    const code = rawCode.trim().toUpperCase().replace(/[^A-Z0-9]/g, '');
    if (code.length !== 6) return undefined;
    const now = Date.now();
    const row = this.db
      .prepare('SELECT code, group_id, expires_at, claimed_at FROM pairings WHERE code = ?')
      .get(code) as { code: string; group_id: string; expires_at: number; claimed_at: number | null } | undefined;
    if (!row || row.claimed_at !== null || row.expires_at < now) return undefined;
    const updated = this.db
      .prepare('UPDATE pairings SET claimed_at = ? WHERE code = ? AND claimed_at IS NULL')
      .run(now, code);
    if (updated.changes === 0) return undefined;
    const deviceId = newId(kind === 'mobile' ? 'mob' : 'mac');
    const token = newToken();
    this.db
      .prepare('INSERT INTO devices (id, group_id, kind, name, token_hash, created_at, last_seen) VALUES (?, ?, ?, ?, ?, ?, ?)')
      .run(deviceId, row.group_id, kind, deviceName.slice(0, 80) || (kind === 'mobile' ? 'Mobile App' : 'VS Code'), hashToken(token), now, now);
    return { token, deviceId, groupId: row.group_id };
  }

  listDevices(groupId: string): Omit<DeviceRow, 'push_token'>[] {
    return this.db
      .prepare('SELECT id, group_id, kind, name, created_at, last_seen, revoked_at FROM devices WHERE group_id = ? AND revoked_at IS NULL ORDER BY created_at DESC')
      .all(groupId) as Omit<DeviceRow, 'push_token'>[];
  }

  revokeDevice(groupId: string, deviceId: string): boolean {
    const res = this.db
      .prepare('UPDATE devices SET revoked_at = ? WHERE id = ? AND group_id = ? AND revoked_at IS NULL')
      .run(Date.now(), deviceId, groupId);
    return Number(res.changes) > 0;
  }

  setPushToken(deviceId: string, pushToken: string | null): void {
    this.db.prepare('UPDATE devices SET push_token = ? WHERE id = ?').run(pushToken, deviceId);
  }
}
