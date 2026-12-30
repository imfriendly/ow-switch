use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::time;
use crate::winfs;

const TICKS_PER_SEC: u64 = 10_000_000;

/// Non-sensitive BattleTag metadata read from Battle.net's local `CachedData.db`
/// (`login_cache` table) and `Account\<id>\account.db` modification timestamps.
/// Never touches DPAPI blobs, tokens, or emails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedBattleTag {
    pub display_name: String,
    pub discriminator: String,
    pub account_id_lo: i64,
    /// Last modification timestamp as a 100-nanosecond Windows FILETIME.
    pub updated_at_100ns: Option<u64>,
}

impl DetectedBattleTag {
    /// Returns true if the Battle.net cache or account folder was modified within `max_age_secs`.
    pub fn is_recent_secs(&self, max_age_secs: u64) -> bool {
        let Some(ts) = self.updated_at_100ns else {
            return false;
        };
        let now = time::now_filetime_100ns();
        now >= ts && (now - ts) <= max_age_secs.saturating_mul(TICKS_PER_SEC)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LoginCacheRow {
    rowid: i64,
    battle_tag: String,
    account_id_lo: i64,
}

/// Inspect `%LOCALAPPDATA%\Battle.net\CachedData.db` (read-only) to find the most recently
/// active BattleTag, cross-referenced with `%LOCALAPPDATA%\Battle.net\Account\<id>\account.db`
/// modification timestamps.
pub fn detect_latest_battletag() -> Option<DetectedBattleTag> {
    let local_app_data = winfs::get_env_var("LOCALAPPDATA")?;
    let bnet_dir = winfs::join_path(&local_app_data, "Battle.net");
    detect_latest_battletag_in(&bnet_dir)
}

fn detect_latest_battletag_in(bnet_dir: &str) -> Option<DetectedBattleTag> {
    let db_path = winfs::join_path(bnet_dir, "CachedData.db");
    let db_mtime = winfs::mtime_100ns(&db_path);
    let bytes = winfs::read_file(&db_path).ok()?;
    let rows = parse_login_cache_rows(&bytes)?;
    if rows.is_empty() {
        return None;
    }

    let accounts_dir = winfs::join_path(bnet_dir, "Account");
    let mut best: Option<(Option<u64>, i64, LoginCacheRow)> = None;

    for row in rows {
        let acct_mtime = account_db_mtime(&accounts_dir, row.account_id_lo);
        let is_better = match &best {
            None => true,
            Some((best_mtime, best_rowid, _)) => match (acct_mtime, *best_mtime) {
                (Some(a), Some(b)) if a != b => a > b,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                _ => row.rowid > *best_rowid,
            },
        };
        if is_better {
            best = Some((acct_mtime, row.rowid, row));
        }
    }

    let (acct_mtime, _, row) = best?;
    let (display_name, discriminator) = split_battletag(&row.battle_tag)?;
    let updated_at_100ns = match (acct_mtime, db_mtime) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    Some(DetectedBattleTag {
        display_name,
        discriminator,
        account_id_lo: row.account_id_lo,
        updated_at_100ns,
    })
}

fn account_db_mtime(accounts_dir: &str, account_id_lo: i64) -> Option<u64> {
    if account_id_lo <= 0 {
        return None;
    }
    let dir = winfs::join_path(accounts_dir, &format!("{account_id_lo}"));
    let acct_db = winfs::join_path(&dir, "account.db");
    winfs::mtime_100ns(&acct_db).or_else(|| winfs::mtime_100ns(&dir))
}

fn split_battletag(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((name, disc)) = trimmed.split_once('#') {
        let name = name.trim();
        let disc = disc.trim();
        if !name.is_empty() && !disc.is_empty() && disc.chars().all(|c| c.is_ascii_digit()) {
            return Some((name.to_string(), format!("#{disc}")));
        }
    }
    Some((trimmed.to_string(), String::new()))
}

// Minimal read-only SQLite 3 B-tree reader for `login_cache`.

#[derive(Clone, Debug)]
enum SqliteValue<'a> {
    Null,
    Int(i64),
    Text(&'a str),
    Other,
}

fn parse_login_cache_rows(db: &[u8]) -> Option<Vec<LoginCacheRow>> {
    if db.len() < 100 || &db[0..16] != b"SQLite format 3\0" {
        return None;
    }
    let raw_page_size = u16::from_be_bytes([db[16], db[17]]) as usize;
    let page_size = if raw_page_size == 1 {
        65536
    } else {
        raw_page_size
    };
    if page_size < 512 || !page_size.is_power_of_two() || db.len() < page_size {
        return None;
    }

    // Step 1: Locate `login_cache` rootpage in `sqlite_master` (page 1)
    let mut login_cache_root: Option<u32> = None;
    visit_table_btree(db, page_size, 1, 0, &mut |_rowid, cols| {
        if let (
            Some(SqliteValue::Text("table")),
            Some(SqliteValue::Text("login_cache")),
            Some(SqliteValue::Int(rootpage)),
        ) = (cols.first(), cols.get(1), cols.get(3))
            && *rootpage > 0
            && let Ok(rp) = u32::try_from(*rootpage)
        {
            login_cache_root = Some(rp);
        }
    });

    let root_page = login_cache_root?;

    // Step 2: Read `(rowid, battle_tag, account_id_lo)` from `login_cache`.
    // Schema: (name, environment, battle_tag, account_id_hi, account_id_lo, connected_environments)
    // Column 0 (`name` / email) is intentionally ignored.
    let mut rows = Vec::new();
    visit_table_btree(db, page_size, root_page, 0, &mut |rowid, cols| {
        if let (Some(SqliteValue::Text(tag)), Some(SqliteValue::Int(acct_lo))) =
            (cols.get(2), cols.get(4))
            && !tag.trim().is_empty()
        {
            rows.push(LoginCacheRow {
                rowid,
                battle_tag: (*tag).to_string(),
                account_id_lo: *acct_lo,
            });
        }
    });

    Some(rows)
}

fn visit_table_btree<'a, F>(
    db: &'a [u8],
    page_size: usize,
    page_num: u32,
    depth: u8,
    on_row: &mut F,
) where
    F: FnMut(i64, &[SqliteValue<'a>]),
{
    if page_num == 0 || depth > 16 {
        return;
    }
    let page_start = (page_num as usize).saturating_sub(1).saturating_mul(page_size);
    let Some(page) = db.get(page_start..page_start.saturating_add(page_size)) else {
        return;
    };
    let header_off = if page_num == 1 { 100 } else { 0 };
    if page.len() < header_off + 8 {
        return;
    }

    let page_type = page[header_off];
    let cell_count =
        u16::from_be_bytes([page[header_off + 3], page[header_off + 4]]) as usize;

    match page_type {
        // Interior table B-tree page
        0x05 => {
            if page.len() < header_off + 12 {
                return;
            }
            let ptr_array_start = header_off + 12;
            for i in 0..cell_count {
                let ptr_pos = ptr_array_start + i * 2;
                let Some(ptr_bytes) = page.get(ptr_pos..ptr_pos + 2) else {
                    break;
                };
                let cell_off = u16::from_be_bytes([ptr_bytes[0], ptr_bytes[1]]) as usize;
                let Some(child_bytes) = page.get(cell_off..cell_off + 4) else {
                    continue;
                };
                let child_page = u32::from_be_bytes([
                    child_bytes[0],
                    child_bytes[1],
                    child_bytes[2],
                    child_bytes[3],
                ]);
                visit_table_btree(db, page_size, child_page, depth + 1, on_row);
            }
            let right_child = u32::from_be_bytes([
                page[header_off + 8],
                page[header_off + 9],
                page[header_off + 10],
                page[header_off + 11],
            ]);
            visit_table_btree(db, page_size, right_child, depth + 1, on_row);
        }
        // Leaf table B-tree page
        0x0D => {
            let ptr_array_start = header_off + 8;
            let mut values = Vec::with_capacity(8);
            for i in 0..cell_count {
                let ptr_pos = ptr_array_start + i * 2;
                let Some(ptr_bytes) = page.get(ptr_pos..ptr_pos + 2) else {
                    break;
                };
                let cell_off = u16::from_be_bytes([ptr_bytes[0], ptr_bytes[1]]) as usize;
                let Some(cell) = page.get(cell_off..) else {
                    continue;
                };
                let Some((payload_len, n1)) = read_varint(cell) else {
                    continue;
                };
                let Some((rowid, n2)) = cell.get(n1..).and_then(read_varint) else {
                    continue;
                };
                let payload_start = n1 + n2;
                let Some(payload_len) = usize::try_from(payload_len).ok() else {
                    continue;
                };
                let Some(payload) = cell.get(payload_start..payload_start.saturating_add(payload_len))
                else {
                    continue;
                };
                values.clear();
                if decode_record(payload, &mut values) {
                    on_row(rowid, &values);
                }
            }
        }
        _ => {}
    }
}

fn decode_record<'a>(payload: &'a [u8], out: &mut Vec<SqliteValue<'a>>) -> bool {
    let Some((header_len_i64, mut hdr_pos)) = read_varint(payload) else {
        return false;
    };
    let Ok(header_len) = usize::try_from(header_len_i64) else {
        return false;
    };
    if header_len > payload.len() || header_len < hdr_pos {
        return false;
    }

    let mut serial_types = Vec::with_capacity(8);
    while hdr_pos < header_len {
        let Some((st, n)) = read_varint(&payload[hdr_pos..header_len]) else {
            return false;
        };
        serial_types.push(st as u64);
        hdr_pos += n;
    }

    let mut data_pos = header_len;
    for st in serial_types {
        let val = match st {
            0 => SqliteValue::Null,
            1 => {
                let Some(b) = payload.get(data_pos..data_pos + 1) else {
                    return false;
                };
                data_pos += 1;
                SqliteValue::Int(b[0] as i8 as i64)
            }
            2 => {
                let Some(b) = payload.get(data_pos..data_pos + 2) else {
                    return false;
                };
                data_pos += 2;
                SqliteValue::Int(i16::from_be_bytes([b[0], b[1]]) as i64)
            }
            3 => {
                let Some(b) = payload.get(data_pos..data_pos + 3) else {
                    return false;
                };
                data_pos += 3;
                let sign = if b[0] & 0x80 != 0 { 0xFF } else { 0x00 };
                SqliteValue::Int(i32::from_be_bytes([sign, b[0], b[1], b[2]]) as i64)
            }
            4 => {
                let Some(b) = payload.get(data_pos..data_pos + 4) else {
                    return false;
                };
                data_pos += 4;
                SqliteValue::Int(i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as i64)
            }
            5 => {
                let Some(b) = payload.get(data_pos..data_pos + 6) else {
                    return false;
                };
                data_pos += 6;
                let sign = if b[0] & 0x80 != 0 { 0xFF } else { 0x00 };
                SqliteValue::Int(i64::from_be_bytes([
                    sign, sign, b[0], b[1], b[2], b[3], b[4], b[5],
                ]))
            }
            6 => {
                let Some(b) = payload.get(data_pos..data_pos + 8) else {
                    return false;
                };
                data_pos += 8;
                SqliteValue::Int(i64::from_be_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
                ]))
            }
            7 => {
                if payload.get(data_pos..data_pos + 8).is_none() {
                    return false;
                }
                data_pos += 8;
                SqliteValue::Other
            }
            8 => SqliteValue::Int(0),
            9 => SqliteValue::Int(1),
            10 | 11 => SqliteValue::Other,
            n if n >= 12 && n % 2 == 0 => {
                let len = ((n - 12) / 2) as usize;
                if payload.get(data_pos..data_pos.saturating_add(len)).is_none() {
                    return false;
                }
                data_pos += len;
                SqliteValue::Other
            }
            n if n >= 13 && n % 2 == 1 => {
                let len = ((n - 13) / 2) as usize;
                let Some(slice) = payload.get(data_pos..data_pos.saturating_add(len)) else {
                    return false;
                };
                data_pos += len;
                match core::str::from_utf8(slice) {
                    Ok(s) => SqliteValue::Text(s),
                    Err(_) => SqliteValue::Other,
                }
            }
            _ => return false,
        };
        out.push(val);
    }

    true
}

fn read_varint(bytes: &[u8]) -> Option<(i64, usize)> {
    let mut val: u64 = 0;
    for (idx, &b) in bytes.iter().take(9).enumerate() {
        if idx == 8 {
            val = (val << 8) | (b as u64);
            return Some((val as i64, 9));
        }
        val = (val << 7) | ((b & 0x7F) as u64);
        if b & 0x80 == 0 {
            return Some((val as i64, idx + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn splits_battletag_cleanly() {
        assert_eq!(
            split_battletag("Player#1234"),
            Some((String::from("Player"), String::from("#1234")))
        );
        assert_eq!(
            split_battletag("NoDisc"),
            Some((String::from("NoDisc"), String::new()))
        );
        assert_eq!(split_battletag("   "), None);
    }

    #[test]
    fn parses_synthetic_sqlite_login_cache() {
        let page_size = 512usize;
        let mut db = vec![0u8; page_size * 2];
        db[0..16].copy_from_slice(b"SQLite format 3\0");
        db[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());

        fn encode_text_serial(s: &str) -> u8 {
            (s.len() * 2 + 13) as u8
        }

        let mut m_rec = Vec::new();
        let m_hdr = vec![
            6u8,
            encode_text_serial("table"),
            encode_text_serial("login_cache"),
            encode_text_serial("login_cache"),
            1u8,
            encode_text_serial(""),
        ];
        m_rec.extend_from_slice(&m_hdr);
        m_rec.extend_from_slice(b"table");
        m_rec.extend_from_slice(b"login_cache");
        m_rec.extend_from_slice(b"login_cache");
        m_rec.push(2u8);

        let mut m_cell = vec![m_rec.len() as u8, 1u8];
        m_cell.extend_from_slice(&m_rec);
        let m_off = page_size - m_cell.len();
        db[m_off..page_size].copy_from_slice(&m_cell);

        db[100] = 0x0D;
        db[103..105].copy_from_slice(&1u16.to_be_bytes());
        db[108..110].copy_from_slice(&(m_off as u16).to_be_bytes());

        let mut l_rec = Vec::new();
        let l_hdr = vec![
            6u8,
            encode_text_serial("x"),
            encode_text_serial("us"),
            encode_text_serial("Player#4242"),
            9u8,
            4u8,
        ];
        l_rec.extend_from_slice(&l_hdr);
        l_rec.extend_from_slice(b"x");
        l_rec.extend_from_slice(b"us");
        l_rec.extend_from_slice(b"Player#4242");
        l_rec.extend_from_slice(&999_888i32.to_be_bytes());

        let mut l_cell = vec![l_rec.len() as u8, 7u8];
        l_cell.extend_from_slice(&l_rec);
        let p2 = page_size;
        let l_off = page_size - l_cell.len();
        db[p2 + l_off..p2 + page_size].copy_from_slice(&l_cell);

        db[p2] = 0x0D;
        db[p2 + 3..p2 + 5].copy_from_slice(&1u16.to_be_bytes());
        db[p2 + 8..p2 + 10].copy_from_slice(&(l_off as u16).to_be_bytes());

        let rows = parse_login_cache_rows(&db).expect("parse synthetic sqlite");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].rowid, 7);
        assert_eq!(rows[0].battle_tag, "Player#4242");
        assert_eq!(rows[0].account_id_lo, 999_888);
    }
}
