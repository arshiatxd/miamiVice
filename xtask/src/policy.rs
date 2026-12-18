// --- Asset Policy Enforcement ---
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

const MAX_FILE_SIZE: usize = 768 * 1024;
const MAX_HLSL_SIZE: usize = 4 * 1024 * 1024;
const MAX_ENCODED_RUN: usize = 512;

const ALLOWED_EXTENSIONS: &[&str] = &[
    "rs",
    "toml",
    "md",
    "txt",
    "lock",
    "yml",
    "yaml",
    "json",
    "hlsl",
    "hlsli",
    "interface",
    "views",
    "c",
    "cpp",
    "h",
    "ps1",
    "cmd",
    "sh",
    "py",
    "cs",
];
const ALLOWED_NAMES: &[&str] = &[
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".mivc-root",
    "pre-commit",
    "LICENSE",
    "LICENSE-MIT",
    "LICENSE-APACHE",
];

/// Paths explicitly exempted, with a reason. Keep this empty if at all possible.
const EXCEPTIONS: &[(&str, &str)] = &[
    (
        "crates/mivc-formats/src/bcpack-tables.bin",
        "the BCPack format's constant tables: nothing decodes without them and they cannot be derived (owner's decision, 2026-11-23; docs/asset-policy.md)",
    ),
    (
        "assets/logo.png",
        "MiamiVice repository logo (project branding, not game data)",
    ),
    (
        "miamivice.ico",
        "MiamiVice application icon (project branding, not game data)",
    ),
    (
        "launcher/assets/bg_miami.gif",
        "MiamiVice launcher animated sunset backdrop (project UI asset, not game data)",
    ),
    (
        "launcher/assets/github_icon.png",
        "GitHub icon for launcher sidebar link",
    ),
    (
        "launcher/assets/logo.png",
        "MiamiVice launcher header logo (project branding, not game data)",
    ),
    (
        "launcher/assets/miamivice.ico",
        "MiamiVice launcher Windows icon resource",
    ),
    (
        "launcher/assets/palms_bg.png",
        "MiamiVice launcher palm silhouette backdrop (project UI asset)",
    ),
    (
        "launcher/assets/play_vice.otf",
        "MiamiVice Play button display font",
    ),
    (
        "launcher/assets/tommy_scooter.png",
        "MiamiVice shader compiler progress rider sprite (project UI asset)",
    ),
    (
        "launcher/assets/ui_bold.ttf",
        "MiamiVice launcher UI bold font",
    ),
    (
        "launcher/assets/ui_regular.ttf",
        "MiamiVice launcher UI regular font",
    ),
    (
        "launcher/assets/vc_script.ttf",
        "MiamiVice launcher script accent font",
    ),
    (
        "launcher/assets/crim_0.png",
        "Save Editor criminal status icon 0 bundled in the launcher UI",
    ),
    (
        "launcher/assets/crim_1.png",
        "Save Editor criminal status icon 1 bundled in the launcher UI",
    ),
    (
        "launcher/assets/crim_2.png",
        "Save Editor criminal status icon 2 bundled in the launcher UI",
    ),
    (
        "launcher/assets/crim_3.png",
        "Save Editor criminal status icon 3 bundled in the launcher UI",
    ),
    (
        "launcher/assets/crim_4.png",
        "Save Editor criminal status icon 4 bundled in the launcher UI",
    ),
    (
        "launcher/assets/love_0.png",
        "Save Editor relationship meter icon 0 bundled in the launcher UI",
    ),
    (
        "launcher/assets/love_1.png",
        "Save Editor relationship meter icon 1 bundled in the launcher UI",
    ),
    (
        "launcher/assets/love_2.png",
        "Save Editor relationship meter icon 2 bundled in the launcher UI",
    ),
    (
        "launcher/assets/love_3.png",
        "Save Editor relationship meter icon 3 bundled in the launcher UI",
    ),
    (
        "launcher/assets/controllers/ps5_base.png",
        "Controller mapper PS5 DualSense artwork (credited to arshiatxd/Drift-Lift)",
    ),
    (
        "launcher/assets/controllers/ps4_base.png",
        "Controller mapper PS4 DualShock 4 artwork (credited to arshiatxd/Drift-Lift)",
    ),
    (
        "launcher/assets/controllers/xb_base.png",
        "Controller mapper Xbox Series artwork (credited to arshiatxd/Drift-Lift)",
    ),
    (
        "launcher/assets/controllers/xb360_base.png",
        "Controller mapper Xbox 360 artwork (credited to arshiatxd/Drift-Lift)",
    ),
];

/// Signatures of formats that must never be committed.
const FORBIDDEN_MAGIC: &[(&[u8], &str)] = &[
    (b"MZ", "PE executable"),
    (b"DXBC", "shader container"),
    (b"DDS ", "DDS texture"),
    (b"RIFF", "RIFF (audio/video)"),
    (b"BC\xC0\xDE", "LLVM bitcode"),
    (b"Microsoft C/C++ MSF", "PDB"),
    (b"!<arch>", "library archive"),
    (b"PK\x03\x04", "zip"),
    (b"7z\xBC\xAF", "7-zip"),
    (b"MSCF", "cabinet"),
    (b"\xD0\xCF\x11\xE0", "MSI/OLE"),
];

pub fn run(root: &Path, staged: bool) -> Result<()> {
    let files = list_files(root, staged)?;
    let mut violations = Vec::new();
    for path in &files {
        if EXCEPTIONS.iter().any(|(p, _)| p == path) {
            continue;
        }
        let content = if staged {
            let out = Command::new("git")
                .args(["show", &format!(":{path}")])
                .current_dir(root)
                .output()?;
            if !out.status.success() {
                continue; // deleted in the index
            }
            out.stdout
        } else {
            match std::fs::read(root.join(path)) {
                Ok(c) => c,
                Err(_) => continue,
            }
        };
        for problem in check(path, &content) {
            violations.push(format!("{path}: {problem}"));
        }
    }
    if violations.is_empty() {
        println!("asset policy: {} files ok", files.len());
        return Ok(());
    }
    for v in &violations {
        eprintln!("POLICY: {v}");
    }
    bail!(
        "{} asset-policy violation(s). Nothing from the game may be committed; \
         see docs/asset-policy.md",
        violations.len()
    )
}

fn list_files(root: &Path, staged: bool) -> Result<Vec<String>> {
    let git = |args: &[&str]| -> Result<Option<Vec<String>>> {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .context("running git")?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(
            out.stdout
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
                .collect(),
        ))
    };
    if staged {
        return git(&[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=ACMR",
            "-z",
        ])?
        .context("--staged needs a git repository");
    }
    if let Some(mut tracked) = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])? {
        tracked.sort();
        tracked.dedup();
        return Ok(tracked);
    }
    // Not a git repository: walk everything except build output.
    Ok(walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("target" | ".git")))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect())
}

/// All problems with one file. Pure, for testing.
pub fn check(path: &str, content: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let allowed = ALLOWED_NAMES.contains(&name)
        || ext
            .as_deref()
            .is_some_and(|e| ALLOWED_EXTENSIONS.contains(&e));
    if !allowed {
        problems.push("file type not on the allowlist".to_owned());
    }
    let limit = if path.starts_with("shaders/replace/") && ext.as_deref() == Some("hlsl") {
        MAX_HLSL_SIZE
    } else {
        MAX_FILE_SIZE
    };
    if content.len() > limit {
        problems.push(format!(
            "{} bytes exceeds the {limit}-byte limit",
            content.len()
        ));
    }
    for (magic, what) in FORBIDDEN_MAGIC {
        if content.starts_with(magic) {
            problems.push(format!("looks like a {what}"));
        }
    }
    if content.contains(&0) {
        problems.push("binary content (NUL bytes)".to_owned());
    } else if let Some(run) = longest_encoded_run(content)
        && run > MAX_ENCODED_RUN
    {
        problems.push(format!("{run}-character hex/base64 run (embedded data?)"));
    } else {
        let digits = longest_hex_literal_run(content);
        if digits > MAX_ENCODED_RUN {
            problems.push(format!(
                "{digits} hex digits in one run of \\x/0x literals (embedded data?)"
            ));
        }
    }
    problems
}

/// Longest run of characters that could be hex or base64 payload.
fn longest_encoded_run(content: &[u8]) -> Option<usize> {
    let is_payload = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    content.split(|b| !is_payload(b)).map(<[u8]>::len).max()
}

/// Most hex digits in `\xNN` escapes or `0x` literals with only commas,
/// whitespace or backslashes between them: a byte string or `xxd -i` array,
/// which `longest_encoded_run` sees as many 3- or 4-character runs.
/// shortcut: decimal arrays (`[77, 90, ...]`) still pass, add a literal count if one shows up.
fn longest_hex_literal_run(content: &[u8]) -> usize {
    let (mut i, mut run, mut longest) = (0, 0, 0);
    while i < content.len() {
        match &content[i..] {
            [b'\\' | b'0', b'x' | b'X', rest @ ..] => {
                let len = rest
                    .iter()
                    .take_while(|b| b.is_ascii_hexdigit() || **b == b'_')
                    .count();
                run += rest[..len].iter().filter(|b| b.is_ascii_hexdigit()).count();
                longest = longest.max(run);
                // Skip a type suffix such as `u8` or `u32`.
                let suffix = rest[len..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric())
                    .count();
                i += 2 + len + suffix;
            }
            [b, ..] if matches!(b, b',' | b'\\') || b.is_ascii_whitespace() => i += 1,
            _ => {
                run = 0;
                i += 1;
            }
        }
    }
    longest
}

// --- Comment Length ---

/// Longest comment block a change may add, not counting a leading credit.
const MAX_COMMENT_LINES: usize = 2;

/// The line `comments` always prints; the pre-commit hook fails without it (a stale xtask).
pub fn comment_summary(long: usize) -> String {
    match long {
        0 => format!("comment length: no added block over {MAX_COMMENT_LINES} lines"),
        n => format!("comment length: {n} added block(s) over {MAX_COMMENT_LINES} lines"),
    }
}

/// Fails on comment blocks over MAX_COMMENT_LINES that the change adds; see `added_diff`.
pub fn comments(root: &Path, staged: bool, range: Option<&str>) -> Result<()> {
    let long = long_comments(&added_diff(root, staged, range)?);
    for c in &long {
        eprintln!("COMMENT: {c}");
    }
    println!("{}", comment_summary(long.len()));
    if long.is_empty() {
        return Ok(());
    }
    bail!(
        "{} added comment block(s) over {MAX_COMMENT_LINES} lines; trim them \
         (`// ---` headers and a 2-line credit are exempt)",
        long.len()
    )
}

/// The `-U0` diff the comment check reads: `range` if given, else the index when
/// `staged`, else uncommitted changes plus untracked files (nothing outside git).
fn added_diff(root: &Path, staged: bool, range: Option<&str>) -> Result<String> {
    let git = |args: &[&str]| -> Option<Vec<u8>> {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    };
    let what = match (range, staged) {
        (Some(r), _) => r,
        (None, true) => "--cached",
        (None, false) => "HEAD",
    };
    let paths = ["--", "*.rs", "*.hlsl", "*.hlsli"];
    let mut args = vec![
        "-c",
        "core.quotepath=off",
        "diff",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        what,
    ];
    args.extend(paths);
    let Some(out) = git(&args) else {
        anyhow::ensure!(range.is_none() && !staged, "git diff {what} failed");
        return Ok(String::new());
    };
    let mut diff = String::from_utf8_lossy(&out).into_owned();
    if range.is_none() && !staged {
        let mut ls = vec!["ls-files", "-z", "--others", "--exclude-standard"];
        ls.extend(paths);
        let others = git(&ls).unwrap_or_default();
        for path in others.split(|&b| b == 0).filter(|s| !s.is_empty()) {
            let path = String::from_utf8_lossy(path);
            let Ok(text) = std::fs::read_to_string(root.join(&*path)) else {
                continue;
            };
            diff.push_str(&format!("+++ b/{path}\n@@ -0,0 +1 @@\n"));
            for line in text.lines() {
                diff.push('+');
                diff.push_str(line);
                diff.push('\n');
            }
        }
    }
    Ok(diff)
}

/// Comment blocks over MAX_COMMENT_LINES among the lines a `-U0` diff adds to
/// .rs/.hlsl files, as `path:line (n lines)`. Pure, for testing.
pub fn long_comments(diff: &str) -> Vec<String> {
    let mut found = Vec::new();
    let (mut file, mut checked, mut line) = ("", false, 0usize);
    let mut block: Vec<(usize, &str)> = Vec::new();
    for l in diff.lines() {
        if let Some(path) = l.strip_prefix("+++ ") {
            flush(file, &mut block, &mut found);
            file = path.strip_prefix("b/").unwrap_or(path);
            checked = [".rs", ".hlsl", ".hlsli"]
                .iter()
                .any(|e| file.ends_with(*e));
        } else if let Some(hunk) = l.strip_prefix("@@ ") {
            flush(file, &mut block, &mut found);
            line = hunk
                .split_whitespace()
                .find_map(|w| w.strip_prefix('+'))
                .and_then(|w| w.split(',').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        } else if let Some(added) = l.strip_prefix('+') {
            let t = added.trim();
            if checked && t.starts_with("//") && !t.starts_with("// ---") {
                block.push((line, t));
            } else {
                flush(file, &mut block, &mut found);
            }
            line += 1;
        } else if l.starts_with(' ') {
            flush(file, &mut block, &mut found);
            line += 1;
        }
    }
    flush(file, &mut block, &mut found);
    found
}

fn flush(file: &str, block: &mut Vec<(usize, &str)>, found: &mut Vec<String>) {
    let credit = block.iter().position(|(_, t)| is_credit(t)).map_or(0, |i| {
        let continues = !block[i].1.ends_with(['.', ')']);
        if continues && i + 1 < block.len() {
            2
        } else {
            1
        }
    });
    if block.len() - credit > MAX_COMMENT_LINES {
        let note = if credit > 0 {
            format!(", {credit} a credit")
        } else {
            String::new()
        };
        found.push(format!(
            "{file}:{} ({} lines{note})",
            block[0].0,
            block.len()
        ));
    }
    block.clear();
}

/// A block may hold one credit, 2 lines if the first runs on, e.g. `// Adapted from <repo> (GPL-3.0).`
fn is_credit(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    [
        "adapted from",
        "ported from",
        "derived from",
        "copyright",
        "spdx-license-identifier",
    ]
    .iter()
    .any(|k| l.contains(k))
}

#[cfg(test)]
mod tests {
    use super::{check, comment_summary, long_comments};

    #[test]
    fn the_hook_requires_the_summary_line_that_policy_always_prints() {
        let hook = include_str!("../../.githooks/pre-commit");
        assert!(hook.contains("unset CARGO_TARGET_DIR"), "the hook must build its own xtask");
        assert!(hook.contains("grep -q '^comment length: '"), "the hook must check the summary");
        for n in [0, 1, 3] {
            assert!(comment_summary(n).starts_with("comment length: "), "{n}");
        }
        assert_ne!(comment_summary(0), comment_summary(1));
    }

    /// Enforces the asset policy wherever tests run, even in clones without the hook.
    /// Comment length depends on uncommitted work, so only `cargo xtask policy` checks it.
    #[test]
    fn repository_passes_policy() {
        super::run(&crate::workspace_root(), false).unwrap();
    }

    #[test]
    fn accepts_source() {
        assert!(check("crates/x/src/lib.rs", b"fn main() {}\n").is_empty());
        assert!(check(".gitignore", b"/target/\n").is_empty());
        assert!(check(".githooks/pre-commit", b"#!/bin/sh\n").is_empty());
    }

    #[test]
    fn rejects_game_like_files() {
        assert!(!check("assets/tex.dds", b"DDS \x7c\0\0\0").is_empty());
        assert!(
            !check("notes.txt", b"MZ\x90\0").is_empty(),
            "magic wins over extension"
        );
        assert!(
            !check("data.bin", b"hello").is_empty(),
            "extension not allowed"
        );
        assert!(
            !check("a.rs", &vec![b'a'; 600 * 1024]).is_empty(),
            "too big"
        );
    }

    #[test]
    fn rejects_data_smuggled_into_text() {
        let blob = format!("const DATA: &str = \"{}\";", "A1".repeat(400));
        assert!(!check("src/blob.rs", blob.as_bytes()).is_empty());
    }

    /// Synthetic bytes, never game data.
    fn synthetic(n: u32) -> impl Iterator<Item = u32> {
        (0..n).map(|i| (i * 37 + 11) % 256)
    }

    #[test]
    fn rejects_data_smuggled_as_an_escaped_byte_string() {
        // 4096 bytes as one unbroken `\xNN` hex run, the shape a byte-string
        // literal of copied data takes.
        let esc: String = synthetic(4096).map(|b| format!("\\x{b:02x}")).collect();
        let src = format!("pub const DATA: &[u8] = b\"{esc}\";\n");
        assert!(
            !check("src/data.rs", src.as_bytes()).is_empty(),
            "{} bytes of \\x-escaped hex passed",
            src.len()
        );
    }

    #[test]
    fn rejects_data_smuggled_as_a_hex_byte_array() {
        // `xxd -i` style: 4096 bytes as hex literals.
        let lits: Vec<String> = synthetic(4096).map(|b| format!("0x{b:02x}")).collect();
        let src = format!("pub const DATA: [u8; 4096] = [{}];\n", lits.join(", "));
        assert!(
            !check("src/data.rs", src.as_bytes()).is_empty(),
            "{} bytes of hex array passed",
            src.len()
        );
        // A short constant table, like the 16-entry ones in the tree, stays legal.
        let table: Vec<String> = synthetic(16).map(|w| format!("0x{w:08x}_u32")).collect();
        let src = format!(
            "const T: [u32; 16] = [\n    {},\n];\n",
            table.join(",\n    ")
        );
        assert!(check("src/table.rs", src.as_bytes()).is_empty());
    }

    #[test]
    fn flags_added_comment_blocks_over_two_lines() {
        let d = [
            "+++ b/src/a.rs",
            "@@ -10,0 +11,8 @@ fn f() {",
            "+// one",
            "+// two",
            "+let x = 1;",
            "+    /// one",
            "+    /// two",
            "+    /// three",
            "+// --- Section ---",
            "+// after a header",
        ];
        assert_eq!(long_comments(&d.join("\n")), ["src/a.rs:14 (3 lines)"]);
    }

    #[test]
    fn allows_a_two_line_credit_before_two_lines() {
        let head = ["+++ b/src/w.rs", "@@ -0,0 +1,5 @@"];
        let credit = [
            "+// Adapted from someone/repo v1 (abc123),",
            "+// GPL-3.0-or-later.",
        ];
        let ok: Vec<&str> = head
            .into_iter()
            .chain(credit)
            .chain(["+// a", "+// b"])
            .collect();
        assert!(long_comments(&ok.join("\n")).is_empty());
        let long: Vec<&str> = ok.into_iter().chain(["+// c"]).collect();
        assert_eq!(
            long_comments(&long.join("\n")),
            ["src/w.rs:1 (5 lines, 2 a credit)"]
        );
        let after_docs = [
            "+++ b/src/t.rs",
            "@@ -0,0 +1,3 @@",
            "+//! What this module does,",
            "+//! in two lines.",
            "+// Adapted from vodka (skuza-oss/vodka, GPL-3.0-or-later), translate/t.rs.",
        ];
        assert!(long_comments(&after_docs.join("\n")).is_empty());
    }

    #[test]
    fn ignores_removed_lines_other_files_and_separate_hunks() {
        let d = [
            "+++ b/docs/notes.md",
            "@@ -0,0 +1,3 @@",
            "+// a",
            "+// b",
            "+// c",
            "+++ b/src/b.hlsl",
            "@@ -1,3 +0,0 @@",
            "-// a",
            "-// b",
            "-// c",
            "@@ -9,0 +7,2 @@",
            "+// a",
            "+// b",
            "@@ -20,0 +18 @@",
            "+// c",
        ];
        assert!(long_comments(&d.join("\n")).is_empty());
    }
}
