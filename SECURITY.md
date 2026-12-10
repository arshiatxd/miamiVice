# Security

A short summary of what MiamiVice trusts, what it checks and what it leaves to the user.

## Launcher updates

- Release checks ask only `api.github.com` for this project's latest release, over HTTPS (`curl --proto =https --proto-redir =https`).
- A download is accepted only from this project's GitHub release files (`https://github.com/arshiatxd/miamiVice/releases/download/...`).
- Before an update runs, its SHA-256 must match the hash the release publishes (GitHub's asset digest, or a line in the release notes naming the file). Without a published hash, or with a mismatch, the file is deleted, nothing runs and the release page opens instead.
- An update archive is unpacked only if no entry leaves its folder (no `..`, absolute paths or drive letters) and all entries together are at most 4 GB.
- GitHub's rate limit for unauthenticated checks is reported in plain words; the launcher checks again later.

## Mods

- Subtitle mods are offered only from a manifest that records each mod's source, version, license, the SHA-256 of the checked release and its Windows Defender result. The setup file must match that hash. It is unpacked with innounp, never run, into `mods\subtitles\<id>`, which the game's mod loader does not read. Mods whose release could not be checked are listed but not offered.
- A `.dll` or `.asi` mod installed from the Mod Manager is hashed and scanned with Windows Defender first; a threat stops the install. Its update check asks only GitHub's API for the repository the user set.
- Mod files run with the game's rights. Install only mods from sources you trust. The Mod Manager's Uninstall Mod Loader switch (`MIVC_NO_MODS=1`) stops the game from loading any.
- Findings for the Persian subtitle mod (an OCR overlay app): it contacts GitHub, GitLab and `couchsubs-packs.enmera.workers.dev`, serves a phone remote on port 8787 on every network interface while it runs, and can add itself to Windows startup from its own settings. Uninstall removes that startup entry.

## Runtime

- Host networking DLLs outside the runtime's policy are refused. A title bind to all interfaces is narrowed to loopback, so the game opens no socket that other machines can reach. Name lookups the policy blocks return no result.
- The game's files are never written. The HDD layout and the texture store live in the cache folder and keep at least 6 GB free on its drive.

## Settings

- Values from the launcher's settings, the in-game options list and the environment are checked before use: unknown keys and choices are dropped, numbers are clamped to their ranges, and enumerated settings fall back to their defaults.

## Reporting a problem

Open an issue at https://github.com/arshiatxd/miamiVice/issues. Do not post save files or logs that contain personal paths; `MiamiViceRuntime zip-logs` removes the Windows user name.
