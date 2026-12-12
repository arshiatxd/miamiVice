// --- Zip unpacking without Expand-Archive ---
// Expand-Archive fails on some Windows installs in other languages, where its module cannot load
// its messages; .NET's ZipFile reads the archive on every Windows language. Each entry has to stay
// inside the target folder and is written over a file already there (ported from jaxe 44413bc).

use std::path::Path;

/// The PowerShell command that unpacks `zip` into `into`, writing over files already there.
#[allow(dead_code)] // shared by two bins; each compiles the module on its own
pub fn powershell_command(zip: &Path, into: &Path) -> String {
    let quoted = |p: &Path| p.display().to_string().replace('\'', "''");
    format!(
        "$ErrorActionPreference = 'Stop'; \
         Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $root = [IO.Path]::GetFullPath('{into}').TrimEnd('\\') + '\\'; \
         [void][IO.Directory]::CreateDirectory($root); \
         $zip = [IO.Compression.ZipFile]::OpenRead('{zip}'); \
         try {{ foreach ($entry in $zip.Entries) {{ \
         $path = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $entry.FullName)); \
         if (-not $path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {{ throw ('Unsafe path in the zip: ' + $entry.FullName) }}; \
         if ($entry.Name -eq '') {{ [void][IO.Directory]::CreateDirectory($path); continue }}; \
         [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path)); \
         [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $path, $true) }} }} \
         finally {{ $zip.Dispose() }}",
        into = quoted(into),
        zip = quoted(zip),
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn unzip_command_quotes_paths_and_skips_expand_archive() {
        let cmd = super::powershell_command(Path::new(r"C:\Users\O'Neil\a.zip"), Path::new(r"D:\Games\MiamiVice"));
        assert!(cmd.contains("OpenRead('C:\\Users\\O''Neil\\a.zip')"));
        assert!(cmd.contains("GetFullPath('D:\\Games\\MiamiVice')"));
        assert!(cmd.contains("ExtractToFile($entry, $path, $true)"));
        assert!(!cmd.contains("Expand-Archive"));
    }
}
