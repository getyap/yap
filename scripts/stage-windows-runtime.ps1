# The prebuilt ONNX library uses the shared MSVC runtime. Install it app-local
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
