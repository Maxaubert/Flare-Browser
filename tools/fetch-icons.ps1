# Fetches the icon sets a tile's icon is picked from (docs/tiles.md), checks each package's SHA-256, and packs them into
# crates/fb/bundled/icons.pack (never committed: .gitignore). The build puts that file in the exe; without it the picker says
# that there are no icons. The logos are their owners' trademarks: they stay out of the repo.
param([string]$Out = "$PSScriptRoot\..\crates\fb\bundled\icons.pack")
$ErrorActionPreference = 'Stop'
$sets = @(
  @{ name = 'simple'; url = 'https://registry.npmjs.org/simple-icons/-/simple-icons-16.42.0.tgz'; sha = '8f67a6ef3e7917bdc9cc72e8552eec07ffb5aeb3403e54e27134d17167301171' }
  @{ name = 'lucide'; url = 'https://registry.npmjs.org/lucide-static/-/lucide-static-1.96.0.tgz'; sha = '55faf332b704730797ac13af8158324f35ac6e700076f9850c537d342a21ee58' }
  @{ name = 'lobe'; url = 'https://registry.npmjs.org/@lobehub/icons-static-svg/-/icons-static-svg-1.107.0.tgz'; sha = 'c3f6dd8001621c8e576f2b718cb0a2cea5ea988118b17b80d6a9fc95ee4ab225' }
)
$pack = Join-Path $PSScriptRoot 'icons\pack.mjs'
# What it was made from: the packages and the script.
$of = (($sets | ForEach-Object { $_.sha }) + (Get-FileHash $pack -Algorithm SHA256).Hash.ToLower()) -join ' '
$mark = "$Out.from"
if ((Test-Path $Out) -and (Test-Path $mark) -and ((Get-Content $mark -Raw).Trim() -eq $of)) { 'OK icons.pack is already in place'; exit 0 }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("fb-icons-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  foreach ($s in $sets) {
    $tgz = Join-Path $tmp "$($s.name).tgz"
    Invoke-WebRequest -Uri $s.url -OutFile $tgz -UseBasicParsing
    if ((Get-FileHash $tgz -Algorithm SHA256).Hash.ToLower() -ne $s.sha) { throw "$($s.name): the package's hash differs" }
    $to = Join-Path $tmp $s.name
    New-Item -ItemType Directory -Path $to | Out-Null
    # Windows' own tar: another one on the PATH reads "C:" as a host.
    & "$env:SystemRoot\System32\tar.exe" -xzf $tgz -C $to
    if ($LASTEXITCODE -ne 0) { throw "$($s.name): cannot unpack" }
    "OK $($s.name)"
  }
  New-Item -ItemType Directory -Force -Path (Split-Path $Out) | Out-Null
  & node $pack $tmp $Out
  if ($LASTEXITCODE -ne 0) { throw 'cannot pack the icons' }
  Set-Content -Path $mark -Value $of
} finally { Remove-Item -Recurse -Force $tmp }
