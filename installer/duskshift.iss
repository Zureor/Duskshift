; Build: cargo build --release, then ISCC installer\duskshift.iss -> dist\DuskShift-Setup-<version>.exe
#define Exe "..\target\release\duskshift.exe"
#define AppVer GetStringFileInfo(Exe, "ProductVersion")

[Setup]
AppId={{6C2B1E0A-5D7F-4E2B-9A61-3F0D8C4B7E15}
AppName=DuskShift
AppVersion={#AppVer}
AppPublisher=DuskShift
DefaultDirName={autopf}\DuskShift
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=DuskShift-Setup-{#AppVer}
SetupIconFile=..\assets\duskshift.ico
UninstallDisplayIcon={app}\duskshift.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\DuskShift"; Filename: "{app}\duskshift.exe"
Name: "{autodesktop}\DuskShift"; Filename: "{app}\duskshift.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\duskshift.exe"; Description: "Start DuskShift"; Flags: nowait postinstall

[UninstallRun]
; Stop the tray and settings panel so the exe can be removed, then put back the refresh rate and
; Energy Saver setting if On the go was on (after the stop, or the tray would force them again),
; then drop the autostart entry.
Filename: "taskkill.exe"; Parameters: "/f /im duskshift.exe"; Flags: runhidden; RunOnceId: "StopApp"
Filename: "{app}\duskshift.exe"; Parameters: "--restore-on-the-go"; Flags: runhidden waituntilterminated; RunOnceId: "RestoreOnTheGo"
Filename: "reg.exe"; Parameters: "delete HKCU\Software\Microsoft\Windows\CurrentVersion\Run /v DuskShift /f"; Flags: runhidden; RunOnceId: "DropAutostart"

[Code]
// Upgrading over a running copy: stop it first so the exe can be replaced.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var Code: Integer;
begin
  Exec('taskkill.exe', '/f /im duskshift.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
