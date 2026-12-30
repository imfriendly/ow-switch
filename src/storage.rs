use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::registry;
use crate::sha256;
use crate::time;
use crate::winfs;

pub const DEFAULT_OVERWATCH_EXE: &str = r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe";

const APP_DIR_NAME: &str = "ow-switch";
const STORE_FILE_NAME: &str = "store.bin";
const STORE_MAGIC: [u8; 4] = *b"OWSW";
const STORE_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub overwatch_exe_path: String,
    pub launch_on_switch: bool,
    pub snapshot_identity: bool,
    pub close_after_launch: bool,
    pub auto_capture: bool,
    pub minimize_to_tray: bool,
    pub force_close_on_switch: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            overwatch_exe_path: registry::detect_overwatch_exe()
                .unwrap_or_else(|| String::from(DEFAULT_OVERWATCH_EXE)),
            launch_on_switch: true,
            snapshot_identity: false,
            close_after_launch: false,
            auto_capture: true,
            minimize_to_tray: true,
            force_close_on_switch: true,
        }
    }
}

/// Saved account entry. Raw `token_bytes` and `identity_bytes` are redacted in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: u64,
    pub name: String,
    pub note: String,
    pub token_sha256: [u8; 32],
    pub created_unix: i64,
    pub last_used_unix: i64,
    pub token_bytes: Vec<u8>,
    pub identity_bytes: Option<Vec<u8>>,
}

impl fmt::Debug for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Profile")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("note", &self.note)
            .field("token_len", &self.token_bytes.len())
            .field("has_identity", &self.identity_bytes.is_some())
            .finish()
    }
}

impl Profile {
    pub fn new(
        id: u64,
        name: String,
        note: String,
        token_bytes: Vec<u8>,
        identity_bytes: Option<Vec<u8>>,
    ) -> Self {
        let now = time::now_unix_secs();
        let token_sha256 = sha256::sha256(&token_bytes);
        Self {
            id,
            name,
            note,
            token_sha256,
            created_unix: now,
            last_used_unix: now,
            token_bytes,
            identity_bytes,
        }
    }

    pub fn short_hash(&self) -> String {
        sha256::short_hex(&self.token_sha256)
    }

    pub fn formatted_last_used(&self) -> String {
        time::format_relative_unix(self.last_used_unix)
    }

    pub fn touch_last_used(&mut self) {
        self.last_used_unix = time::now_unix_secs();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreData {
    pub settings: Settings,
    pub next_id: u64,
    pub profiles: Vec<Profile>,
}

impl Default for StoreData {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            next_id: 1,
            profiles: Vec::new(),
        }
    }
}

pub struct Storage {
    root_dir: String,
}

impl Storage {
    pub fn open_default() -> Result<Self, String> {
        let base = winfs::get_env_var("LOCALAPPDATA")
            .ok_or_else(|| String::from("Environment variable LOCALAPPDATA is not set"))?;
        Self::open_in(winfs::join_path(&base, APP_DIR_NAME))
    }

    pub fn open_in(root_dir: String) -> Result<Self, String> {
        winfs::create_dir_all(&root_dir)?;
        Ok(Self { root_dir })
    }

    pub fn root_dir(&self) -> &str {
        &self.root_dir
    }

    fn store_path(&self) -> String {
        winfs::join_path(&self.root_dir, STORE_FILE_NAME)
    }

    pub fn load(&self) -> Result<StoreData, String> {
        let path = self.store_path();
        if !winfs::exists(&path) {
            return Ok(StoreData::default());
        }
        let raw = winfs::read_file(&path)?;
        let mut data = decode_store(&raw).map_err(|err| format!("Could not read {path}: {err}"))?;
        if data.settings.overwatch_exe_path.trim().is_empty() {
            data.settings.overwatch_exe_path = registry::detect_overwatch_exe()
                .unwrap_or_else(|| String::from(DEFAULT_OVERWATCH_EXE));
            let _ = self.save(&data);
        }
        Ok(data)
    }

    pub fn save(&self, data: &StoreData) -> Result<(), String> {
        let encoded = encode_store(data);
        winfs::atomic_write(&self.store_path(), &encoded)
    }
}

fn encode_store(data: &StoreData) -> Vec<u8> {
    let mut buf = Vec::with_capacity(256 + data.profiles.len() * 384);
    buf.extend_from_slice(&STORE_MAGIC);
    buf.extend_from_slice(&STORE_VERSION.to_le_bytes());

    let s = &data.settings;
    let mut flags: u8 = 0;
    if s.launch_on_switch {
        flags |= 1 << 0;
    }
    if s.snapshot_identity {
        flags |= 1 << 1;
    }
    if s.close_after_launch {
        flags |= 1 << 2;
    }
    if s.auto_capture {
        flags |= 1 << 3;
    }
    if s.minimize_to_tray {
        flags |= 1 << 4;
    }
    // Bit 5 is inverted so older v1 store.bin files default to `force_close_on_switch = true`.
    if !s.force_close_on_switch {
        flags |= 1 << 5;
    }
    buf.push(flags);
    write_str16(&mut buf, &s.overwatch_exe_path);

    buf.extend_from_slice(&data.next_id.to_le_bytes());
    let count = data.profiles.len().min(u16::MAX as usize) as u16;
    buf.extend_from_slice(&count.to_le_bytes());

    for p in data.profiles.iter().take(count as usize) {
        buf.extend_from_slice(&p.id.to_le_bytes());
        write_str16(&mut buf, &p.name);
        write_str16(&mut buf, &p.note);
        buf.extend_from_slice(&p.token_sha256);
        buf.extend_from_slice(&p.created_unix.to_le_bytes());
        buf.extend_from_slice(&p.last_used_unix.to_le_bytes());
        write_bytes32(&mut buf, &p.token_bytes);
        match &p.identity_bytes {
            Some(idb) => write_bytes32(&mut buf, idb),
            None => buf.extend_from_slice(&0u32.to_le_bytes()),
        }
    }

    buf
}

fn decode_store(raw: &[u8]) -> Result<StoreData, String> {
    let mut r = Reader { bytes: raw, pos: 0 };
    let magic = r.read_exact::<4>()?;
    if magic != STORE_MAGIC {
        return Err(String::from("Invalid store header"));
    }
    let version = r.read_u16()?;
    if version != STORE_VERSION {
        return Err(format!("Unsupported store version {version}"));
    }

    let flags = r.read_u8()?;
    let overwatch_exe_path = r.read_str16()?;
    let settings = Settings {
        overwatch_exe_path,
        launch_on_switch: (flags & (1 << 0)) != 0,
        snapshot_identity: (flags & (1 << 1)) != 0,
        close_after_launch: (flags & (1 << 2)) != 0,
        auto_capture: (flags & (1 << 3)) != 0,
        minimize_to_tray: (flags & (1 << 4)) != 0,
        force_close_on_switch: (flags & (1 << 5)) == 0,
    };

    let mut next_id = r.read_u64()?;
    let count = r.read_u16()? as usize;
    let mut profiles = Vec::with_capacity(count.min(256));

    for _ in 0..count {
        let id = r.read_u64()?;
        let name = r.read_str16()?;
        let note = r.read_str16()?;
        let token_sha256 = r.read_exact::<32>()?;
        let created_unix = r.read_i64()?;
        let last_used_unix = r.read_i64()?;
        let token_bytes = r.read_bytes32()?;
        let id_raw = r.read_bytes32()?;
        let identity_bytes = if id_raw.is_empty() { None } else { Some(id_raw) };

        if id >= next_id {
            next_id = id + 1;
        }
        profiles.push(Profile {
            id,
            name,
            note,
            token_sha256,
            created_unix,
            last_used_unix,
            token_bytes,
            identity_bytes,
        });
    }

    Ok(StoreData {
        settings,
        next_id: next_id.max(1),
        profiles,
    })
}

fn write_str16(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize);
    buf.extend_from_slice(&(len as u16).to_le_bytes());
    buf.extend_from_slice(&bytes[..len]);
}

fn write_bytes32(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = bytes.len().min(u32::MAX as usize);
    buf.extend_from_slice(&(len as u32).to_le_bytes());
    buf.extend_from_slice(&bytes[..len]);
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let end = self
            .pos
            .checked_add(N)
            .ok_or_else(|| String::from("Unexpected EOF"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| String::from("Truncated store file"))?;
        self.pos = end;
        let mut out = [0u8; N];
        out.copy_from_slice(slice);
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_exact::<1>()?[0])
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.read_exact::<2>()?))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.read_exact::<4>()?))
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.read_exact::<8>()?))
    }

    fn read_i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.read_exact::<8>()?))
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| String::from("Length overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| String::from("Truncated store payload"))?;
        self.pos = end;
        Ok(slice)
    }

    fn read_str16(&mut self) -> Result<String, String> {
        let len = self.read_u16()? as usize;
        let slice = self.read_slice(len)?;
        let s = core::str::from_utf8(slice).map_err(|_| String::from("Invalid UTF-8 in store"))?;
        Ok(String::from(s))
    }

    fn read_bytes32(&mut self) -> Result<Vec<u8>, String> {
        let len = self.read_u32()? as usize;
        Ok(self.read_slice(len)?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_store_roundtrip_and_redacted_debug() {
        let dir =
            std::env::temp_dir().join(format!("ow-switch-bin-{}", time::now_filetime_100ns()));
        let dir_str = dir.to_string_lossy().into_owned();
        let storage = Storage::open_in(dir_str).expect("open temp storage");

        let mut data = StoreData {
            settings: Settings {
                overwatch_exe_path: String::from(r"C:\Games\Overwatch\_retail_\Overwatch.exe"),
                launch_on_switch: false,
                snapshot_identity: true,
                close_after_launch: true,
                auto_capture: false,
                minimize_to_tray: false,
                force_close_on_switch: false,
            },
            next_id: 2,
            profiles: Vec::new(),
        };
        let prof = Profile::new(
            1,
            String::from("Main"),
            String::from("Tank"),
            b"secret-token-bytes".to_vec(),
            Some(b"secret-id-bytes".to_vec()),
        );
        let dbg = format!("{prof:?}");
        assert!(!dbg.contains("secret-token"));
        assert!(!dbg.contains("secret-id"));

        data.profiles.push(prof);
        storage.save(&data).expect("save store.bin");

        let loaded = storage.load().expect("load store.bin");
        assert_eq!(loaded, data);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
