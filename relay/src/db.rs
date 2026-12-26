use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const PAIR_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const PAIR_TTL_MS: i64 = 5 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Machine,
    Mobile,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Machine => "machine",
            Self::Mobile => "mobile",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "machine" => Some(Self::Machine),
            "mobile" => Some(Self::Mobile),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceRow {
    pub id: String,
    pub group_id: String,
    pub kind: DeviceKind,
    pub name: String,
    pub created_at: i64,
    pub last_seen: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredDevice {
    pub token: String,
    pub device_id: String,
    pub group_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingCode {
    pub code: String,
    pub expires_at: i64,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn hash_token(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    hex::encode(h.finalize())
}

fn new_token() -> String {
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

fn new_id(prefix: &str) -> String {
    let mut buf = [0u8; 9];
    rand::rng().fill_bytes(&mut buf);
    format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(buf))
}

fn new_pair_code() -> String {
    let mut buf = [0u8; 6];
    rand::rng().fill_bytes(&mut buf);
    buf.iter()
        .map(|b| PAIR_ALPHABET[(*b as usize) % PAIR_ALPHABET.len()] as char)
        .collect()
}

pub struct RelayDb {
    conn: Mutex<Connection>,
}

impl RelayDb {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = if path == Path::new(":memory:") {
            Connection::open_in_memory()?
        } else {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            Connection::open(path)?
        };
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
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
             );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn register_machine(&self, raw_name: &str) -> rusqlite::Result<RegisteredDevice> {
        let now = now_ms();
        let group_id = new_id("grp");
        let device_id = new_id("mac");
        let token = new_token();
        let name: String = raw_name.trim().chars().take(80).collect();
        let name = if name.is_empty() { "VS Code".to_owned() } else { name };
        let conn = self.lock();
        conn.execute("INSERT INTO groups (id, created_at) VALUES (?1, ?2)", params![group_id, now])?;
        conn.execute(
            "INSERT INTO devices (id, group_id, kind, name, token_hash, created_at, last_seen) VALUES (?1, ?2, 'machine', ?3, ?4, ?5, ?6)",
            params![device_id, group_id, name, hash_token(&token), now, now],
        )?;
        Ok(RegisteredDevice { token, device_id, group_id })
    }

    pub fn auth_token(&self, token: &str) -> rusqlite::Result<Option<DeviceRow>> {
        if token.len() < 16 {
            return Ok(None);
        }
        let hash = hash_token(token);
        let conn = self.lock();
        let row = conn
            .query_row(
                "SELECT id, group_id, kind, name, created_at, last_seen, revoked_at FROM devices WHERE token_hash = ?1 AND revoked_at IS NULL",
                params![hash],
                |r| {
                    let kind_str: String = r.get(2)?;
                    Ok(DeviceRow {
                        id: r.get(0)?,
                        group_id: r.get(1)?,
                        kind: DeviceKind::parse(&kind_str).unwrap_or(DeviceKind::Machine),
                        name: r.get(3)?,
                        created_at: r.get(4)?,
                        last_seen: r.get(5)?,
                        revoked_at: r.get(6)?,
                    })
                },
            )
            .optional()?;
        let Some(row) = row else { return Ok(None) };
        conn.execute("UPDATE devices SET last_seen = ?1 WHERE id = ?2", params![now_ms(), row.id])?;
        Ok(Some(row))
    }

    pub fn create_pairing(&self, group_id: &str, created_by: &str) -> rusqlite::Result<PairingCode> {
        let now = now_ms();
        let expires_at = now + PAIR_TTL_MS;
        let conn = self.lock();
        let _ = conn.execute("DELETE FROM pairings WHERE expires_at < ?1 OR claimed_at IS NOT NULL", params![now]);
        for _ in 0..8 {
            let code = new_pair_code();
            if conn
                .execute(
                    "INSERT INTO pairings (code, group_id, created_by, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![code, group_id, created_by, expires_at],
                )
                .is_ok()
            {
                return Ok(PairingCode { code, expires_at });
            }
        }
        Err(rusqlite::Error::ExecuteReturnedResults)
    }

    pub fn claim_pairing(&self, raw_code: &str, raw_name: &str, kind: DeviceKind) -> Option<RegisteredDevice> {
        let code: String = raw_code
            .trim()
            .to_ascii_uppercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        if code.len() != 6 {
            return None;
        }
        let now = now_ms();
        let conn = self.lock();
        let (group_id, expires_at, claimed_at): (String, i64, Option<i64>) = conn
            .query_row(
                "SELECT group_id, expires_at, claimed_at FROM pairings WHERE code = ?1",
                params![code],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .ok()
            .flatten()?;
        if claimed_at.is_some() || expires_at < now {
            return None;
        }
        let changed = conn
            .execute(
                "UPDATE pairings SET claimed_at = ?1 WHERE code = ?2 AND claimed_at IS NULL",
                params![now, code],
            )
            .ok()?;
        if changed == 0 {
            return None;
        }
        let prefix = if kind == DeviceKind::Mobile { "mob" } else { "mac" };
        let device_id = new_id(prefix);
        let token = new_token();
        let name: String = raw_name.trim().chars().take(80).collect();
        let name = if name.is_empty() {
            if kind == DeviceKind::Mobile { "Mobile App".to_owned() } else { "VS Code".to_owned() }
        } else {
            name
        };
        conn.execute(
            "INSERT INTO devices (id, group_id, kind, name, token_hash, created_at, last_seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![device_id, group_id, kind.as_str(), name, hash_token(&token), now, now],
        )
        .ok()?;
        Some(RegisteredDevice { token, device_id, group_id })
    }

    pub fn list_devices(&self, group_id: &str) -> Vec<DeviceRow> {
        let conn = self.lock();
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, group_id, kind, name, created_at, last_seen, revoked_at FROM devices WHERE group_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![group_id], |r| {
            let kind_str: String = r.get(2)?;
            Ok(DeviceRow {
                id: r.get(0)?,
                group_id: r.get(1)?,
                kind: DeviceKind::parse(&kind_str).unwrap_or(DeviceKind::Machine),
                name: r.get(3)?,
                created_at: r.get(4)?,
                last_seen: r.get(5)?,
                revoked_at: r.get(6)?,
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    pub fn revoke_device(&self, group_id: &str, device_id: &str) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE devices SET revoked_at = ?1 WHERE id = ?2 AND group_id = ?3 AND revoked_at IS NULL",
            params![now_ms(), device_id, group_id],
        )
        .is_ok_and(|n| n > 0)
    }

    pub fn set_push_token(&self, device_id: &str, push_token: Option<&str>) {
        let conn = self.lock();
        let _ = conn.execute(
            "UPDATE devices SET push_token = ?1 WHERE id = ?2",
            params![push_token, device_id],
        );
    }
}
