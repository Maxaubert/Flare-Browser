# Downloads the pinned i-slint-backend-winit crate from crates.io, checks its SHA-256 (the crates.io checksum), applies
# vendor/i-slint-backend-winit.patch and puts the result in vendor/run-tools-fetch-slint.ps1/ (never committed:
# .gitignore). Run it before the first cargo command: Cargo.toml's [patch.crates-io] points there. The folder's name is
# the hint that cargo's "failed to read" error shows on a fresh clone. See vendor/README.md.
$ErrorActionPreference = 'Stop'
$ver = '1.18.1'
$want = 'dae4fcf1b19e9cb109984d2af87d2b9485388c619265bff71dd523133888bee2'
$name = "i-slint-backend-winit-$ver"
$url = "https://static.crates.io/crates/i-slint-backend-winit/$name.crate"
$vendor = Join-Path (Split-Path $PSScriptRoot -Parent) 'vendor'
$patch = Join-Path $vendor 'i-slint-backend-winit.patch'
$dest = Join-Path $vendor 'run-tools-fetch-slint.ps1'
$crate = Join-Path $dest 'i-slint-backend-winit'
$stampFile = Join-Path $dest 'stamp'
$stamp = "$want $((Get-FileHash $patch -Algorithm SHA256).Hash.ToLower())"
# Already there, from this crate and this patch: nothing to fetch.
if ((Test-Path (Join-Path $crate 'Cargo.toml')) -and (Test-Path $stampFile) -and
    ((Get-Content $stampFile -Raw).Trim() -eq $stamp)) {
  'OK the patched Slint backend is already in place'
  exit 0
}
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("fb-slint-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  $pkg = Join-Path $tmp "$name.crate"
  Invoke-WebRequest -Uri $url -OutFile $pkg -UseBasicParsing -UserAgent 'fetch-slint'
  if ((Get-FileHash $pkg -Algorithm SHA256).Hash.ToLower() -ne $want) { throw 'crate hash differs' } else { 'OK crate' }
  # Windows' own tar: the one from Git reads "C:" as a host name. -m: the crate's files carry a fixed old date, and
  # cargo rebuilds a path crate by date, so a changed patch must give new dates.
  $tar = if ($env:SystemRoot) { Join-Path $env:SystemRoot 'System32\tar.exe' } else { 'tar' }
  & $tar -xzmf $pkg -C $tmp
  if ($LASTEXITCODE -ne 0) { throw 'tar failed' }
  $src = Join-Path $tmp $name
  # The ceiling keeps git from seeing a repository around the temp folder (it would skip the patch without a word).
  # --unidiff-zero: the patch quotes no context; the input is exact, it was hash-checked above.
  $env:GIT_CEILING_DIRECTORIES = $tmp
  git -C $src -c core.autocrlf=false apply --unidiff-zero $patch
  if ($LASTEXITCODE -ne 0) { throw 'the patch does not apply' } else { 'OK patch' }
  if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
  New-Item -ItemType Directory -Path $dest | Out-Null
  Move-Item $src $crate
  Set-Content -Path $stampFile -Value $stamp
} finally {
  Remove-Item Env:GIT_CEILING_DIRECTORIES -ErrorAction SilentlyContinue
  Remove-Item -Recurse -Force $tmp
}
