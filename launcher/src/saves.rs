// --- ASAV Save Parsing & Backups ---
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const ASAV_MAGIC: &[u8; 4] = b"ASAV";
const ASAV_HEADER_MIN: usize = 0x170;

/// Represents one parsed story save slot (`SARC*`) container.
#[derive(Debug, Clone)]
pub struct SaveSlot {
    pub slot_id: String,
    pub mission_name: String,
    pub progress_pct: f32,
    pub is_autosave: bool,
    pub timestamp: u32,
    pub file_size: u64,
    pub version_num: u64,
    #[allow(dead_code)] // filled by the scan; the save list does not show it yet
    pub is_encrypted: bool,
    pub container_dir: PathBuf,
}

impl SaveSlot {
    /// Formats Unix save timestamp into UTC date/time string.
    pub fn display_date(&self) -> String {
        format_unix_ts(self.timestamp)
    }

    /// Returns save blob size in KiB.
    pub fn size_kb(&self) -> f64 {
        self.file_size as f64 / 1024.0
    }
}

/// Represents one archived save directory snapshot on disk.
#[derive(Debug, Clone)]
pub struct SaveBackupEntry {
    pub name: String,
    pub path: PathBuf,
    pub slot_count: usize,
    pub latest_mission: String,
    pub latest_pct: f32,
}

#[derive(Debug, Clone, Default)]
pub struct SaveInventory {
    pub title_root: Option<PathBuf>,
    pub active_saves_dir: Option<PathBuf>,
    pub slots: Vec<SaveSlot>,
    pub profile_containers: usize,
    pub backups: Vec<SaveBackupEntry>,
}

/// Editable fields staged in the Save Editor UI for a selected save slot.
#[derive(Debug, Clone)]
pub struct SaveEditorDraft {
    pub loaded_for_dir: Option<PathBuf>,
    pub loading: bool,
    pub stats_loaded: bool,
    pub mac_valid: bool,
    pub header_joaat_valid: bool,
    pub account0_dollars: f64,
    pub account1_dollars: f64,
    pub relationship_raw: i64,
    pub criminal_status_raw: i64,
    pub criminal_tier_raw: i64,
    pub status_flags_raw: i64,
    pub lucia_meter: f64,
    pub jason_meter: f64,
    pub lucia_attrs: String,
    pub jason_attrs: String,
    pub health: f64,
    pub secondary_stat: f64,
    pub pos_x: f64,
    pub pos_y: f64,
    pub pos_z: f64,
    pub clock_hour: i64,
    pub clock_min: i64,
    pub clock_sec: i64,
    pub clock_day: i64,
    pub outfits_total: usize,
    pub outfits_unlocked: usize,
    pub unlock_outfits: bool,
    pub max_lucia_jason_attrs: bool,
    /// The in-game date (year-month-day), read only.
    pub game_date: String,
    /// Armour on both characters' saved outfits, and its most.
    pub armour: f64,
    pub armour_max: f64,
    pub ammo: Vec<CarriedItem>,
    pub consumables: Vec<CarriedItem>,
    pub cheats: Vec<CheatEntry>,
    pub cheats_found: usize,
    pub cheats_unlocked: usize,
    pub cheats_before_story_end: bool,
    pub refill_ammo: bool,
    pub max_consumables: bool,
    pub full_armour: bool,
    pub unlock_cheats: bool,
    pub cheats_early: bool,
    pub status_message: String,
    pub error_message: Option<String>,
}

/// An item a character carries, as save-tool reports it (`who|label|qty|most`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedItem {
    pub who: String,
    pub label: String,
    pub qty: i64,
    pub most: i64,
}

/// One story-mode cheat (`name|buttons|on`, `off` or `missing`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheatEntry {
    pub name: String,
    pub buttons: String,
    pub state: String,
}

fn parse_carried(v: &str) -> Option<CarriedItem> {
    let mut p = v.split('|');
    let (who, label, qty, most) = (p.next()?, p.next()?, p.next()?, p.next()?);
    Some(CarriedItem { who: who.into(), label: label.into(), qty: qty.parse().ok()?, most: most.parse().ok()? })
}

fn parse_cheat(v: &str) -> Option<CheatEntry> {
    let mut p = v.rsplitn(3, '|');
    let (state, buttons, name) = (p.next()?, p.next()?, p.next()?);
    Some(CheatEntry { name: name.into(), buttons: buttons.into(), state: state.into() })
}

impl Default for SaveEditorDraft {
    fn default() -> Self {
        Self {
            loaded_for_dir: None,
            loading: false,
            stats_loaded: false,
            mac_valid: false,
            header_joaat_valid: false,
            account0_dollars: 0.0,
            account1_dollars: 0.0,
            relationship_raw: 0,
            criminal_status_raw: 0,
            criminal_tier_raw: 0,
            status_flags_raw: 0,
            lucia_meter: 0.0,
            jason_meter: 0.0,
            lucia_attrs: String::new(),
            jason_attrs: String::new(),
            health: 100.0,
            secondary_stat: 0.0,
            pos_x: 0.0,
            pos_y: 0.0,
            pos_z: 0.0,
            clock_hour: 12,
            clock_min: 0,
            clock_sec: 0,
            clock_day: 0,
            outfits_total: 0,
            outfits_unlocked: 0,
            unlock_outfits: false,
            max_lucia_jason_attrs: false,
            game_date: String::new(),
            armour: 0.0,
            armour_max: 0.0,
            ammo: Vec::new(),
            consumables: Vec::new(),
            cheats: Vec::new(),
            cheats_found: 0,
            cheats_unlocked: 0,
            cheats_before_story_end: false,
            refill_ammo: false,
            max_consumables: false,
            full_armour: false,
            unlock_cheats: false,
            cheats_early: false,
            status_message: "Select a save slot to decrypt and inspect live stats.".into(),
            error_message: None,
        }
    }
}

/// Scans `<data_root>` for XGameSave containers and backup snapshots.
pub fn scan_saves(data_root: &Path) -> SaveInventory {
    let mut inv = SaveInventory::default();
    if !data_root.is_dir() {
        return inv;
    }

    let title_root = find_title_root(data_root);
    let Some(troot) = title_root else {
        return inv;
    };
    inv.title_root = Some(troot.clone());

    let saves_dir = troot.join("saves");
    if saves_dir.is_dir() {
        inv.active_saves_dir = Some(saves_dir.clone());
        let (slots, profiles) = scan_save_tree(&saves_dir);
        inv.slots = slots;
        inv.profile_containers = profiles;
    }

    if let Ok(entries) = fs::read_dir(&troot) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("saves_backup_") || name.starts_with("backup_") {
                let (bslots, _) = scan_save_tree(&path);
                let (latest_mission, latest_pct) = bslots
                    .first()
                    .map(|s| (s.mission_name.clone(), s.progress_pct))
                    .unwrap_or_else(|| ("Profile / Settings".into(), 0.0));
                inv.backups.push(SaveBackupEntry {
                    name,
                    path,
                    slot_count: bslots.len(),
                    latest_mission,
                    latest_pct,
                });
            }
        }
    }
    inv.backups.sort_by(|a, b| b.name.cmp(&a.name));
    inv
}

fn find_title_root(data_root: &Path) -> Option<PathBuf> {
    let direct = data_root.join("7952987A");
    if direct.is_dir() {
        return Some(direct);
    }
    if data_root.join("saves").is_dir() {
        return Some(data_root.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(data_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join("saves").is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn scan_save_tree(saves_root: &Path) -> (Vec<SaveSlot>, usize) {
    let mut slots = Vec::new();
    let mut profile_containers = 0usize;

    let mut container_dirs = Vec::new();
    collect_container_dirs(saves_root, 0, &mut container_dirs);

    for cdir in container_dirs {
        let Some((ver_num, ver_dir)) = latest_version_dir(&cdir) else {
            continue;
        };
        let manifest_name = read_manifest_container_name(&ver_dir.join("manifest"))
            .unwrap_or_else(|| {
                cdir.file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.split('~').next().unwrap_or(s).to_owned())
                    .unwrap_or_else(|| "Unknown".into())
            });

        let blob0 = ver_dir.join("0");
        if !blob0.is_file() {
            profile_containers += 1;
            continue;
        }
        if let Some(slot) = parse_asav_slot(&blob0, &cdir, &manifest_name, ver_num) {
            slots.push(slot);
        } else {
            profile_containers += 1;
        }
    }

    slots.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| a.slot_id.cmp(&b.slot_id)));
    (slots, profile_containers)
}

fn collect_container_dirs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut has_version = false;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if parse_version_num(&name).is_some() {
            has_version = true;
        } else if !name.ends_with(".new") && !name.ends_with(".del") {
            subdirs.push(p);
        }
    }
    if has_version {
        out.push(dir.to_path_buf());
    } else {
        for sub in subdirs {
            collect_container_dirs(&sub, depth + 1, out);
        }
    }
}

fn parse_version_num(name: &str) -> Option<u64> {
    let rest = name.strip_prefix('v')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok()
}

fn latest_version_dir(container_dir: &Path) -> Option<(u64, PathBuf)> {
    let entries = fs::read_dir(container_dir).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(v) = parse_version_num(&name)
            && best.as_ref().is_none_or(|(bv, _)| v > *bv)
        {
            best = Some((v, p));
        }
    }
    best
}

fn read_manifest_container_name(manifest_path: &Path) -> Option<String> {
    let bytes = fs::read(manifest_path).ok()?;
    if bytes.len() < 4 {
        return None;
    }
    let len = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
    let end = 4usize.checked_add(len)?;
    let slice = bytes.get(4..end)?;
    String::from_utf8(slice.to_vec()).ok()
}

fn parse_asav_slot(
    blob0: &Path,
    container_dir: &Path,
    container_name: &str,
    version_num: u64,
) -> Option<SaveSlot> {
    let meta = fs::metadata(blob0).ok()?;
    if meta.len() < ASAV_HEADER_MIN as u64 {
        return None;
    }
    let bytes = fs::read(blob0).ok()?;
    if bytes.len() < ASAV_HEADER_MIN || &bytes[0..4] != ASAV_MAGIC {
        return None;
    }

    let timestamp = u32::from_le_bytes(bytes[0x20..0x24].try_into().ok()?);
    let mission_name = read_utf16le_z(&bytes[0x28..0x128]);
    let header_slot = read_ascii_z(&bytes[0x128..0x148]);
    let is_autosave = bytes[0x152] != 0;
    let progress_pct = f32::from_le_bytes(bytes[0x158..0x15C].try_into().ok()?);

    let slot_id = if !header_slot.is_empty() {
        header_slot
    } else {
        container_name.to_owned()
    };
    let is_story = slot_id.starts_with("SARC") || container_name.starts_with("SARC");
    if !is_story {
        return None;
    }

    let mission_display = if mission_name.is_empty() {
        format!("Save Slot ({slot_id})")
    } else {
        mission_name
    };

    let payload_head = bytes.get(0x170..0x174).unwrap_or(&[]);
    let is_plaintext = payload_head == b"PSIN"
        || payload_head.starts_with(&[0x78, 0x9C])
        || payload_head.starts_with(&[0x78, 0xDA]);

    Some(SaveSlot {
        slot_id,
        mission_name: mission_display,
        progress_pct: if progress_pct.is_finite() {
            progress_pct.clamp(0.0, 100.0)
        } else {
            0.0
        },
        is_autosave,
        timestamp,
        file_size: meta.len(),
        version_num,
        is_encrypted: !is_plaintext,
        container_dir: container_dir.to_path_buf(),
    })
}

fn read_utf16le_z(slice: &[u8]) -> String {
    let mut units = Vec::with_capacity(slice.len() / 2);
    for pair in slice.chunks_exact(2) {
        let u = u16::from_le_bytes([pair[0], pair[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units).trim().to_owned()
}

fn read_ascii_z(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_owned()
}

/// Creates a full timestamped backup of `<title_root>\saves` into `<title_root>\saves_backup_<ts>`.
pub fn backup_all_saves(inv: &SaveInventory) -> Result<PathBuf, String> {
    let title_root = inv
        .title_root
        .as_ref()
        .ok_or_else(|| "No save data folder detected yet.".to_owned())?;
    let active = inv
        .active_saves_dir
        .as_ref()
        .ok_or_else(|| "No active `saves` directory found.".to_owned())?;
    let stamp = compact_now_stamp();
    let dest = title_root.join(format!("saves_backup_{stamp}"));
    copy_dir_recursive(active, &dest).map_err(|e| format!("Backup failed: {e}"))?;
    Ok(dest)
}

/// Creates a standalone backup snapshot of a single selected save slot container.
pub fn backup_single_slot(inv: &SaveInventory, slot: &SaveSlot) -> Result<PathBuf, String> {
    let title_root = inv
        .title_root
        .as_ref()
        .ok_or_else(|| "No save data folder detected.".to_owned())?;
    let stamp = compact_now_stamp();
    let safe_slot: String = slot
        .slot_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let dest = title_root
        .join("slot_backups")
        .join(format!("{safe_slot}_{stamp}"));
    copy_dir_recursive(&slot.container_dir, &dest).map_err(|e| format!("Slot backup failed: {e}"))?;
    Ok(dest)
}

/// Restores a backup folder over `<title_root>\saves` after automatically taking a safety backup first.
pub fn restore_backup(inv: &SaveInventory, backup: &SaveBackupEntry) -> Result<String, String> {
    let title_root = inv
        .title_root
        .as_ref()
        .ok_or_else(|| "No save data folder detected.".to_owned())?;
    let active = title_root.join("saves");
    let mut safety_note = String::new();
    if active.is_dir() {
        let safety = title_root.join(format!("saves_backup_pre_restore_{}", compact_now_stamp()));
        copy_dir_recursive(&active, &safety)
            .map_err(|e| format!("Safety backup before restore failed: {e}"))?;
        safety_note = format!(
            " (previous saves archived to {})",
            safety.file_name().unwrap_or_default().to_string_lossy()
        );
        fs::remove_dir_all(&active).map_err(|e| format!("Could not clear active saves: {e}"))?;
    }

    copy_dir_recursive(&backup.path, &active).map_err(|e| format!("Restore copy failed: {e}"))?;
    Ok(format!("Restored {}{}", backup.name, safety_note))
}

/// Safely archives a single save slot into `slot_backups/` and removes it from active saves.
pub fn archive_and_delete_slot(inv: &SaveInventory, slot: &SaveSlot) -> Result<PathBuf, String> {
    let archived = backup_single_slot(inv, slot)?;
    fs::remove_dir_all(&slot.container_dir)
        .map_err(|e| format!("Archived to {}, but could not remove active slot: {e}", archived.display()))?;
    Ok(archived)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

fn compact_now_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d, hh, mm, ss) = civil_from_unix(secs);
    format!("{y:04}{m:02}{d:02}_{hh:02}{mm:02}{ss:02}")
}

pub fn format_unix_ts(ts: u32) -> String {
    if ts == 0 {
        return "Unknown time".into();
    }
    let (y, m, d, hh, mm, _) = civil_from_unix(ts as u64);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

/// Howard Hinnant's civil-from-days algorithm (UTC, zero external crate dependencies).
fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = (rem / 3600) as u32;
    let mm = ((rem % 3600) / 60) as u32;
    let ss = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if m <= 2 {
        y += 1;
    }
    (y, m, d, hh, mm, ss)
}

#[cfg(windows)]
const CREATE_NO_WINDOW_SAVES: u32 = 0x0800_0000;

fn run_hidden_command(mut cmd: std::process::Command) -> std::io::Result<std::process::Output> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW_SAVES);
    }
    cmd.output()
}

pub fn slot_blob_paths(slot: &SaveSlot) -> Result<(PathBuf, Option<PathBuf>), String> {
    let (_, vdir) = latest_version_dir(&slot.container_dir)
        .ok_or_else(|| format!("No version directory found in {}", slot.container_dir.display()))?;
    let b0 = vdir.join("0");
    if !b0.is_file() {
        return Err(format!("Missing payload file {}", b0.display()));
    }
    let b1 = vdir.join("1");
    Ok((b0, b1.is_file().then_some(b1)))
}

pub fn parse_inspect_output(stdout: &str, slot: &SaveSlot) -> SaveEditorDraft {
    let mut d = SaveEditorDraft::default();
    d.loaded_for_dir = Some(slot.container_dir.clone());
    d.loading = false;
    for raw in stdout.lines() {
        let Some((k, v)) = raw.trim().split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "mac_valid" => d.mac_valid = v == "true",
            "header_joaat_valid" => d.header_joaat_valid = v == "true",
            "account0_cents" => {
                if let Ok(c) = v.parse::<i64>() {
                    d.account0_dollars = c as f64 / 100.0;
                    d.stats_loaded = true;
                }
            }
            "account1_cents" => {
                if let Ok(c) = v.parse::<i64>() {
                    d.account1_dollars = c as f64 / 100.0;
                }
            }
            "relationship" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.relationship_raw = x;
                }
            }
            "criminal_status" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.criminal_status_raw = x;
                }
            }
            "criminal_tier" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.criminal_tier_raw = x;
                }
            }
            "status_flags" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.status_flags_raw = x;
                }
            }
            "lucia_meter" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.lucia_meter = x;
                }
            }
            "jason_meter" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.jason_meter = x;
                }
            }
            "lucia_attrs" => d.lucia_attrs = v.to_owned(),
            "jason_attrs" => d.jason_attrs = v.to_owned(),
            "health" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.health = x;
                }
            }
            "secondary_stat" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.secondary_stat = x;
                }
            }
            "pos_x" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.pos_x = x;
                }
            }
            "pos_y" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.pos_y = x;
                }
            }
            "pos_z" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.pos_z = x;
                }
            }
            "clock_hour" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.clock_hour = x;
                }
            }
            "clock_min" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.clock_min = x;
                }
            }
            "clock_sec" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.clock_sec = x;
                }
            }
            "clock_day" => {
                if let Ok(x) = v.parse::<i64>() {
                    d.clock_day = x;
                }
            }
            "outfits_total" => {
                if let Ok(x) = v.parse::<usize>() {
                    d.outfits_total = x;
                }
            }
            "outfits_unlocked" => {
                if let Ok(x) = v.parse::<usize>() {
                    d.outfits_unlocked = x;
                    d.unlock_outfits = d.outfits_total > 0 && x >= d.outfits_total;
                }
            }
            "game_date" => d.game_date = v.to_owned(),
            "armour" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.armour = x;
                }
            }
            "armour_max" => {
                if let Ok(x) = v.parse::<f64>() {
                    d.armour_max = x;
                }
            }
            "ammo" => d.ammo.extend(parse_carried(v)),
            "consumable" => d.consumables.extend(parse_carried(v)),
            "cheats_found" => {
                if let Ok(x) = v.parse::<usize>() {
                    d.cheats_found = x;
                }
            }
            "cheats_unlocked" => {
                if let Ok(x) = v.parse::<usize>() {
                    d.cheats_unlocked = x;
                }
            }
            "cheats_before_story_end" => d.cheats_before_story_end = v == "true",
            "cheat" => d.cheats.extend(parse_cheat(v)),
            _ => {}
        }
    }
    if d.stats_loaded {
        d.status_message = format!(
            "Decrypted {} · MAC {} · JOAAT {}",
            slot.slot_id,
            if d.mac_valid { "OK" } else { "WARN" },
            if d.header_joaat_valid { "OK" } else { "WARN" },
        );
    } else {
        d.error_message = Some("Save payload decrypted but JSAV stats keys were not found.".into());
    }
    d
}

pub fn inspect_save_slot(
    runtime_exe: &Path,
    game_exe: &Path,
    slot: &SaveSlot,
) -> Result<SaveEditorDraft, String> {
    if !runtime_exe.is_file() {
        return Err(format!("Missing runtime binary: {}", runtime_exe.display()));
    }
    if !game_exe.is_file() {
        return Err(format!("Missing title executable: {}", game_exe.display()));
    }
    let (blob0, _) = slot_blob_paths(slot)?;
    let mut cmd = std::process::Command::new(runtime_exe);
    if let Some(dir) = runtime_exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
        cmd.current_dir(dir);
    }
    cmd.args(["save-tool", "inspect-stats", "--exe"])
        .arg(game_exe)
        .arg("--input")
        .arg(&blob0);
    let out = run_hidden_command(cmd).map_err(|e| format!("Failed to invoke save-tool: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!(
            "save-tool inspect-stats failed: {}",
            stderr.trim().lines().last().unwrap_or("unknown error")
        ));
    }
    Ok(parse_inspect_output(&stdout, slot))
}

pub fn max_attr_list(csv: &str) -> Option<String> {
    let mut vals: Vec<i64> = csv
        .split(',')
        .filter_map(|t| t.trim().parse::<i64>().ok())
        .collect();
    if vals.is_empty() {
        return None;
    }
    for v in &mut vals {
        if *v >= 0 && *v < 100 {
            *v = 100;
        }
    }
    Some(
        vals.into_iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(","),
    )
}

pub fn apply_save_stats(
    runtime_exe: &Path,
    game_exe: &Path,
    inv: &SaveInventory,
    slot: &SaveSlot,
    draft: &SaveEditorDraft,
) -> Result<SaveEditorDraft, String> {
    if !runtime_exe.is_file() {
        return Err(format!("Missing runtime binary: {}", runtime_exe.display()));
    }
    if !game_exe.is_file() {
        return Err(format!("Missing title executable: {}", game_exe.display()));
    }
    let _backup_path = backup_single_slot(inv, slot)?;
    let (old_ver, old_vdir) = latest_version_dir(&slot.container_dir)
        .ok_or_else(|| format!("No version directory found in {}", slot.container_dir.display()))?;
    let next_ver = old_ver.saturating_add(1);
    let staging_vdir = slot.container_dir.join(format!("v{next_ver}.new"));
    let final_vdir = slot.container_dir.join(format!("v{next_ver}"));
    let _ = fs::remove_dir_all(&staging_vdir);
    copy_dir_recursive(&old_vdir, &staging_vdir)
        .map_err(|e| format!("Could not stage v{next_ver}: {e}"))?;

    let blob0 = staging_vdir.join("0");
    if !blob0.is_file() {
        let _ = fs::remove_dir_all(&staging_vdir);
        return Err(format!("Missing payload file {}", blob0.display()));
    }
    let b1_candidate = staging_vdir.join("1");
    let blob1 = b1_candidate.is_file().then_some(b1_candidate);

    let a0_cents = (draft.account0_dollars.max(0.0) * 100.0).round() as i64;
    let a1_cents = (draft.account1_dollars.max(0.0) * 100.0).round() as i64;

    let mut cmd = std::process::Command::new(runtime_exe);
    if let Some(dir) = runtime_exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
        cmd.current_dir(dir);
    }
    cmd.args(["save-tool", "apply-stats", "--exe"])
        .arg(game_exe)
        .arg("--input")
        .arg(&blob0)
        .arg("--output")
        .arg(&blob0);
    if let Some(ref b1) = blob1 {
        cmd.arg("--blob1").arg(b1);
    }
    cmd.args(["--account0-cents", &a0_cents.to_string()]);
    cmd.args(["--account1-cents", &a1_cents.to_string()]);
    cmd.args(["--relationship", &draft.relationship_raw.to_string()]);
    cmd.args(["--criminal-status", &draft.criminal_status_raw.to_string()]);
    cmd.args(["--criminal-tier", &draft.criminal_tier_raw.to_string()]);
    cmd.args(["--status-flags", &draft.status_flags_raw.to_string()]);
    cmd.args(["--lucia-meter", &format!("{:.6}", draft.lucia_meter)]);
    cmd.args(["--jason-meter", &format!("{:.6}", draft.jason_meter)]);
    // fHealth: the game writes up to 250.
    cmd.args(["--health", &format!("{:.6}", draft.health.clamp(1.0, 250.0))]);
    cmd.args(["--clock-hour", &draft.clock_hour.clamp(0, 23).to_string()]);
    cmd.args(["--clock-min", &draft.clock_min.clamp(0, 59).to_string()]);
    cmd.args(["--clock-day", &draft.clock_day.to_string()]);
    cmd.args([
        "--unlock-outfits",
        if draft.unlock_outfits { "true" } else { "false" },
    ]);

    for (on, flag) in [
        (draft.refill_ammo, "--refill-ammo"),
        (draft.max_consumables, "--max-consumables"),
        (draft.full_armour, "--full-armour"),
        (draft.unlock_cheats, "--unlock-cheats"),
        (draft.cheats_early, "--cheats-before-story-end"),
    ] {
        if on {
            cmd.arg(flag);
        }
    }

    let l_attrs = if draft.max_lucia_jason_attrs {
        max_attr_list(&draft.lucia_attrs)
    } else if !draft.lucia_attrs.trim().is_empty() {
        Some(draft.lucia_attrs.trim().to_owned())
    } else {
        None
    };
    if let Some(ref la) = l_attrs {
        cmd.args(["--lucia-attrs", la]);
    }
    let j_attrs = if draft.max_lucia_jason_attrs {
        max_attr_list(&draft.jason_attrs)
    } else if !draft.jason_attrs.trim().is_empty() {
        Some(draft.jason_attrs.trim().to_owned())
    } else {
        None
    };
    if let Some(ref ja) = j_attrs {
        cmd.args(["--jason-attrs", ja]);
    }

    let out = run_hidden_command(cmd).map_err(|e| {
        let _ = fs::remove_dir_all(&staging_vdir);
        format!("Failed to invoke save-tool apply-stats: {e}")
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let _ = fs::remove_dir_all(&staging_vdir);
        return Err(format!(
            "save-tool apply-stats failed: {}",
            stderr.trim().lines().last().unwrap_or("unknown error")
        ));
    }

    let mut vcmd = std::process::Command::new(runtime_exe);
    if let Some(dir) = runtime_exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
        vcmd.current_dir(dir);
    }
    vcmd.args(["save-tool", "verify", "--exe"])
        .arg(game_exe)
        .arg("--input")
        .arg(&blob0);
    let vout = run_hidden_command(vcmd).map_err(|e| {
        let _ = fs::remove_dir_all(&staging_vdir);
        format!("Failed to verify staged save: {e}")
    })?;
    if !vout.status.success() {
        let stderr = String::from_utf8_lossy(&vout.stderr);
        let _ = fs::remove_dir_all(&staging_vdir);
        return Err(format!(
            "Save verification failed (aborted commit cleanly): {}",
            stderr.trim().lines().last().unwrap_or("unknown error")
        ));
    }

    if final_vdir.exists() {
        let _ = fs::remove_dir_all(&final_vdir);
    }
    fs::rename(&staging_vdir, &final_vdir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging_vdir);
        format!("Failed to commit v{next_ver}: {e}")
    })?;
    if old_vdir != final_vdir {
        let _ = fs::remove_dir_all(&old_vdir);
    }

    inspect_save_slot(runtime_exe, game_exe, slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_output_reads_the_new_fields() {
        let slot = SaveSlot {
            slot_id: "SARC1".into(),
            mission_name: "Test".into(),
            progress_pct: 0.0,
            is_autosave: false,
            timestamp: 0,
            file_size: 0,
            version_num: 1,
            is_encrypted: true,
            container_dir: PathBuf::from("slot"),
        };
        let out = "account0_cents=100\nhealth=180.000000\ngame_date=2026-01-02\narmour=10.000000\narmour_max=50.000000\nammo=Lucia|Pistol ammo|40|100\nconsumable=Jason|Zombix|2|5\ncheats_found=62\ncheats_unlocked=3\ncheats_before_story_end=true\ncheat=$250,000|URDLULDR|on\ncheat=Drunk|ULRUULRULR|off\n";
        let d = parse_inspect_output(out, &slot);
        assert!(d.stats_loaded);
        assert!((d.health - 180.0).abs() < 1e-9);
        assert_eq!(d.game_date, "2026-01-02");
        assert!((d.armour_max - 50.0).abs() < 1e-9);
        assert_eq!(d.ammo, vec![CarriedItem { who: "Lucia".into(), label: "Pistol ammo".into(), qty: 40, most: 100 }]);
        assert_eq!(d.consumables[0].most, 5);
        assert_eq!((d.cheats_found, d.cheats_unlocked, d.cheats_before_story_end), (62, 3, true));
        assert_eq!(d.cheats.len(), 2);
        assert_eq!(d.cheats[0].name, "$250,000");
        assert_eq!(d.cheats[1].state, "off");
        assert!(!d.refill_ammo && !d.unlock_cheats);
    }
}
