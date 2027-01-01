# Installs the finished program, updates it, and removes it again. Only for the machines of GitHub: it takes away a FindR that
# is installed.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This would remove the FindR of this PC.' }

$place = "$env:ProgramFiles\FindR\findr.exe"
$apps = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\FindR'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$link = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\FindR.lnk"
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value

function Assert-That([bool]$Good, [string]$What) {
    if (-not $Good) { throw "Not true: $What" }
    "ok: $What"
}
function Invoke-FindR([string]$File, [string]$Words) {
    $p = Start-Process $File -ArgumentList $Words -PassThru
    if (-not $p.WaitForExit(60000)) { $p.Kill(); throw "'findr $Words' did not end" }
    Assert-That ($p.ExitCode -eq 0) "'findr $($Words.Split(' ')[0])' ended with $($p.ExitCode)"
}

Invoke-FindR $Exe "install $sid"
Assert-That ((Get-Service FindR).Status -eq 'Running') 'the service runs'
Assert-That ((Get-FileHash $Exe).Hash -eq (Get-FileHash $place).Hash) 'the program is in its place'
Assert-That ((Get-ItemProperty $apps).DisplayVersion -eq (Get-Item $place).VersionInfo.ProductVersion) 'the version is in the list of apps'
Assert-That (Test-Path $link) 'it is in the start menu'

# the window without a window: it must read the drives through the service and stay
$app = Start-Process $place -ArgumentList '--hidden' -PassThru
$drive = "$env:SystemDrive\"
for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Seconds 1
    $app.Refresh()
    if ($app.HasExited) { throw "the app ended with $($app.ExitCode)" }
    if ($app.PrivateMemorySize64 -gt 20MB) { break }
}
"memory {0:N0} MB after {1} s, {2} holds {3:N0} GB" -f ($app.PrivateMemorySize64 / 1MB), $i, $drive, ((Get-PSDrive $drive[0]).Used / 1GB)
Assert-That ($app.PrivateMemorySize64 -gt 20MB) 'the app has read the names'

Invoke-FindR $Exe "install $sid"
Assert-That ((Get-Service FindR).Status -eq 'Running') 'the service runs after an update'
if (-not (Test-Path $run)) { New-Item $run | Out-Null }
Set-ItemProperty $run FindR "`"$place`" --hidden"

Invoke-FindR $place 'uninstall'
Start-Sleep -Seconds 2
Assert-That (-not (Get-Service FindR -ErrorAction SilentlyContinue)) 'the service is gone'
Assert-That (-not (Test-Path $place)) 'the program is gone'
Assert-That (-not (Test-Path (Split-Path $place))) "its folder is gone $(Get-ChildItem (Split-Path $place) -ErrorAction SilentlyContinue)"
Assert-That (-not (Test-Path $apps)) 'it is not in the list of apps'
Assert-That (-not (Test-Path $link)) 'it is not in the start menu'
Assert-That ($null -eq (Get-ItemProperty $run).FindR) 'it does not start with Windows'

Invoke-FindR $Exe "install $sid"
$later = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager').PendingFileRenameOperations
Assert-That (-not ($later -like '*Program Files\FindR*findr.exe')) 'a new FindR would survive the next start of Windows'
Invoke-FindR $place 'uninstall'
