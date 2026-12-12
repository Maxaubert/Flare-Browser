# Runs fb-e2e on a desktop of its own (PR 16), so scenarios that need the window to take the keys for real
# (Needs::HiddenDesktop, the app's --e2e-focus) can run without ever touching the person's screen. The desktop is
# never switched to; the app and its engine processes inherit it. The runner's output goes to a file that this
# script follows, and its exit code is the runner's. A runner that passes the time limit is ended with its job
# (every process under it) and the script exits with 124.
#
# Usage: pwsh tools/e2e/hidden.ps1 [-TimeoutMinutes 60] <path to fb-e2e.exe> --exe <path to FlareBrowser.exe>
#        [runner args...]
param(
    [int] $TimeoutMinutes = 60,
    [Parameter(Mandatory = $true, Position = 0)] [string] $Runner,
    [Parameter(ValueFromRemainingArguments = $true)] [string[]] $RunnerArgs
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Resolve-Path (Join-Path $here '..\..')
$log = Join-Path ([IO.Path]::GetTempPath()) ("fb-e2e-hidden-{0}.log" -f $PID)
$job = $null

function Quote([string] $a) {
    if ($a -match '[\s"]') { '"' + $a.Replace('"', '\"') + '"' } else { $a }
}

try {
    Set-Content -Path $log -Value '' -NoNewline
    $inner = (@($Runner) + $RunnerArgs | ForEach-Object { Quote $_ }) -join ' '
    $cmd = 'cmd.exe /d /c "' + $inner + ' > ' + (Quote $log) + ' 2>&1"'
    $limitMs = [uint32]([Math]::Min([double]$TimeoutMinutes * 60000, [double][uint32]::MaxValue - 1))

    $job = Start-ThreadJob -ScriptBlock {
        param($cs, $desk, $cmd, $root, $limitMs)
        Add-Type -Path $cs
        [FbHiddenDesktop]::Run($desk, $cmd, $root, $limitMs)
    } -ArgumentList (Join-Path $here 'HiddenDesktop.cs'), ("fb-e2e-{0}" -f $PID), $cmd, "$root", $limitMs

    # Follow the log while the runner works.
    $at = 0
    while ($true) {
        $done = $job.State -ne 'Running' -and $job.State -ne 'NotStarted'
        $size = (Get-Item $log).Length
        if ($size -gt $at) {
            $fs = [IO.File]::Open($log, 'Open', 'Read', 'ReadWrite')
            try {
                $fs.Seek($at, 'Begin') | Out-Null
                $buf = New-Object byte[] ($size - $at)
                $n = $fs.Read($buf, 0, $buf.Length)
            } finally {
                $fs.Close()
            }
            $at += $n
            [Console]::Out.Write([Text.Encoding]::UTF8.GetString($buf, 0, $n))
        }
        if ($done) { break }
        Start-Sleep -Milliseconds 250
    }
    $code = Receive-Job $job -Wait
    if ([int]$code -eq 124) {
        Write-Host "hidden.ps1: the runner passed $TimeoutMinutes minutes and was ended"
    }
    exit [int]$code
} finally {
    if ($job) { Remove-Job $job -Force -ErrorAction SilentlyContinue }
    Remove-Item $log -ErrorAction SilentlyContinue
}
