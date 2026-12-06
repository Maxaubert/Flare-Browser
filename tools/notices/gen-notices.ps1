# Writes THIRD-PARTY-CRATES.md at the repo's root: the licence texts of the Rust crates built into FlareBrowser.exe,
# from Cargo.lock, through cargo-about (https://github.com/EmbarkStudios/cargo-about, `cargo install cargo-about`).
# Run it after a change to the crates (a dependabot bump too) and commit the result. Slint's crates are not in it:
# their licence (Royalty-free 2.0) and the other notices are in THIRD-PARTY-NOTICES.md, by hand.
# The licence texts are written as shipped, except that an em-dash becomes `--` and a control byte other than tab,
# CR and LF is left out, so the repo's text check (tools/check-no-emdash.sh) passes.
param([string]$Out = "$PSScriptRoot\..\..\THIRD-PARTY-CRATES.md")
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("fb-notices-" + [guid]::NewGuid().ToString('N') + ".md")
try {
  & cargo about generate --locked `
    -c "$root\tools\notices\about.toml" `
    -m "$root\crates\fb\Cargo.toml" `
    -o $tmp `
    "$root\tools\notices\about.hbs"
  if ($LASTEXITCODE -ne 0) { throw "cargo about failed ($LASTEXITCODE)" }
  $text = [IO.File]::ReadAllText($tmp)
  $text = $text.Replace([string][char]0x2014, '--')
  $text = [regex]::Replace($text, '[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]', '')
  # LF line ends, no trailing spaces, one newline at the end.
  $lines = ($text -replace "`r`n", "`n") -split "`n" | ForEach-Object { $_.TrimEnd() }
  $text = (($lines -join "`n").TrimEnd()) + "`n"
  [IO.File]::WriteAllText($Out, $text, (New-Object System.Text.UTF8Encoding $false))
  "OK wrote $Out"
} finally {
  if (Test-Path $tmp) { Remove-Item $tmp }
}
