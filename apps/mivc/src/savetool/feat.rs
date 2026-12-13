//! Save Editor edits ported from Save Garage.
//!
//! Based on Save Garage by NotHGM (https://github.com/NotHGM/save-garage)
//!
//! This is a modified version made for MiamiVice, not the official Save
//! Garage, and NotHGM does not make, check or support it. Save Garage is under
//! the GNU GPL v3 with the additional terms in its NOTICE, kept in
//! `docs/notices/save-garage-NOTICE.txt`. Ported from Save Garage 1.56.0
//! (1ce831ed): time of day, health and armour (`engine/world.py`), ammo full
//! loads (`engine/savedit.py`, `engine/ammo.py`), consumable limits
//! (`engine/consumables.py`) and the cheat unlock lists
//! (`engine/challenges.py`). The cheat table (`engine/cheatdata.py`) is from
//! EizoVoid's GTA-VI-61-CheatCodes-Unlocker (GPL-3.0); Super Jump's id is
//! Save Garage's.
//!
//! Every edit replaces the bytes of one value. The rest of each section stays
//! as the game wrote it (floats as `%.6f`), and an edited section must still
//! parse as JSON before anything is written.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};

use super::{JsavDoc, fogdata};

/// The game's joaat (Jenkins one-at-a-time hash) of `name`, as given.
pub(super) fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for &c in name.as_bytes() {
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

// ---------------------------------------------------------------- JSON spans

fn ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// Index just past the string that starts at `b[i]`.
fn string_end(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

/// Index just past the JSON value that starts at `i` (whitespace allowed).
fn value_end(b: &[u8], i: usize) -> Option<usize> {
    let i = ws(b, i);
    match *b.get(i)? {
        b'"' => string_end(b, i),
        b'{' | b'[' => container(b, i).map(|(_, e)| e),
        _ => {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'-' | b'+' | b'.')) {
                j += 1;
            }
            (j > i).then_some(j)
        }
    }
}

/// An object member (`Some(key)`) or array element (`None`) and its value span.
type Member<'a> = (Option<&'a str>, usize, usize);

/// The members of the object or array at `i`, and the index just past it.
fn container(b: &[u8], i: usize) -> Option<(Vec<Member<'_>>, usize)> {
    let i = ws(b, i);
    let open = *b.get(i)?;
    let close = match open {
        b'{' => b'}',
        b'[' => b']',
        _ => return None,
    };
    let mut out = Vec::new();
    let mut j = ws(b, i + 1);
    if b.get(j) == Some(&close) {
        return Some((out, j + 1));
    }
    loop {
        let key = if open == b'{' {
            let ke = string_end(b, j)?;
            let key = std::str::from_utf8(&b[j + 1..ke - 1]).ok()?;
            j = ws(b, ke);
            if b.get(j) != Some(&b':') {
                return None;
            }
            j += 1;
            Some(key)
        } else {
            None
        };
        let vs = ws(b, j);
        let ve = value_end(b, vs)?;
        out.push((key, vs, ve));
        j = ws(b, ve);
        match *b.get(j)? {
            b',' => j = ws(b, j + 1),
            c if c == close => return Some((out, j + 1)),
            _ => return None,
        }
    }
}

fn check(b: &[u8], i: usize, depth: usize) -> bool {
    let i = ws(b, i);
    match b.get(i) {
        Some(b'{' | b'[') => {
            depth < 512
                && container(b, i).is_some_and(|(m, _)| m.iter().all(|(_, s, _)| check(b, *s, depth + 1)))
        }
        Some(b'"') => string_end(b, i).is_some(),
        Some(_) => value_end(b, i)
            .and_then(|e| std::str::from_utf8(&b[i..e]).ok())
            .is_some_and(|t| matches!(t, "true" | "false" | "null") || t.parse::<f64>().is_ok()),
        None => false,
    }
}

fn is_json(b: &[u8]) -> bool {
    check(b, 0, 0) && value_end(b, 0).is_some_and(|e| b[e..].iter().all(u8::is_ascii_whitespace))
}

fn key(h: u32) -> String {
    format!("$0x{h:08x}")
}

/// `[CodeSaveBlocks, <section>, rest...]`.
fn path(sec: u32, rest: &[&str]) -> Vec<String> {
    let mut p = vec![CODE.to_owned(), key(sec)];
    p.extend(rest.iter().map(|r| (*r).to_owned()));
    p
}

/// Span of member `name` of the object at `obj`.
fn member(b: &[u8], obj: usize, name: &str) -> Option<(usize, usize)> {
    let (members, _) = container(b, obj)?;
    members.into_iter().find(|(k, _, _)| *k == Some(name)).map(|(_, s, e)| (s, e))
}

/// Span of the value at `path` from the document root.
fn find(b: &[u8], path: &[String]) -> Option<(usize, usize)> {
    let mut s = ws(b, 0);
    let mut e = value_end(b, s)?;
    for step in path {
        (s, e) = member(b, s, step)?;
    }
    Some((s, e))
}

fn text(b: &[u8], span: (usize, usize)) -> Option<&str> {
    std::str::from_utf8(b.get(span.0..span.1)?).ok().map(str::trim)
}

fn num(b: &[u8], span: (usize, usize)) -> Option<f64> {
    text(b, span)?.parse().ok()
}

fn int(b: &[u8], span: (usize, usize)) -> Option<i64> {
    text(b, span)?.parse().ok()
}

fn get_i(b: &[u8], p: &[String]) -> Option<i64> {
    int(b, find(b, p)?)
}

/// Element spans of a typed array `{"$content": ..., "$data": [...]}` (none without `$data`).
fn typed_elems(b: &[u8], obj: usize) -> Option<Vec<(usize, usize)>> {
    match member(b, obj, "$data") {
        None => container(b, obj).map(|_| Vec::new()),
        Some((s, _)) => {
            if b.get(s) != Some(&b'[') {
                return None;
            }
            let (els, _) = container(b, s)?;
            Some(els.into_iter().map(|(_, a, z)| (a, z)).collect())
        }
    }
}

type Edit = (usize, usize, String);

/// `s` with each span replaced; the result must still be JSON.
fn splice(s: &str, mut edits: Vec<Edit>) -> Result<String> {
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = s.to_owned();
    let mut last = usize::MAX;
    for (a, z, v) in edits {
        if z > last {
            bail!("overlapping save edits; nothing written");
        }
        out.replace_range(a..z, &v);
        last = a;
    }
    if !is_json(out.as_bytes()) {
        bail!("an edited save section is no longer valid JSON; nothing written");
    }
    Ok(out)
}

fn section(doc: &JsavDoc, sec: u32) -> Option<(usize, String)> {
    let i = doc.find_by_hash(sec)?;
    doc.chunk_str(i).ok().map(|s| (i, s))
}

fn rewrite(doc: &mut JsavDoc, i: usize, s: &str, edits: Vec<Edit>) -> Result<()> {
    if edits.is_empty() {
        return Ok(());
    }
    let new = splice(s, edits)?;
    doc.replace_chunk(i, &new)
}

// ---------------------------------------------------------------- sections and keys

const CODE: &str = "$0x7a47cb05";
const SCRIPT: &str = "$0x24d043f2";
const SIMPLE: u32 = 0x765f_b4e3;
const PERSIST: u32 = 0x5399_d3f4;
const SPAWN: u32 = 0xec2a_7ce9;
const PED: u32 = 0xe528_fe31;
const LOOKS: u32 = 0x9653_b39d;
const INVENTORY: u32 = 0xd3f5_9a5e;

const K_HOUR: &str = "$0xc8893d05";
const K_MINUTE: &str = "$0xfb8c5018";
const K_SECOND: &str = "$0xae65d6cb";
const K_DAY: &str = "$0xdbcb068b";
const K_MONTH: &str = "$0xbb64a995";
const K_YEAR: &str = "$0x9ebbbabf";

const PED_POS: &str = "$0x0c928991";
const SPAWN_BLOCK: &str = "$0x45a134ec";
const SPAWN_DATA: &str = "$0xdee94c27";
const K_LAST_POS: &str = "$0x2118c848";

const FOG_SEC: u32 = 0x6ac5_93ca;
const FOG_VERSION_KEY: &str = "$0x3521b964";
const FOG_LIST_KEY: &str = "$0x31bfd061";
const FOG_ID_KEY: &str = "$0xbf2c8a79";
const FOG_TYPE_KEY: &str = "$0x9e96c714";
const FOG_TOTAL: usize = 889;

const K_VEHICLES: &str = "$0x6ebbccb1";

const SEC_UNLOCK: u32 = 0x6df5_d2cf;
const TRACKER_SET_ID: u32 = 0x7411_3c00;
const TRACKER_OR_ID: u32 = 0x1430_11d4;
const SEC_AO: u32 = 0x8657_2177;
const AO_LIST: &str = "$0xf0bdb803";
const AO_ID: &str = "$0xe30a73b2";
const AO_KEY: &str = "0x7915dfdf";
const AO_VAL: &str = "$0x4b621302";
const AO_BIT: i64 = 0x40;
const SEC_SCP: u32 = 0xc5c8_9169;
const SCP_LIST: &str = "$0x7e28a2a9";
const SCP_ID: &str = "$0x6098a50e";
const SCP_VAL: &str = "$0xf4e53011";
const SCP_BOOLS: [&str; 2] = ["0x1b81b212", "0x247feca8"];

/// fHealth, the health the game uses; fMaxHealth (`$0x4802abf7`) stays as written.
const HEALTH: &str = "$0x0834e1d0";
/// The game writes health up to 250 while fMaxHealth stays 100.
const HEALTH_MAX: f64 = 250.0;

const OUTFITS: &str = "$0x32fe6867";
const ARMOUR_PARTS: &str = "$0x5e8a4ee1";
const ARMOUR: &str = "$0x45b925e3";
const MAX_ARMOUR: &str = "$0x9f8e2fa0";

const INVENTORIES: &str = "$0x789bdd41";
const K_MAIN: &str = "$0xfc8f2620";
const K_ITEM: &str = "$0xbe8e255c";
const K_SLOT: &str = "$0x12ae4287";
const K_QTY: &str = "$0xe3fead7a";
const WHO: [&str; 2] = ["Lucia", "Jason"];

const K_UNLOCK_IDS: &str = "$0xc17a88eb";
const K_UNLOCK_STATES: &str = "$0xd681b464";
/// The story unlock marker: its bit 2 lets cheats be used before the story ends.
const STORY_MARKER: u32 = 0xca39_875f;
/// The state bit of an unlocked cheat.
const UNLOCKED: i64 = 2;

/// Ammo items with known full loads: the game cuts more back to these when it loads.
const AMMO: [(&str, &str, i64); 10] = [
    ("ammo_pistol", "Pistol ammo", 100),
    ("ammo_revolver", "Revolver ammo", 100),
    ("ammo_smg", "SMG ammo", 300),
    ("ammo_rifle", "Assault rifle ammo", 300),
    ("ammo_shotgun", "Shotgun ammo", 100),
    ("ammo_sniper", "Sniper rifle ammo", 80),
    ("ammo_marksman", "Tactical rifle ammo", 120),
    ("ammo_mg", "Machine gun ammo", 200),
    ("ammo_minigun", "Minigun ammo", 300),
    ("ammo_sporting", "Small game rifle ammo", 200),
];

/// Pocket consumables and the most a character carries of each.
const CONSUMABLES: [(&str, &str, i64); 8] = [
    ("consumable_pocket_bullshark_001", "Adrenaline", 3),
    ("consumable_pocket_pills_001", "Zombix", 5),
    ("consumable_pocket_cigarettes_001", "Cigarettes", 40),
    ("consumable_pocket_cigars_001", "Macizo cigars", 3),
    ("consumable_pocket_vape_001", "Driip vape", 2),
    ("consumable_pocket_weed_420", "Joint", 1),
    ("consumable_pocket_manifestick_001", "Vitality Manifestick", 5),
    ("consumable_pocket_manifestick_002", "Pure Manifestick", 5),
];

type CountTable = [(&'static str, &'static str, i64)];
const KINDS: [(&str, &CountTable, &str); 2] =
    [("ammo", &AMMO, "slotid_ammo"), ("consumable", &CONSUMABLES, "slotid_pocket")];

/// The 62 story-mode cheats: name, id in the unlock lists, D-pad sequence
/// (U/D/L/R). In the game: press up for the phone, hold L1 + R1, press the sequence.
const CHEATS: [(&str, u32, &str); 62] = [
    ("$250,000", 0x7f28_7fc1, "URDLULDR"),
    ("Drunk", 0x1dbf_68a3, "ULRUULRULR"),
    ("Raise Heat Level", 0x008e_d056, "LDRDUDU"),
    ("Raise Wanted Level", 0xb4d6_e48e, "LDRDURU"),
    ("Super Jump", 0x5469_bc9c, "DUUDUDUDUU"),
    ("Unlimited Focus", 0xc8eb_d173, "DUUDUDUDUR"),
    ("No Fall Damage", 0x1912_9ec4, "DUUUUUUUD"),
    ("Parachute", 0x469e_81ec, "RULURULUR"),
    ("Body Armor", 0xaa46_33e9, "DULUUUUUDD"),
    ("Repair Vehicle", 0xd0a2_2d4c, "RDDRDRRD"),
    ("Unlimited Nitrous", 0xfde0_f9ee, "RDDRDRRL"),
    ("Max Ammo", 0x9dee_5781, "DURDLLUUDL"),
    ("Infinite Ammo", 0x3adb_11e6, "DURDLLUDDD"),
    ("No Reload", 0x813b_b5b8, "DURDLLUDDU"),
    ("All Explosive Weapons", 0x6f32_6b08, "RULURULUL"),
    ("Incendiary Ammo", 0x65f5_5e03, "DURDLDURDD"),
    ("Exploding Bottles", 0x9281_7186, "DULLRDDUL"),
    ("Explosive Shotgun", 0x6495_7d65, "DURDLDURDL"),
    ("Hauners H-AT", 0xf57f_51bf, "RULURULUU"),
    ("Attack Force", 0x6c8e_9cd4, "DULLRDDUD"),
    ("Exploding Balls", 0x56bb_6e7c, "DULLRDDUR"),
    ("Vehicle Force", 0x1e05_27b4, "DULLRDLUD"),
    ("Interstate Ambulance", 0x8d02_6b8a, "LURDLRRR"),
    ("Airboat 09", 0x139e_9b12, "LURDLDUR"),
    ("Bravado Banshee", 0xb92c_5887, "LURDLRUL"),
    ("Tuff BMX", 0xf062_3e2a, "LURDLLUR"),
    ("Maibatsu Boomazoom", 0x2891_bfcc, "LURDLLUL"),
    ("Nagasaki Carbon RS", 0xafbb_1143, "LURDLLUU"),
    ("'65 Vapid Dominator", 0x17f8_9863, "LURDLRLR"),
    ("Progen Emerus", 0xd6b4_0416, "LURDLRUR"),
    ("Inflatable Flamingo", 0x298f_1645, "LURDLDUD"),
    ("MTL Pumper", 0x04d3_70a8, "LURDLRRU"),
    ("Vapid Stanier G2 Taxi", 0x2429_a411, "LURDLRRL"),
    ("Hauners P-996 LAZER", 0x9cd9_ebef, "LURDLUUD"),
    ("HVY Bulldozer", 0x474d_b6d9, "LURDLRRD"),
    ("Lapwing Mallard", 0x2640_4ec9, "LURDLUUU"),
    ("Brimstone Golfer", 0xe13d_e1d8, "LURDLRUD"),
    ("Hauners Rhino Tank", 0x6a5d_e5c5, "LURDLRLU"),
    ("Maibatsu Sanchez", 0xa7ad_0fda, "LURDLLRU"),
    ("Nagasaki Sea Sparrow", 0xc6d9_590b, "LURDLUUR"),
    ("Speeder 700 GT", 0xbb1b_89c4, "LURDLDUU"),
    ("Truffade Thrax", 0x0e0a_c767, "LURDLRUU"),
    ("Western Zombie Bobber", 0x2f1e_4968, "LURDLLUD"),
    ("Move Time Forward", 0xe117_791c, "DRUDRUU"),
    ("Pause Time of Day", 0xd599_8d92, "DRUDRUL"),
    ("Cycle Weather", 0x9b19_4b6f, "DRUDRUR"),
    ("Golden Hour", 0xd321_71b5, "DDURRULLUU"),
    ("Powdered Sugar", 0xa43f_93f2, "DDURRULLUR"),
    ("Pinhole", 0xb5fe_376f, "DDURRULLUD"),
    ("Neon Jungle", 0x7ec5_c8ff, "DDURRULLUL"),
    ("Yesteryear", 0x9067_6c42, "DDURRULLRU"),
    ("Cataclysm", 0x5b08_0184, "DDURRULLRR"),
    ("Videotape", 0x6cd2_a519, "DDURRULLRD"),
    ("Dark Mirror", 0x8053_cbf3, "DDURRULLRL"),
    ("Migraine", 0x91e9_6f1e, "DDURRULLDU"),
    ("Dollhouse", 0x5b9e_0288, "DDURRULLDR"),
    ("Bubblegum", 0xbb75_eddf, "DDURRULLDD"),
    ("Fast Forward", 0xa8d0_4890, "DDURRULLDL"),
    ("Fisheye", 0xbb7e_eded, "DDURRULLLU"),
    ("Faded Glory", 0x853f_816f, "DDURRULLLR"),
    ("Pixel Art", 0x9801_26f2, "DDURRULLLD"),
    ("Hellscape", 0xf1bb_da66, "DDURRULLLL"),
];

/// Days from 1970-01-01 to the given date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------------------------------------------------------------- time and health

fn clock_edits(b: &[u8], sec: u32, h: i64, m: i64, s: i64) -> Vec<Edit> {
    [(K_HOUR, h), (K_MINUTE, m), (K_SECOND, s)]
        .iter()
        .filter_map(|(k, v)| find(b, &path(sec, &[k])).map(|sp| (sp.0, sp.1, v.to_string())))
        .collect()
}

/// Sets the time of day in the clock, its Persistence copy and ScriptInitialSpawn's
/// LastTimeOfDay, which the game keeps equal. The date stays, so timers stay where they are.
pub(super) fn set_time(doc: &mut JsavDoc, hour: Option<i64>, minute: Option<i64>) -> Result<Option<String>> {
    let (i, t) = section(doc, SIMPLE).context("clock section 0x765fb4e3 not found")?;
    let b = t.as_bytes();
    let cur = |k: &str| get_i(b, &path(SIMPLE, &[k]));
    let oh = cur(K_HOUR).context("clock hour not found")?;
    let om = cur(K_MINUTE).context("clock minute not found")?;
    let (h, m) = (hour.unwrap_or(oh), minute.unwrap_or(om));
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) {
        bail!("time of day {h}:{m} is not a valid time");
    }
    if (h, m) == (oh, om) {
        return Ok(None);
    }
    let year = cur(K_YEAR).context("clock year not found")?;
    let month = cur(K_MONTH).context("clock month not found")?;
    let day = cur(K_DAY).context("clock day not found")?;
    let edits = clock_edits(b, SIMPLE, h, m, 0);
    rewrite(doc, i, &t, edits)?;
    if let Some((i, t)) = section(doc, PERSIST) {
        let edits = clock_edits(t.as_bytes(), PERSIST, h, m, 0);
        rewrite(doc, i, &t, edits)?;
    }
    let spawn = vec![SCRIPT.to_owned(), key(SPAWN), "$0x45a134ec".into(), "$0xdee94c27".into(), "$0x98775f68".into()];
    if let Some((i, t)) = section(doc, SPAWN)
        && let Some(sp) = find(t.as_bytes(), &spawn)
    {
        // The save counts months from 0.
        let epoch = days_from_civil(year, month + 1, day) * 86_400 + h * 3600 + m * 60;
        rewrite(doc, i, &t, vec![(sp.0, sp.1, epoch.to_string())])?;
    }
    Ok(Some(format!("time of day {oh:02}:{om:02} -> {h:02}:{m:02}")))
}

/// Sets fHealth (1 to 250).
pub(super) fn set_health(doc: &mut JsavDoc, v: f64) -> Result<Option<String>> {
    if !(1.0..=HEALTH_MAX).contains(&v) {
        bail!("health must be 1 to 250 (got {v})");
    }
    let (i, t) = section(doc, PED).context("player section 0xe528fe31 not found")?;
    let sp = find(t.as_bytes(), &path(PED, &[HEALTH])).context("player health (fHealth) not found")?;
    let old = num(t.as_bytes(), sp).unwrap_or(0.0);
    if (old - v).abs() < 1e-4 {
        return Ok(None);
    }
    rewrite(doc, i, &t, vec![(sp.0, sp.1, format!("{v:.6}"))])?;
    Ok(Some(format!("health {old:.1} -> {v:.1}")))
}

// ---------------------------------------------------------------- armour and inventory

/// (fArmour span, fArmour, fMaxArmour) of each armour part of both characters' saved outfits.
fn armour_parts(b: &[u8]) -> Vec<((usize, usize), f64, f64)> {
    let mut out = Vec::new();
    let Some(outfits) = find(b, &path(LOOKS, &[OUTFITS])) else { return out };
    let Some((chars, _)) = container(b, outfits.0) else { return out };
    for (_, cs, _) in chars {
        let Some(parts) = member(b, cs, ARMOUR_PARTS) else { continue };
        let Some((ps, _)) = container(b, parts.0) else { continue };
        for (_, p, _) in ps {
            if let (Some(a), Some(mx)) = (member(b, p, ARMOUR), member(b, p, MAX_ARMOUR))
                && let (Some(av), Some(mv)) = (num(b, a), num(b, mx))
            {
                out.push((a, av, mv));
            }
        }
    }
    out
}

/// One main-list row of a character's inventory (0 Lucia, 1 Jason).
struct Row {
    who: usize,
    item: u32,
    slot: u32,
    qty: i64,
    qty_span: (usize, usize),
}

fn inventory_rows(b: &[u8]) -> Vec<Row> {
    let mut out = Vec::new();
    let Some(invs) = find(b, &path(INVENTORY, &[INVENTORIES])) else { return out };
    let Some((list, _)) = container(b, invs.0) else { return out };
    for (who, (_, s, _)) in list.into_iter().take(2).enumerate() {
        let Some(main) = member(b, s, K_MAIN) else { continue };
        let col = |k: &str| member(b, main.0, k).and_then(|m| typed_elems(b, m.0));
        let (Some(items), Some(slots), Some(qtys)) = (col(K_ITEM), col(K_SLOT), col(K_QTY)) else { continue };
        if items.len() != slots.len() || items.len() != qtys.len() {
            continue;
        }
        for ((it, sl), q) in items.iter().zip(&slots).zip(&qtys) {
            if let (Some(item), Some(slot), Some(qty)) = (int(b, *it), int(b, *sl), int(b, *q)) {
                out.push(Row { who, item: item as u32, slot: slot as u32, qty, qty_span: *q });
            }
        }
    }
    out
}

/// The rows at `slot` holding an item of `table`, with its label and limit.
fn carried<'r>(rows: &'r [Row], table: &CountTable, slot: &str) -> Vec<(&'r Row, &'static str, i64)> {
    let slot = joaat(slot);
    let by: HashMap<u32, (&'static str, i64)> = table.iter().map(|(n, l, m)| (joaat(n), (*l, *m))).collect();
    rows.iter()
        .filter(|r| r.slot == slot)
        .filter_map(|r| by.get(&r.item).map(|(l, m)| (r, *l, *m)))
        .collect()
}

// ---------------------------------------------------------------- cheats

struct UnlockList {
    entry: usize,
    text: String,
    ids: Vec<u32>,
    states: Vec<(i64, (usize, usize))>,
}

type UnlockData = (Vec<u32>, Vec<(i64, (usize, usize))>);

fn read_unlock_list(t: &str, sec: u32) -> Option<UnlockData> {
    let b = t.as_bytes();
    let obj = find(b, &path(sec, &[]))?;
    let ids = typed_elems(b, member(b, obj.0, K_UNLOCK_IDS)?.0)?;
    let sts = typed_elems(b, member(b, obj.0, K_UNLOCK_STATES)?.0)?;
    if ids.len() != sts.len() {
        return None;
    }
    let ids = ids.into_iter().map(|s| int(b, s).map(|v| v as u32)).collect::<Option<Vec<_>>>()?;
    let sts = sts
        .into_iter()
        .map(|s| int(b, s).filter(|v| (0..=255).contains(v)).map(|v| (v, s)))
        .collect::<Option<Vec<_>>>()?;
    Some((ids, sts))
}

/// The sections holding an unlock list (UnlockItemHashArray and UnlockItemPackedDataArray).
fn unlock_lists(doc: &JsavDoc) -> Vec<UnlockList> {
    let mut out = Vec::new();
    for (n, e) in doc.entries.iter().enumerate() {
        let Ok(text) = doc.chunk_str(n) else { continue };
        if !text.contains("\"$0xc17a88eb\"") || !text.contains("\"$0xd681b464\"") {
            continue;
        }
        if let Some((ids, states)) = read_unlock_list(&text, e.hash) {
            out.push(UnlockList { entry: n, text, ids, states });
        }
    }
    out
}

fn cheat_states(doc: &JsavDoc) -> HashMap<u32, i64> {
    let mut m = HashMap::new();
    for l in unlock_lists(doc) {
        for (id, (st, _)) in l.ids.iter().zip(&l.states) {
            m.entry(*id).or_insert(*st);
        }
    }
    m
}

/// Sets bit 2 of each cheat's unlock state (`all`) and of the story marker (`early`).
fn apply_cheats(doc: &mut JsavDoc, all: bool, early: bool) -> Result<Vec<String>> {
    let want: HashSet<u32> = CHEATS.iter().map(|c| c.1).collect();
    let (mut cheats, mut marker) = (0usize, false);
    for l in unlock_lists(doc) {
        let mut edits = Vec::new();
        for (id, (st, sp)) in l.ids.iter().zip(&l.states) {
            let is_marker = *id == STORY_MARKER;
            if st & UNLOCKED != 0 || !((all && want.contains(id)) || (early && is_marker)) {
                continue;
            }
            edits.push((sp.0, sp.1, (st | UNLOCKED).to_string()));
            if is_marker {
                marker = true;
            } else {
                cheats += 1;
            }
        }
        rewrite(doc, l.entry, &l.text, edits)?;
    }
    let mut log = Vec::new();
    if cheats > 0 {
        log.push(format!("{cheats} cheats unlocked"));
    }
    if marker {
        log.push("cheats usable before the story ends".to_owned());
    }
    Ok(log)
}

// --- Save Garage Ports: Teleport, Map Reveal, Vehicles, Tracker Unlock ---

/// Sets player spawn coordinates in both `PlayerPed` (`0xe528fe31`) and `ScriptInitialSpawn` (`0xec2a7ce9`).
pub(super) fn set_teleport(doc: &mut JsavDoc, x: f64, y: f64, z: f64) -> Result<Option<String>> {
    if !(x.is_finite() && y.is_finite() && z.is_finite())
        || !(-15000.0..=15000.0).contains(&x)
        || !(-15000.0..=15000.0).contains(&y)
        || !(-200.0..=2500.0).contains(&z)
    {
        bail!("teleport coordinates out of bounds ({x}, {y}, {z})");
    }
    let mut moved = 0usize;
    let vals = [format!("{x:.6}"), format!("{y:.6}"), format!("{z:.6}")];
    let axes = ["$x", "$y", "$z"];

    if let Some((i, t)) = section(doc, PED) {
        let mut edits = Vec::new();
        for (ax, val) in axes.iter().zip(&vals) {
            if let Some(sp) = find(t.as_bytes(), &path(PED, &[PED_POS, ax])) {
                edits.push((sp.0, sp.1, val.clone()));
            }
        }
        if !edits.is_empty() {
            moved += 1;
            rewrite(doc, i, &t, edits)?;
        }
    }
    if let Some((i, t)) = section(doc, SPAWN) {
        let base_path = vec![
            SCRIPT.to_owned(),
            key(SPAWN),
            SPAWN_BLOCK.to_owned(),
            SPAWN_DATA.to_owned(),
            K_LAST_POS.to_owned(),
        ];
        let mut edits = Vec::new();
        for (ax, val) in axes.iter().zip(&vals) {
            let mut p = base_path.clone();
            p.push((*ax).to_owned());
            if let Some(sp) = find(t.as_bytes(), &p) {
                edits.push((sp.0, sp.1, val.clone()));
            }
        }
        if !edits.is_empty() {
            moved += 1;
            rewrite(doc, i, &t, edits)?;
        }
    }
    if moved == 0 {
        return Ok(None);
    }
    Ok(Some(format!("teleported to ({x:.2}, {y:.2}, {z:.2})")))
}

fn fog_regions_info(b: &[u8]) -> Option<((usize, usize), Vec<u32>)> {
    let ver = int(b, find(b, &path(FOG_SEC, &[FOG_VERSION_KEY]))?)?;
    if ver != 9 {
        return None;
    }
    let list = find(b, &path(FOG_SEC, &[FOG_LIST_KEY]))?;
    let (els, end) = container(b, list.0)?;
    let mut ids = Vec::with_capacity(els.len());
    for (_, s, _) in els {
        if let Some(sp) = member(b, s, FOG_ID_KEY)
            && let Some(id) = int(b, sp)
        {
            ids.push(id as u32);
        }
    }
    Some(((list.0, end), ids))
}

/// Appends every known Leonida named region and map cell missing from `FogOfWar` (`0x6ac593ca`).
fn reveal_map(doc: &mut JsavDoc) -> Result<Option<String>> {
    let Some((i, t)) = section(doc, FOG_SEC) else {
        return Ok(None);
    };
    let Some(((list_start, list_end), existing)) = fog_regions_info(t.as_bytes()) else {
        return Ok(None);
    };
    let have: HashSet<u32> = existing.iter().copied().collect();
    let mut added = Vec::new();
    for name in fogdata::NAMED {
        let id = joaat(name);
        if !have.contains(&id) {
            added.push((id, 2u8));
        }
    }
    for &cell in &fogdata::CELLS {
        if !have.contains(&cell) {
            added.push((cell, 1u8));
        }
    }
    if added.is_empty() {
        return Ok(None);
    }
    let count = added.len();
    let mut chunk = String::with_capacity(count * 34);
    if !existing.is_empty() {
        chunk.push(',');
    }
    for (idx, (id, kind)) in added.into_iter().enumerate() {
        if idx > 0 {
            chunk.push(',');
        }
        chunk.push_str(&format!("{{\"{FOG_ID_KEY}\":{id},\"{FOG_TYPE_KEY}\":{kind}}}"));
    }
    let insert_at = list_end - 1;
    let _ = list_start;
    rewrite(doc, i, &t, vec![(insert_at, insert_at, chunk)])?;
    Ok(Some(format!("revealed {count} map regions (Leonida fog cleared)")))
}

/// Applies the early tracker-removal unlock across `0x6df5d2cf`, `0x86572177`, and `0xc5c89169`.
fn unlock_tracker_removal(doc: &mut JsavDoc) -> Result<Vec<String>> {
    let mut log = Vec::new();
    if let Some((i, t)) = section(doc, SEC_UNLOCK)
        && let Some((ids, sts)) = read_unlock_list(&t, SEC_UNLOCK)
    {
        let mut edits = Vec::new();
        for (id, (st, sp)) in ids.iter().zip(&sts) {
            if *id == TRACKER_SET_ID && *st != 15 {
                edits.push((sp.0, sp.1, "15".to_owned()));
            } else if *id == TRACKER_OR_ID && (*st & 2) == 0 {
                edits.push((sp.0, sp.1, (st | 2).to_string()));
            }
        }
        if !edits.is_empty() {
            log.push(format!("tracker removal unlock table updated ({} flags)", edits.len()));
            rewrite(doc, i, &t, edits)?;
        }
    }
    if let Some((i, t)) = section(doc, SEC_AO) {
        let p = [SCRIPT.to_owned(), key(SEC_AO), SPAWN_BLOCK.to_owned(), AO_LIST.to_owned()];
        if let Some(list_sp) = find(t.as_bytes(), &p)
            && let Some((els, _)) = container(t.as_bytes(), list_sp.0)
        {
            let mut edits = Vec::new();
            for (_, es, _) in els {
                let id_ok = member(t.as_bytes(), es, AO_ID)
                    .and_then(|sp| member(t.as_bytes(), sp.0, "$data"))
                    .and_then(|sp| text(t.as_bytes(), sp))
                    .is_some_and(|raw| raw.trim_matches('"') == AO_KEY);
                if id_ok
                    && let Some(v_sp) = member(t.as_bytes(), es, AO_VAL)
                    && let Some(cur) = int(t.as_bytes(), v_sp)
                    && (cur & AO_BIT) == 0
                {
                    edits.push((v_sp.0, v_sp.1, (cur | AO_BIT).to_string()));
                }
            }
            if !edits.is_empty() {
                log.push("showroom contact bit unlocked for tracker removal".to_owned());
                rewrite(doc, i, &t, edits)?;
            }
        }
    }
    if let Some((i, t)) = section(doc, SEC_SCP) {
        let p = [SCRIPT.to_owned(), key(SEC_SCP), SPAWN_BLOCK.to_owned(), SCP_LIST.to_owned()];
        if let Some(list_sp) = find(t.as_bytes(), &p)
            && let Some((els, list_end)) = container(t.as_bytes(), list_sp.0)
        {
            let mut seen = HashSet::new();
            let mut edits = Vec::new();
            for (_, es, _) in &els {
                let Some(key_name) = member(t.as_bytes(), *es, SCP_ID)
                    .and_then(|sp| member(t.as_bytes(), sp.0, "$data"))
                    .and_then(|sp| text(t.as_bytes(), sp))
                    .map(|raw| raw.trim_matches('"').to_owned())
                else {
                    continue;
                };
                if SCP_BOOLS.contains(&key_name.as_str()) {
                    seen.insert(key_name);
                    if let Some(v_sp) = member(t.as_bytes(), *es, SCP_VAL)
                        && text(t.as_bytes(), v_sp) != Some("true")
                    {
                        edits.push((v_sp.0, v_sp.1, "true".to_owned()));
                    }
                }
            }
            let missing: Vec<&str> = SCP_BOOLS
                .iter()
                .copied()
                .filter(|b| !seen.contains(*b))
                .collect();
            if !missing.is_empty() {
                let mut append = String::new();
                if !els.is_empty() {
                    append.push(',');
                }
                for (idx, h) in missing.iter().enumerate() {
                    if idx > 0 {
                        append.push(',');
                    }
                    append.push_str(&format!("{{\"{SCP_ID}\":{{\"$data\":\"{h}\"}},\"{SCP_VAL}\":true}}"));
                }
                let at = list_end - 1;
                edits.push((at, at, append));
            }
            if !edits.is_empty() {
                log.push("persistent tracker removal script flags enabled".to_owned());
                rewrite(doc, i, &t, edits)?;
            }
        }
    }
    Ok(log)
}

/// Parses parked vehicles from Lucia's inventory (`0xd3f59a5e`, list 2 `K_VEHICLES`).
fn inspect_vehicles(b: &[u8]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let Some(invs) = find(b, &path(INVENTORY, &[INVENTORIES])) else { return out };
    let Some((list, _)) = container(b, invs.0) else { return out };
    let Some((_, inv0, _)) = list.into_iter().next() else { return out };
    let Some(vehs) = member(b, inv0, K_VEHICLES) else { return out };
    let col = |k: &str| member(b, vehs.0, k).and_then(|m| typed_elems(b, m.0));
    let (Some(items), Some(slots)) = (col(K_ITEM), col(K_SLOT)) else { return out };
    for (it, sl) in items.iter().zip(&slots) {
        if let (Some(item), Some(slot)) = (int(b, *it), int(b, *sl)) {
            out.push((slot as u32, item as u32));
        }
    }
    out
}

// ---------------------------------------------------------------- entry points

/// The Save Editor's optional edits.
#[derive(Default)]
pub(super) struct Extras {
    pub(super) refill_ammo: bool,
    pub(super) max_consumables: bool,
    pub(super) full_armour: bool,
    pub(super) unlock_cheats: bool,
    pub(super) cheats_early: bool,
    pub(super) pos_x: Option<f64>,
    pub(super) pos_y: Option<f64>,
    pub(super) pos_z: Option<f64>,
    pub(super) reveal_map: bool,
    pub(super) unlock_tracker_removal: bool,
}

/// Applies `x`; returns one line per change.
pub(super) fn apply_extras(doc: &mut JsavDoc, x: &Extras) -> Result<Vec<String>> {
    let mut log = Vec::new();
    if x.full_armour
        && let Some((i, t)) = section(doc, LOOKS)
    {
        let edits: Vec<Edit> = armour_parts(t.as_bytes())
            .into_iter()
            .filter(|(_, a, m)| m > a)
            .map(|(sp, _, m)| (sp.0, sp.1, format!("{m:.6}")))
            .collect();
        if !edits.is_empty() {
            log.push(format!("armour filled on {} outfit parts", edits.len()));
        }
        rewrite(doc, i, &t, edits)?;
    }
    for ((kind, table, slot), on) in KINDS.into_iter().zip([x.refill_ammo, x.max_consumables]) {
        if !on {
            continue;
        }
        let (i, t) = section(doc, INVENTORY).context("inventory section 0xd3f59a5e not found")?;
        let rows = inventory_rows(t.as_bytes());
        let edits: Vec<Edit> = carried(&rows, table, slot)
            .into_iter()
            .filter(|(r, _, most)| r.qty >= 1 && r.qty < *most)
            .map(|(r, _, most)| (r.qty_span.0, r.qty_span.1, most.to_string()))
            .collect();
        if !edits.is_empty() {
            log.push(format!("{} {kind} rows raised to the most a character carries", edits.len()));
        }
        rewrite(doc, i, &t, edits)?;
    }
    if x.unlock_cheats || x.cheats_early {
        log.extend(apply_cheats(doc, x.unlock_cheats, x.cheats_early)?);
    }
    if let (Some(px), Some(py), Some(pz)) = (x.pos_x, x.pos_y, x.pos_z)
        && let Some(l) = set_teleport(doc, px, py, pz)?
    {
        log.push(l);
    }
    if x.reveal_map
        && let Some(l) = reveal_map(doc)?
    {
        log.push(l);
    }
    if x.unlock_tracker_removal {
        log.extend(unlock_tracker_removal(doc)?);
    }
    Ok(log)
}

/// `key=value` lines for the Save Editor.
pub(super) fn inspect(doc: &JsavDoc) -> Vec<String> {
    let mut out = Vec::new();
    if let Some((_, t)) = section(doc, SIMPLE) {
        let b = t.as_bytes();
        let g = |k: &str| get_i(b, &path(SIMPLE, &[k]));
        if let (Some(y), Some(mo), Some(d)) = (g(K_YEAR), g(K_MONTH), g(K_DAY)) {
            out.push(format!("game_date={y:04}-{:02}-{d:02}", mo + 1));
        }
    }
    if let Some((_, t)) = section(doc, LOOKS) {
        let parts = armour_parts(t.as_bytes());
        if !parts.is_empty() {
            out.push(format!("armour={:.6}", parts.iter().map(|p| p.1).sum::<f64>()));
            out.push(format!("armour_max={:.6}", parts.iter().map(|p| p.2).sum::<f64>()));
        }
    }
    if let Some((_, t)) = section(doc, INVENTORY) {
        let rows = inventory_rows(t.as_bytes());
        for (kind, table, slot) in KINDS {
            for (r, label, most) in carried(&rows, table, slot) {
                out.push(format!("{kind}={}|{label}|{}|{most}", WHO[r.who], r.qty));
            }
        }
        let vehs = inspect_vehicles(t.as_bytes());
        out.push(format!("vehicles_count={}", vehs.len()));
        for (slot, item) in vehs.into_iter().take(32) {
            out.push(format!("vehicle=0x{slot:08x}|0x{item:08x}"));
        }
    }
    if let Some((_, t)) = section(doc, FOG_SEC)
        && let Some((_, ids)) = fog_regions_info(t.as_bytes())
    {
        out.push(format!("map_regions_found={}", ids.len()));
    }
    out.push(format!("map_regions_total={FOG_TOTAL}"));
    if let Some((_, t)) = section(doc, SEC_UNLOCK)
        && let Some((ids, sts)) = read_unlock_list(&t, SEC_UNLOCK)
    {
        let unlocked = ids
            .iter()
            .zip(&sts)
            .any(|(id, (st, _))| *id == TRACKER_SET_ID && *st == 15);
        out.push(format!("tracker_removal_unlocked={unlocked}"));
    }
    let states = cheat_states(doc);
    let on = |id: &u32| states.get(id).is_some_and(|s| s & UNLOCKED != 0);
    out.push(format!("cheats_found={}", CHEATS.iter().filter(|c| states.contains_key(&c.1)).count()));
    out.push(format!("cheats_unlocked={}", CHEATS.iter().filter(|c| on(&c.1)).count()));
    out.push(format!("cheats_before_story_end={}", on(&STORY_MARKER)));
    for (name, id, buttons) in CHEATS {
        let st = match states.get(&id) {
            Some(s) if s & UNLOCKED != 0 => "on",
            Some(_) => "off",
            None => "missing",
        };
        out.push(format!("cheat={name}|{buttons}|{st}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(secs: &[(u32, &str)]) -> JsavDoc {
        let n = secs.len();
        let mut raw = b"JSAV".to_vec();
        for v in [0u32, n as u32, 0] {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let mut off = 16 + 20 * n;
        for (h, t) in secs {
            for v in [*h, 0, 0, off as u32, t.len() as u32] {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            off += t.len();
        }
        for (_, t) in secs {
            raw.extend_from_slice(t.as_bytes());
        }
        JsavDoc::parse(raw).unwrap()
    }

    fn sec(d: &JsavDoc, h: u32) -> String {
        d.chunk_str(d.find_by_hash(h).unwrap()).unwrap()
    }

    fn id(name: &str) -> String {
        (joaat(name) as i32).to_string()
    }

    #[test]
    fn joaat_and_dates() {
        assert_eq!(joaat("currency_cash"), 2_084_597_891);
        assert_eq!(joaat("slotid_currency_cash_20000"), 4_163_145_158);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn cheat_table_is_complete() {
        let ids: HashSet<u32> = CHEATS.iter().map(|c| c.1).collect();
        assert_eq!(ids.len(), 62);
        assert!(!ids.contains(&STORY_MARKER));
        for (name, _, b) in CHEATS {
            assert!((7..=10).contains(&b.len()) && b.chars().all(|c| "UDLR".contains(c)), "{name}");
        }
    }

    #[test]
    fn time_is_set_in_all_three_places() {
        let clock = r#"{"$0x7a47cb05":{"$0x765fb4e3":{"$0xc8893d05":10,"$0xfb8c5018":5,"$0xae65d6cb":30,"$0xdbcb068b":2,"$0xbb64a995":0,"$0x9ebbbabf":2026}}}"#;
        let persist = r#"{"$0x7a47cb05":{"$0x5399d3f4":{"$0xc8893d05":10,"$0xfb8c5018":5,"$0xae65d6cb":30}}}"#;
        let spawn = r#"{"$0x24d043f2":{"$0xec2a7ce9":{"$0x45a134ec":{"$0xdee94c27":{"$0x98775f68":0}}}}}"#;
        let mut d = doc(&[(SIMPLE, clock), (PERSIST, persist), (SPAWN, spawn)]);
        assert!(set_time(&mut d, Some(10), Some(5)).unwrap().is_none());
        assert!(set_time(&mut d, Some(24), None).is_err());
        set_time(&mut d, Some(21), Some(45)).unwrap().unwrap();
        assert!(sec(&d, SIMPLE).contains(r#""$0xc8893d05":21,"$0xfb8c5018":45,"$0xae65d6cb":0,"$0xdbcb068b":2"#));
        assert!(sec(&d, PERSIST).contains(r#""$0xc8893d05":21,"$0xfb8c5018":45,"$0xae65d6cb":0"#));
        let epoch = days_from_civil(2026, 1, 2) * 86_400 + 21 * 3600 + 45 * 60;
        assert!(sec(&d, SPAWN).contains(&format!("\"$0x98775f68\":{epoch}")));
        assert!(inspect(&d).contains(&"game_date=2026-01-02".to_owned()));
    }

    #[test]
    fn health_writes_fhealth_only() {
        let ped = r#"{"$0x7a47cb05":{"$0xe528fe31":{"$0x0834e1d0":100.000000,"$0x4802abf7":100.000000}}}"#;
        let mut d = doc(&[(PED, ped)]);
        assert!(set_health(&mut d, 300.0).is_err());
        set_health(&mut d, 250.0).unwrap().unwrap();
        assert!(sec(&d, PED).contains(r#""$0x0834e1d0":250.000000,"$0x4802abf7":100.000000"#));
    }

    #[test]
    fn armour_ammo_and_consumables_are_raised() {
        let looks = r#"{"$0x7a47cb05":{"$0x9653b39d":{"$0x32fe6867":{"$0x1":{"$0x5e8a4ee1":{"$0xa":{"$0x45b925e3":10.000000,"$0x9f8e2fa0":50.000000}}}}}}}"#;
        let inv = r#"{"$0x7a47cb05":{"$0xd3f59a5e":{"$0x789bdd41":[{"$0xfc8f2620":{"$0xbe8e255c":{"$content":"int_array","$data":[PISTOL,ADREN,PISTOL]},"$0x12ae4287":{"$content":"int_array","$data":[AMMO,POCKET,POCKET]},"$0xe3fead7a":{"$content":"int_array","$data":[40,1,7]}}},{}]}}}"#
            .replace("PISTOL", &id("ammo_pistol"))
            .replace("ADREN", &id("consumable_pocket_bullshark_001"))
            .replace("AMMO", &id("slotid_ammo"))
            .replace("POCKET", &id("slotid_pocket"));
        let mut d = doc(&[(LOOKS, looks), (INVENTORY, &inv)]);
        let lines = inspect(&d);
        assert!(lines.contains(&"ammo=Lucia|Pistol ammo|40|100".to_owned()), "{lines:?}");
        assert!(lines.contains(&"consumable=Lucia|Adrenaline|1|3".to_owned()));
        assert!(lines.contains(&"armour_max=50.000000".to_owned()));
        let x = Extras { refill_ammo: true, max_consumables: true, full_armour: true, ..Extras::default() };
        let log = apply_extras(&mut d, &x).unwrap();
        assert_eq!(log.len(), 3, "{log:?}");
        assert!(sec(&d, INVENTORY).contains(r#""$data":[100,3,7]"#));
        assert!(sec(&d, LOOKS).contains(r#""$0x45b925e3":50.000000"#));
    }

    #[test]
    fn cheats_get_bit_2() {
        let list = r#"{"$0x7a47cb05":{"$0x7f587594":{"$0xc17a88eb":{"$content":"int_array","$data":[A,M,5]},"$0xd681b464":{"$content":"char_array","$data":[0,13,1]}}}}"#
            .replace('A', &0x7f28_7fc1_u32.to_string())
            .replace('M', &(STORY_MARKER as i32).to_string());
        let mut d = doc(&[(0x7f58_7594, &list)]);
        let x = Extras { unlock_cheats: true, cheats_early: true, ..Extras::default() };
        apply_extras(&mut d, &x).unwrap();
        assert!(sec(&d, 0x7f58_7594).contains(r#""$data":[2,15,1]"#));
        let lines = inspect(&d);
        assert!(lines.contains(&"cheats_found=1".to_owned()));
        assert!(lines.contains(&"cheats_unlocked=1".to_owned()));
        assert!(lines.contains(&"cheats_before_story_end=true".to_owned()));
        assert!(lines.contains(&"cheat=$250,000|URDLULDR|on".to_owned()));
    }

    #[test]
    fn broken_json_is_refused() {
        assert!(splice(r#"{"a":1}"#, vec![(5, 6, "[".into())]).is_err());
        assert!(splice(r#"{"a":1}"#, vec![(5, 6, "2.500000".into())]).is_ok());
    }

    #[test]
    fn teleport_fog_and_tracker_removal_apply_cleanly() {
        let ped = r#"{"$0x7a47cb05":{"$0xe528fe31":{"$0x0c928991":{"$x":1.000000,"$y":2.000000,"$z":3.000000}}}}"#;
        let spawn = r#"{"$0x24d043f2":{"$0xec2a7ce9":{"$0x45a134ec":{"$0xdee94c27":{"$0x2118c848":{"$x":1.000000,"$y":2.000000,"$z":3.000000}}}}}}"#;
        let fog = r#"{"$0x7a47cb05":{"$0x6ac593ca":{"$0x3521b964":9,"$0x31bfd061":[{"$0xbf2c8a79":3191252,"$0x9e96c714":1}]}}}"#;
        let unlock = r#"{"$0x7a47cb05":{"$0x6df5d2cf":{"$0xc17a88eb":{"$content":"int_array","$data":[A,B]},"$0xd681b464":{"$content":"char_array","$data":[0,0]}}}}"#
            .replace('A', &(TRACKER_SET_ID as i32).to_string())
            .replace('B', &(TRACKER_OR_ID as i32).to_string());
        let ao = r#"{"$0x24d043f2":{"$0x86572177":{"$0x45a134ec":{"$0xf0bdb803":[{"$0xe30a73b2":{"$data":"0x7915dfdf"},"$0x4b621302":61}]}}}}"#;
        let scp = r#"{"$0x24d043f2":{"$0xc5c89169":{"$0x45a134ec":{"$0x7e28a2a9":[{"$0x6098a50e":{"$data":"0x1b81b212"},"$0xf4e53011":false}]}}}}"#;
        let mut d = doc(&[
            (PED, ped),
            (SPAWN, spawn),
            (FOG_SEC, fog),
            (SEC_UNLOCK, &unlock),
            (SEC_AO, ao),
            (SEC_SCP, scp),
        ]);
        let x = Extras {
            pos_x: Some(-172.684982),
            pos_y: Some(1051.723267),
            pos_z: Some(6.743542),
            reveal_map: true,
            unlock_tracker_removal: true,
            ..Extras::default()
        };
        let log = apply_extras(&mut d, &x).unwrap();
        assert!(log.len() >= 4, "{log:?}");
        assert!(sec(&d, PED).contains("-172.684982"));
        assert!(sec(&d, SPAWN).contains("1051.723267"));
        assert!(sec(&d, SEC_UNLOCK).contains(r#""$data":[15,2]"#));
        assert!(sec(&d, SEC_AO).contains(r#""$0x4b621302":125"#));
        assert!(sec(&d, SEC_SCP).contains("0x247feca8"));
        let lines = inspect(&d);
        assert!(lines.contains(&"map_regions_found=889".to_owned()), "{lines:?}");
        assert!(lines.contains(&"tracker_removal_unlocked=true".to_owned()), "{lines:?}");
    }
}
