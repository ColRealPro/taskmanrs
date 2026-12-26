# Installs, updates and removes the app for real. Meant for a throwaway machine, such as the one
# the release is built on: it changes what Ctrl+Shift+Esc opens while it runs.
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Only for CI: this installs the app and replaces Task Manager.' }

$setup = "$PSScriptRoot\..\target\release\TaskManRs-Setup.exe"
$dir = "$env:ProgramFiles\TaskManRs"
$exe = "$dir\taskmanrs.exe"
$ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
$apps = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
$link = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\TaskManRs.lnk"

function Check($what, $ok) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}
function Invoke-Setup($file, $more) {
    $p = Start-Process $file (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $more) -PassThru -Wait
    Check "$(Split-Path $file -Leaf) $more" ($p.ExitCode -eq 0)
}
function Get-Redirect { (Get-ItemProperty $ifeo -ErrorAction Ignore).Debugger }

Invoke-Setup $setup @()
Check 'the app is there' (Test-Path $exe)
Check 'the Start menu has it' (Test-Path $link)
Check 'Task Manager is not replaced unless asked' (-not (Get-Redirect))

# As left by "Replace Task Manager" in an app that was never installed.
New-Item "$apps\TaskManRs" -Force | Out-Null
Invoke-Setup $setup @('/TASKS=replace')
Check 'Task Manager is replaced' ((Get-Redirect) -eq "`"$exe`"")
Check 'it is listed once under Installed apps' (@(Get-ChildItem $apps | Where-Object PSChildName -like 'TaskManRs*').Count -eq 1)
$p = Start-Process "$env:windir\System32\taskmgr.exe" -PassThru
Start-Sleep 3
Check 'taskmgr.exe opens the app' (Get-Process taskmanrs -ErrorAction Ignore)

# The app is open now.
Invoke-Setup $setup @()
Check 'an update closes the open app' (-not (Get-Process taskmanrs -ErrorAction Ignore))
Check 'an update keeps Task Manager replaced' ((Get-Redirect) -eq "`"$exe`"")

# An antivirus took the app away: removing it must still bring Task Manager back.
Remove-Item $exe
Invoke-Setup "$dir\unins000.exe" @()
for ($i = 0; $i -lt 50 -and (Test-Path $dir); $i++) { Start-Sleep -Milliseconds 200 }
Check 'Task Manager is back' (-not (Test-Path $ifeo))
Check 'nothing is left' (-not (Test-Path $dir) -and -not (Test-Path $link) -and -not (Get-ChildItem $apps | Where-Object PSChildName -like 'TaskManRs*'))
