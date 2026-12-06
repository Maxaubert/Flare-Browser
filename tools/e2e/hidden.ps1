# Runs fb-e2e on a desktop of its own (PR 16), so scenarios that need the window to take the keys for real
# (Needs::HiddenDesktop, the app's --e2e-focus) can run without ever touching the person's screen. The desktop is
# never switched to; the app and its engine processes inherit it. The runner's output goes to a file that this
# script follows, and its exit code is the runner's.
#
# Usage: pwsh tools/e2e/hidden.ps1 <path to fb-e2e.exe> --exe <path to FlareBrowser.exe> [runner args...]
param(
    [Parameter(Mandatory = $true, Position = 0)] [string] $Runner,
    [Parameter(ValueFromRemainingArguments = $true)] [string[]] $RunnerArgs
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Resolve-Path (Join-Path $here '..\..')
$log = Join-Path ([IO.Path]::GetTempPath()) ("fb-e2e-hidden-{0}.log" -f $PID)
Set-Content -Path $log -Value '' -NoNewline

function Quote([string] $a) {
    if ($a -match '[\s"]') { '"' + $a.Replace('"', '\"') + '"' } else { $a }
}
$inner = (@($Runner) + $RunnerArgs | ForEach-Object { Quote $_ }) -join ' '
$cmd = 'cmd.exe /d /c "' + $inner + ' > ' + (Quote $log) + ' 2>&1"'

$job = Start-ThreadJob -ScriptBlock {
    param($cs, $desk, $cmd, $root)
    Add-Type -Path $cs
    [FbHiddenDesktop]::Run($desk, $cmd, $root)
} -ArgumentList (Join-Path $here 'HiddenDesktop.cs'), ("fb-e2e-{0}" -f $PID), $cmd, "$root"

# Follow the log while the runner works.
$at = 0
while ($true) {
    $done = $job.State -ne 'Running' -and $job.State -ne 'NotStarted'
    $size = (Get-Item $log).Length
    if ($size -gt $at) {
        $fs = [IO.File]::Open($log, 'Open', 'Read', 'ReadWrite')
        $fs.Seek($at, 'Begin') | Out-Null
        $buf = New-Object byte[] ($size - $at)
        $n = $fs.Read($buf, 0, $buf.Length)
        $fs.Close()
        $at += $n
        [Console]::Out.Write([Text.Encoding]::UTF8.GetString($buf, 0, $n))
    }
    if ($done) { break }
    Start-Sleep -Milliseconds 250
}
$code = Receive-Job $job -Wait -AutoRemoveJob
Remove-Item $log -ErrorAction SilentlyContinue
exit [int]$code
