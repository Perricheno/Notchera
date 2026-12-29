; Notchera installer (Inno Setup 6.5+, for the PNG wizard image).
;
; Build after `cargo build -p poni --release`:
;   iscc /DAppVersion=0.2.0 installer\notchera.iss   -> dist\Notchera-Setup-0.2.0.exe
; The dictation helper is built first, in voice\ (cargo build --release): a
; separate GPL-3.0 program that goes beside the app with its licence.
;
; Per-user install: no admin rights and no UAC prompt. The app goes to
; %LOCALAPPDATA%\Programs\Notchera; settings and data in %APPDATA%\Notchera
; survive uninstalling (only the cache in %LOCALAPPDATA%\Notchera is removed).

#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#ifndef ExeSource
  #define ExeSource "..\target\release\notchera.exe"
#endif
#ifndef VoiceSource
  #define VoiceSource "..\voice\target\release\notchera-voice.exe"
#endif
#define AppName "Notchera"
#define AppPublisher "Perricheno"
#define AppExe "notchera.exe"

[Setup]
; Never change the AppId: upgrades and the uninstaller find the install by it.
AppId={{7CDD4B32-AFEC-4892-B8C9-BB6BB7B78C0B}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppCopyright=Copyright (C) 2026 {#AppPublisher}
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#AppName}
DisableDirPage=yes
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=Notchera-Setup-{#AppVersion}
SetupIconFile=..\assets\logo\notchera.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
; Setup picks the file closest to its image area.
WizardSmallImageFile=..\assets\logo\notchera-64.png,..\assets\logo\notchera-128.png
Compression=lzma2/max
SolidCompression=yes
; A running copy is asked to quit in PrepareToInstall; Restart Manager is the safety net.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
english.Autostart=Start with Windows
english.Startup=Startup:
russian.Autostart=Запускать вместе с Windows
russian.Startup=Автозапуск:

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"; GroupDescription: "{cm:Startup}"

[Files]
Source: "{#ExeSource}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
; Dictation's helper, its licence and where its source is (GPL-3.0).
Source: "{#VoiceSource}"; DestDir: "{app}"; DestName: "notchera-voice.exe"; Flags: ignoreversion
Source: "..\voice\LICENSE"; DestDir: "{app}"; DestName: "notchera-voice-LICENSE.txt"; Flags: ignoreversion
Source: "..\voice\SOURCE.txt"; DestDir: "{app}"; DestName: "notchera-voice-SOURCE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"

[Registry]
; Same value the app writes from its "Start with Windows" menu item (autostart.rs): the quoted exe path.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExe}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Make sure no copy is still running before its files are removed.
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#AppExe} /F"; Flags: runhidden waituntilterminated; RunOnceId: "StopNotchera"

[UninstallDelete]
; Cache and log only; settings and data in %APPDATA%\Notchera are kept.
Type: filesandordirs; Name: "{localappdata}\{#AppName}"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

{ Ask a running copy to quit (it saves its data on the way out); force it if it is still there after 3 s.
  By exe name, not window class: the island's class is shared with the app Notchera comes from. }
procedure StopApp();
var
  ResultCode: Integer;
begin
  { 128: no such process. }
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 128) then
    Exit;
  Sleep(3000);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#AppExe} /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopApp();
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  { Unticking "Start with Windows" on a reinstall turns it off, even if the app's menu turned it on. }
  if (CurStep = ssPostInstall) and not WizardIsTaskSelected('autostart') then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, '{#AppName}');
  { The old name's entry goes too, or the app's first start would take it over against the choice made here. }
  if CurStep = ssPostInstall then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'Poni');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  { Runs before [UninstallRun], so a running copy gets the chance to save and quit cleanly. }
  if CurUninstallStep = usUninstall then
    StopApp();
  { The app may have written the Run value itself; never leave it pointing at a removed exe. }
  if CurUninstallStep = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, '{#AppName}');
end;
