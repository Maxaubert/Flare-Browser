# Builds the setup program (docs/installer.md) into target\installer. It never starts it, and it writes nothing outside
# the output folder.
#
#   pwsh -NoProfile -File tools/build-installer.ps1
#   pwsh -NoProfile -File tools/build-installer.ps1 -NoBuild -From <folder with a release build> -Out <folder>
param(
    [switch]$NoBuild,
    [string]$From,
    [string]$Out,
    [string]$Iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..").Path
Set-Location $repo
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
if (-not $From) { $From = Join-Path $target 'release' }
if (-not $Out) { $Out = Join-Path $target 'installer' }
if (-not (Test-Path $Iscc)) { throw "Inno Setup's compiler is not at $Iscc (give -Iscc)" }
if ((Get-Content Cargo.toml -Raw) -notmatch '(?m)^\[workspace\.package\]\s+version = "(\d+\.\d+\.\d+)"') {
    throw 'no version in Cargo.toml'
}
$version = $Matches[1]

if (-not $NoBuild) {
    & "$PSScriptRoot\fetch-conpty.ps1"
    & "$PSScriptRoot\fetch-speech.ps1"
    & "$PSScriptRoot\fetch-icons.ps1"
    cargo build --release --locked -p fb
    if ($LASTEXITCODE) { throw 'the build failed' }
}

# Exactly these files, from an empty folder: nothing else of the build folder is ever shipped.
$stage = Join-Path $Out 'stage'
if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null
$files = 'FlareBrowser.exe', 'fb-claude.exe', 'conpty.dll', 'OpenConsole.exe', 'THIRD-PARTY-NOTICES.md', 'THIRD-PARTY-CRATES.md' |
    ForEach-Object { Join-Path $From $_ }
$files += Join-Path $repo 'LICENSE'
foreach ($f in $files) {
    if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing: $f" }
    Copy-Item -LiteralPath $f -Destination $stage
}
# Dictation's engine, with the runtime it needs: the files the script fetches, and no other.
$speech = Join-Path $From 'speech'
if (-not (Test-Path (Join-Path $speech 'parakeet-cli.exe'))) { throw "missing: $speech (run tools\fetch-speech.ps1 and build)" }
New-Item -ItemType Directory -Path (Join-Path $stage 'speech') | Out-Null
foreach ($f in Get-ChildItem -LiteralPath (Join-Path $repo 'crates\fb-dictation\bundled\x64') -File) {
    Copy-Item -LiteralPath (Join-Path $speech $f.Name) -Destination (Join-Path $stage 'speech')
}
# A clean Windows has no Visual C++ runtime (.cargo/config.toml builds it in).
foreach ($name in 'FlareBrowser.exe', 'fb-claude.exe') {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $stage $name)))
    if ($text -match '(?i)VCRUNTIME140') { throw "$name needs the Visual C++ runtime" }
}
$built = (Get-Item (Join-Path $stage 'FlareBrowser.exe')).VersionInfo.ProductVersion
if ($built -and -not $built.StartsWith($version)) { throw "FlareBrowser.exe is version $built, not $version" }
# Git's bash, not the one of WSL that may come first in PATH.
$bash = Join-Path (git --exec-path) '..\..\..\bin\bash.exe'
& $bash tools/check-no-lists.sh ($stage -replace '\\', '/')
if ($LASTEXITCODE) { throw 'a filter list is in the setup' }

& $Iscc /Qp "/DAppVersion=$version" "/DStage=$stage" "/O$Out" installer\FlareBrowser.iss
if ($LASTEXITCODE) { throw 'the setup did not compile' }
$setup = Join-Path $Out "FlareBrowser-Setup-x64-$version.exe"
'{0}: {1:N1} MB, SHA-256 {2}' -f $setup, ((Get-Item $setup).Length / 1MB), (Get-FileHash $setup -Algorithm SHA256).Hash
