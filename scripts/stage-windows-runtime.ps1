# The on-demand ONNX Runtime DLL uses the shared MSVC runtime. Install it app-local
# so the per-user installer also works on PCs without Visual Studio or VC Redist.
$ErrorActionPreference = 'Stop'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Install the Visual Studio x64 C++ build tools.' }

$redist = Join-Path $vs 'VC\Redist\MSVC'
$crt = Get-ChildItem -Path "$redist\*\x64\Microsoft.VC*.CRT" -Directory |
    Where-Object { $_.Parent.Parent.Name -match '^\d+\.\d+\.\d+(\.\d+)?$' } |
    Sort-Object { [version]$_.Parent.Parent.Name } -Descending |
    Select-Object -First 1
if (!$crt) { throw 'Missing the x64 MSVC redistributable directory.' }

$dest = Join-Path $PSScriptRoot '..\windows\target\release'
New-Item -ItemType Directory -Path $dest -Force | Out-Null
foreach ($name in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll') {
    if (!(Test-Path (Join-Path $crt.FullName $name))) { throw "Missing $name in $crt" }
}
Copy-Item -Path "$($crt.FullName)\*.dll" -Destination $dest -Force

# Both workflows call this after building. Report installed file bytes separately
# from the compressed installer size emitted by ISCC.
$uiExe = Join-Path $PSScriptRoot '..\windows\target\release\YapUI.exe'
if (!(Test-Path $uiExe)) {
    $uiExe = Join-Path $PSScriptRoot '..\windows\YapUI\publish\YapUI.exe'
}
if (Test-Path $uiExe) {
    $uiItem = Get-Item $uiExe
    Write-Host ("YapUI installer payload: {0:N0} bytes across 1 file" -f $uiItem.Length)
    Write-Host ("  {0,12:N0}  {1}" -f $uiItem.Length, $uiItem.Name)
}
$appItem = Join-Path $PSScriptRoot '..\windows\target\release\yap.exe'
if (Test-Path $appItem) {
    $yapBytes = (Get-Item $appItem).Length
    $dllBytes = (Get-ChildItem -Path $dest -Filter '*.dll' -File | Where-Object {
        $_.Name -match '^(vcruntime140|msvcp140|concrt140).*\.dll$'
    } | Measure-Object -Property Length -Sum).Sum
    $uiBytes = if (Test-Path $uiExe) { (Get-Item $uiExe).Length } else { 0 }
    Write-Host ("Total unpacked payload (yap.exe + YapUI.exe + VC++ CRT): {0:N0} bytes ({1:N2} MB)" -f ($yapBytes + $uiBytes + $dllBytes), (($yapBytes + $uiBytes + $dllBytes) / 1MB))
}
