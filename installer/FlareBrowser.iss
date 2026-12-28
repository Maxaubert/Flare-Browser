; The setup program of Flare Browser (Inno Setup 6.7), built by tools/build-installer.ps1. See docs/installer.md.
; It installs for this user only, never asks for admin rights, and tells Windows that the browser can open web links.
; It never makes it the default: that is the person's choice in Windows' settings. An uninstall keeps the profile.
; The names are the app's own (crates/fb-win/src/names.rs); a unit test compares them.
#define AppName "Flare Browser"
#define ExeName "FlareBrowser.exe"
#define ProgId "FlareBrowserURL"
#define ClientKey "FlareBrowser"
#define RunningMutex "Local\FlareBrowser.Running"
#define Aumid "com.flarebrowser.app"
#define RepoUrl "https://github.com/Maxaubert/Flare-Browser"
#ifndef AppVersion
  #error AppVersion is not given: run tools/build-installer.ps1
#endif
#ifndef Stage
  #error Stage is not given: run tools/build-installer.ps1
#endif
#define Client "Software\Clients\StartMenuInternet\" + ClientKey

[Setup]
; Never change the id: an update finds the installed copy by it.
AppId={{CAC00B65-E8E8-4ED7-B308-F763989E6F4C}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Maxaubert
AppPublisherURL={#RepoUrl}
VersionInfoVersion={#AppVersion}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
DefaultDirName={userpf}\{#ClientKey}
DisableDirPage=yes
DisableProgramGroupPage=yes
AppMutex={#RunningMutex}
RestartApplications=no
ChangesAssociations=yes
WizardStyle=modern
SetupIconFile=..\build\icon.ico
UninstallDisplayIcon={app}\{#ExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename=FlareBrowser-Setup-x64-{#AppVersion}

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#ExeName}"; AppUserModelID: "{#Aumid}"

[Run]
Filename: "{app}\{#ExeName}"; Description: "Start {#AppName}"; Flags: postinstall nowait skipifsilent

[UninstallRun]
; A copy that waits with no window (Stay ready after closing) ends before its files go.
Filename: "{app}\{#ExeName}"; Parameters: "--end-standby"; RunOnceId: "EndStandby"

[Code]
{ The same for an update: called before Setup looks for files in use. A browser with a window never ends for this
  (AppMutex asks for that one), and one that waits does not hold that mutex. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Exe: String;
  Code: Integer;
begin
  Result := '';
  Exe := ExpandConstant('{app}\{#ExeName}');
  if FileExists(Exe) then
    if Exec(Exe, '--end-standby', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code <> 0) then
      Result := '{#AppName} is still running. Close it, then try again.';
end;

[Registry]
; What opens a link. After --open-url nothing is read as a flag, whatever the link holds.
Root: HKCU; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueData: "{#AppName} link"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#ExeName},0"
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\shell\open\command"; ValueType: string; ValueData: """{app}\{#ExeName}"" --open-url ""%1"""
; The browser in Windows' list of browsers.
Root: HKCU; Subkey: "{#Client}"; ValueType: string; ValueData: "{#AppName}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#Client}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#ExeName},0"
Root: HKCU; Subkey: "{#Client}\shell\open\command"; ValueType: string; ValueData: """{app}\{#ExeName}"""
Root: HKCU; Subkey: "{#Client}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#AppName}"
Root: HKCU; Subkey: "{#Client}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A browser with vertical tabs, a terminal and ad blocking."
Root: HKCU; Subkey: "{#Client}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#ExeName},0"
Root: HKCU; Subkey: "{#Client}\Capabilities\Startmenu"; ValueType: string; ValueName: "StartMenuInternet"; ValueData: "{#ClientKey}"
Root: HKCU; Subkey: "{#Client}\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "{#ProgId}"
Root: HKCU; Subkey: "{#Client}\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "{#ProgId}"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppName}"; ValueData: "{#Client}\Capabilities"; Flags: uninsdeletevalue
