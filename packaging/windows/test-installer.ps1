# Try the Windows installer the way a person (and the app's own updater) would use it.
#   pwsh packaging\windows\test-installer.ps1 -Setup dist\MOHAN-<version>-windows-setup.exe -Version <version>
#
#  1. install without windows, with the "update automatically" option on
#  2. start MOHAN and wait until its own server answers
#  3. end the app abruptly and check the server and its database stop by themselves
#  4. offer the app a "newer version" from a local copy of the update feed and check that it downloads it,
#     verifies it, runs the installer and opens again
#  5. a damaged download must be refused
#  6. uninstall; the data folder must be kept
#
# This installs into the current account (%LOCALAPPDATA%\Programs\MOHAN) - meant for a throw-away machine.
param(
  [Parameter(Mandatory)][string]$Setup,
  [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = 'Stop'
$Setup  = (Resolve-Path $Setup).Path
$Root   = (Resolve-Path "$PSScriptRoot\..\..").Path
$Inst   = Join-Path $env:LOCALAPPDATA 'Programs\MOHAN'
$Data   = Join-Path $env:LOCALAPPDATA 'MOHAN'
$Exe    = Join-Path $Inst 'MOHAN.exe'
$Health = 'http://127.0.0.1:4310/v1/health'
$Link   = Join-Path ([Environment]::GetFolderPath('Programs')) 'MOHAN.lnk'
$Feed   = $null

function Say($t) { Write-Host "`n== $t" }
function Fail($t) {
  Write-Host "`nFAILED: $t" -ForegroundColor Red
  $log = Join-Path $Data 'logs\server.log'
  if (Test-Path $log) { Write-Host '--- server log'; Get-Content $log -Tail 40 }
  Get-Process MOHAN, mohan-server, postgres -ErrorAction SilentlyContinue | Format-Table Id, ProcessName, StartTime | Out-String | Write-Host
  if ($Feed) { Stop-Process -Id $Feed.Id -Force -ErrorAction SilentlyContinue }
  exit 1
}
function Test-Health {
  try { $r = Invoke-WebRequest $Health -UseBasicParsing -TimeoutSec 3; return $r.StatusCode -eq 200 } catch { return $false }
}
function Wait-Health([int]$seconds) {
  for ($i = 0; $i -lt $seconds; $i++) { if (Test-Health) { return $true }; Start-Sleep 1 }
  return $false
}
# Run a program and return its exit code. (Start-Process -Wait would also wait for everything the program
# starts, and the updater starts the installer, which opens MOHAN again.)
function Run($file, $argList, $outFile, $errFile) {
  $p = Start-Process $file -ArgumentList $argList -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
  $null = $p.Handle
  if (-not $p.WaitForExit(300000)) { Fail "$file did not finish" }
  return $p.ExitCode
}
# MOHAN's server, and the PostgreSQL it runs (not a PostgreSQL that Windows itself may have installed).
function Get-ServerProcesses {
  Get-Process mohan-server, postgres -ErrorAction SilentlyContinue |
    Where-Object { $_.ProcessName -eq 'mohan-server' -or -not "$($_.Path)".StartsWith($env:ProgramFiles) }
}
function Wait-Stopped([int]$seconds) {
  for ($i = 0; $i -lt $seconds; $i++) {
    if (-not (Get-ServerProcesses) -and -not (Test-Health)) { return $true }
    Start-Sleep 1
  }
  return $false
}

Say '1. Install without windows, update option on'
$out = Join-Path $env:TEMP 'mohan-out.txt'
$err = Join-Path $env:TEMP 'mohan-err.txt'
$code = Run $Setup @('/S', '/AUTOUPDATE=on') $out $err
if ($code -ne 0) { Fail "the installer ended with code $code" }
foreach ($f in 'MOHAN.exe', 'mohan-server.exe', 'mohan.ico', 'Uninstall.exe') {
  if (-not (Test-Path (Join-Path $Inst $f))) { Fail "$f was not installed" }
}
if (-not (Test-Path $Link)) { Fail 'no Start menu shortcut' }
$reg = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MOHAN'
if ($reg.DisplayVersion -ne $Version) { Fail "Windows lists version '$($reg.DisplayVersion)', expected $Version" }
$choice = "$(Get-Content (Join-Path $Data 'auto-update') -Raw)".Trim()
if ($choice -ne 'on') { Fail "the update choice is '$choice', expected 'on'" }
$null = Run $Exe @('--version') $out $err
$got = "$(Get-Content $out -Raw)".Trim()
if ($got -ne "MOHAN $Version") { Fail "--version said '$got', expected 'MOHAN $Version'" }
Write-Host "$got installed in $Inst; update choice: $choice"

Say '2. Start MOHAN; its server should answer (the first start downloads PostgreSQL once)'
Start-Process $Exe
if (-not (Wait-Health 600)) { Fail 'the server did not answer' }
$h = (Invoke-WebRequest $Health -UseBasicParsing).Content
Write-Host $h
if ($h -notmatch '"embedded"') { Fail 'the server is not using its own database' }
if (-not (Test-Path (Join-Path $Data 'postgres'))) { Fail "the database is not in the app's data folder" }

Say '3. End the app abruptly; the server and database should stop by themselves'
Stop-Process -Name MOHAN -Force
if (-not (Wait-Stopped 90)) { Fail 'the server kept running after the app closed' }
Write-Host 'stopped'

Say '4. Update: offer version 99.0.0 from a local feed'
$feedDir = Join-Path $env:TEMP 'mohan-feed'
Remove-Item $feedDir -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $feedDir | Out-Null
Copy-Item $Setup (Join-Path $feedDir 'MOHAN-99.0.0-windows-setup.exe')
python "$Root\packaging\make-feed.py" 99.0.0 $feedDir | Out-File (Join-Path $feedDir 'latest.json') -Encoding ascii
$Feed = Start-Process python -ArgumentList '-m', 'http.server', '8799', '--bind', '127.0.0.1' -WorkingDirectory $feedDir -PassThru -WindowStyle Hidden
Start-Sleep 2
$env:MOHAN_UPDATE_URL = 'http://127.0.0.1:8799'
Remove-Item $Link                                  # comes back when the installer runs again
$code = Run $Exe @('--update') $out $err
Get-Content $out, $err -ErrorAction SilentlyContinue | Write-Host
if ($code -ne 0) { Fail "--update ended with code $code" }
Start-Sleep 20                                     # the installer runs, MOHAN reopens (and retries once, see below)
if (-not (Wait-Health 240)) { Fail 'the updated app did not start' }
if (-not (Test-Path $Link)) { Fail 'the installer did not run (no Start menu shortcut)' }
if (-not (Get-Process MOHAN -ErrorAction SilentlyContinue)) { Fail 'MOHAN was not opened again after the update' }
# The pretend version 99.0.0 is really this same version, so with automatic updates on MOHAN tries once more
# when it reopens and then leaves it: one or two attempts are both right here.
$ready = "$(Get-Content (Join-Path $Data 'updates\ready.json') -Raw)"
if ($ready -notmatch '"attempts":[12]') { Fail "the update was not recorded: $ready" }
if ("$(Get-Content (Join-Path $Data 'auto-update') -Raw)".Trim() -ne 'on') { Fail 'the update changed the update choice' }
Write-Host 'installed and running again'

Say '5. A damaged download must be refused'
Stop-Process -Name MOHAN -Force
if (-not (Wait-Stopped 90)) { Fail 'the server kept running after the app closed' }
Add-Content (Join-Path $feedDir 'MOHAN-99.0.0-windows-setup.exe') 'x' -NoNewline
Remove-Item $Link
$out2 = Join-Path $env:TEMP 'mohan-out2.txt'
$err2 = Join-Path $env:TEMP 'mohan-err2.txt'
$code = Run $Exe @('--update') $out2 $err2
$msg = "$(Get-Content $err2 -Raw)"
if ($code -eq 0) { Fail 'a damaged download was accepted' }
if ($msg -notmatch 'checksum') { Fail "unexpected error: $msg" }
Start-Sleep 5
if (Test-Path $Link) { Fail 'the installer ran for a damaged download' }
Write-Host "refused: $($msg.Trim())"
Stop-Process -Id $Feed.Id -Force -ErrorAction SilentlyContinue
$Feed = $null

Say '6. Uninstall; the data stays'
$code = Run (Join-Path $Inst 'Uninstall.exe') @('/S', "_?=$Inst") $out2 $err2
if ($code -ne 0) { Fail "the uninstaller ended with code $code" }
if (Test-Path $Exe) { Fail 'MOHAN.exe is still there' }
if (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MOHAN') { Fail 'Windows still lists MOHAN' }
if (-not (Test-Path (Join-Path $Data 'postgres'))) { Fail 'the data folder was removed' }
Write-Host 'removed; data kept'

Write-Host "`nALL CHECKS PASSED (MOHAN $Version, Windows)"
