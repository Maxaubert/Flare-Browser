# Fetches the pinned whisper.cpp release, checks it, and puts the speech engine's files (dictation in the chat) into
# crates/fb-dictation/bundled/x64 (never committed: .gitignore). The same hashes are in crates/fb-dictation/src/engine.rs,
# which checks the files again before they are used. Written after Flare's tools/fetch-whisper.ps1.
param([string]$Out = "$PSScriptRoot\..\crates\fb-dictation\bundled\x64")
$ErrorActionPreference = 'Stop'
$url = 'https://github.com/ggml-org/whisper.cpp/releases/download/b5130/whisper-bin-x64.zip'
$zipHash = 'f9ec6c52a2e949b62ab51fa21d0d497958f9e41c3010c157c4e42932d5316f3c'
$want = [ordered]@{
  'parakeet-cli.exe' = '8de0c0805272b17d779aa2a0a12d4e6e99b076d3843e12da54ee5ae7fe00c829'
  'parakeet.dll' = 'fac30f11a9ed424e7897ed02c7186377ff7201bc9bc59bc5e025c84d296cd367'
  'ggml.dll' = 'c6e88687d6aa0238f2e834a87958f38d2dc96075a6a7bf6fb8b9cd728a0faed2'
  'ggml-base.dll' = 'a5241b52206f61c9dfd6f0f53a8ef19076f9528ead2db1e039a66d7e03817bfc'
  'ggml-cpu-alderlake.dll' = '5a5b11dcd38e321b13f85c95414940db9eab1132be3da6342f03dfb1d8e51bd5'
  'ggml-cpu-cannonlake.dll' = '2c858781450b52eda95c381232cc65c9e19cbf621cc7b254d8c44fdbab77791e'
  'ggml-cpu-cascadelake.dll' = 'ddf49bb749b34800afcb3d6224544966a05c5d00f1d0b6565bee9f3b010dd53c'
  'ggml-cpu-haswell.dll' = '6b772e094b8976e22b4c043be86a1a8deda4b50511dc803a693b652c51b24944'
  'ggml-cpu-icelake.dll' = 'bbd87ea5920edc401054848071ad2ef8c96bbf8007c4e4cd0ea82ba9b9e3bd10'
  'ggml-cpu-sandybridge.dll' = 'de2ad5f84c7dfa557d515b3678d6452ce0216590268b2ca79cc537fe87cf239d'
  'ggml-cpu-skylakex.dll' = '9fa3f9d984ca42d568181dd345072299db2978b328800343218c2c7f000b7152'
  'ggml-cpu-sse42.dll' = '740fc769ef433985dfdb24a609a42d5acf188abda52287a4d89b89b567507c19'
  'ggml-cpu-x64.dll' = '43ccf32b9b70aa4c47d0a12ac2ed3c241e0045571acdad565ecd9d1f99ffc08b'
}
# Microsoft's C++ runtime, which the engine needs and the release has not: from this Windows, signed by Microsoft.
$runtime = 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll', 'vcomp140.dll'
$license = 'LICENSE-whisper.cpp.txt'
function Hash($p) { (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLower() }
$right = @($want.Keys | Where-Object { $p = Join-Path $Out $_; (Test-Path $p) -and (Hash $p) -eq $want[$_] })
if ($right.Count -eq $want.Count -and -not (@($runtime) + $license | Where-Object { -not (Test-Path (Join-Path $Out $_)) })) {
  'OK the speech engine is already in place'
  exit 0
}
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("fb-speech-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  $zip = Join-Path $tmp 'whisper.zip'
  Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
  if ((Hash $zip) -ne $zipHash) { throw 'the zip''s hash differs' }
  Expand-Archive -Path $zip -DestinationPath (Join-Path $tmp 'x')
  New-Item -ItemType Directory -Force -Path $Out | Out-Null
  foreach ($f in $want.Keys) {
    $p = Join-Path $tmp "x\Release\$f"
    if ((Hash $p) -ne $want[$f]) { throw "$f's hash differs" }
    Copy-Item -LiteralPath $p -Destination $Out -Force
  }
  foreach ($f in $runtime) {
    $p = Join-Path $env:SystemRoot "System32\$f"
    $s = Get-AuthenticodeSignature -LiteralPath $p
    if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') { throw "$f is not signed by Microsoft" }
    Copy-Item -LiteralPath $p -Destination $Out -Force
  }
  Copy-Item "$PSScriptRoot\..\crates\fb-dictation\$license" -Destination $Out -Force
  "OK the speech engine: $($want.Count) files and the runtime"
} finally { Remove-Item -Recurse -Force $tmp }
