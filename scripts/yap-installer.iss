; Yap Windows Installer Script (Inno Setup 6)
; Build with:
;   ./scripts/stage-windows-runtime.ps1
;   iscc /DAppVersion=0.4.0 scripts\yap-installer.iss

#ifndef AppVersion
  #define AppVersion "0.9.0"
#endif

#define AppName "Yap"
#define AppPublisher "Yap"
#define AppURL "https://github.com/getyap/yap"
#define AppExeName "yap.exe"
#define AppMutexName "Local\io.github.mohiwalla.yap.single_instance"

[Setup]
AppId={{8E9F1C2A-6D4B-4A73-9C5E-31A0F6B2D8E4}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
AllowNoIcons=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=yap-v{#AppVersion}-windows-x64-setup
SetupIconFile=..\favicon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
CloseApplications=yes
CloseApplicationsFilter=*.exe
RestartApplications=yes
AppMutex={#AppMutexName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Launch {#AppName} at Windows startup"; GroupDescription: "Additional options:"; Flags: checkedonce

[Files]
Source: "..\windows\target\release\vcruntime140*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\windows\target\release\msvcp140*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\windows\target\release\concrt140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\ONNX-RUNTIME-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\windows\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\favicon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\windows\target\release\YapUI.exe"; DestDir: "{app}\ui"; Flags: ignoreversion

[InstallDelete]
; Remove legacy WinUI 3 / self-contained .NET payload from older installations.
Type: filesandordirs; Name: "{app}\ui\*"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\favicon.ico"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart
; Ensure uninstall removes any HKCU startup entry enabled later from Settings.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "{#AppName}"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Result := '';
  // Close any open YapUI companion window so {app}\ui\YapUI.exe is never locked during upgrades.
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM YapUI.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);

  if CheckForMutexes('{#AppMutexName}') then
  begin
    // Ask running Yap instance to close gracefully first, then force-close if needed
    // so upgrades never fail due to a locked yap.exe binary.
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#AppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(300);
    if CheckForMutexes('{#AppMutexName}') then
    begin
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#AppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Sleep(300);
    end;
  end;
end;
