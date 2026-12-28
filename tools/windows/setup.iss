; The installer for Windows. tools/package-windows.sh gives this to Inno Setup 6:
;   ISCC /DVersion=0.2.3 /DFrom=FOLDER_WITH_THE_FILES /DTo=FOLDER /DIcon=graviton.ico tools\windows\setup.iss
;
; It installs for one user and needs no administrator: Graviton can only replace itself with a new version in a
; folder that it may write to. Settings and tabs are elsewhere and stay when it is removed, unless one says so.

#ifndef Data
  #define Data "{userappdata}\Graviton"
#endif
#define Site "https://github.com/ION-FX/Graviton"
#define Browser "Software\Clients\StartMenuInternet\Graviton"

[Setup]
; Never change this: it is how a new version finds the old one. src/shell/update.rs has it, too.
AppId={{6D1B6E0C-3C1F-4B52-9E0E-7C1C5A3B9F42}
AppName=Graviton
AppVersion={#Version}
AppVerName=Graviton {#Version}
AppPublisher=ION-FX
AppPublisherURL={#Site}
AppSupportURL={#Site}/issues
AppUpdatesURL={#Site}/releases
VersionInfoVersion={#Version}
UninstallDisplayName=Graviton
UninstallDisplayIcon={app}\graviton.exe
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Graviton
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.18362
SetupMutex=GravitonSetup
; A Graviton that runs is asked to close, and saves everything first.
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#To}
OutputBaseFilename=graviton-{#Version}-windows-x86_64-setup
#ifdef Icon
SetupIconFile={#Icon}
#endif

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "sv"; MessagesFile: "compiler:Languages\Swedish.isl"

[CustomMessages]
en.DefaultBrowser=Choose Graviton as the default browser in the settings of Windows
sv.DefaultBrowser=Välj Graviton som standardwebbläsare i Windows inställningar
en.About=A small web browser with its own engine
sv.About=En liten webbläsare med egen motor
en.Document=Web page
sv.Document=Webbsida
en.Running=Graviton is still running. Close it and try again.
sv.Running=Graviton är fortfarande igång. Stäng programmet och försök igen.
en.DeleteData=Do you also want to delete your settings, tabs, history, cookies and saved website data?%n%nThis cannot be undone. If you choose No, they are there again when you install Graviton the next time.
sv.DeleteData=Vill du också ta bort dina inställningar, flikar, historik, kakor och sparade webbplatsdata?%n%nDet går inte att ångra. Väljer du Nej finns allt kvar nästa gång du installerar Graviton.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; A newer program stays: Graviton may have updated itself since.
Source: "{#From}\graviton.exe"; DestDir: "{app}"; Flags: replacesameversion
Source: "{#From}\graviton-media.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#From}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#From}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#From}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#From}\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Graviton"; Filename: "{app}\graviton.exe"; Comment: "{cm:About}"
Name: "{userdesktop}\Graviton"; Filename: "{app}\graviton.exe"; Comment: "{cm:About}"; Tasks: desktopicon

[Registry]
; What Windows needs to offer Graviton as a browser. Choosing it is up to the user, in the settings.
; Links come after --url, which does not let them add other options.
Root: HKCU; Subkey: "Software\Classes\GravitonHTML"; ValueType: string; ValueData: "{cm:Document}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\GravitonHTML\DefaultIcon"; ValueType: string; ValueData: "{app}\graviton.exe,0"
Root: HKCU; Subkey: "Software\Classes\GravitonHTML\shell\open\command"; ValueType: string; ValueData: """{app}\graviton.exe"" --url ""%1"""
Root: HKCU; Subkey: "Software\Classes\GravitonURL"; ValueType: string; ValueData: "Graviton URL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\GravitonURL"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\GravitonURL\DefaultIcon"; ValueType: string; ValueData: "{app}\graviton.exe,0"
Root: HKCU; Subkey: "Software\Classes\GravitonURL\shell\open\command"; ValueType: string; ValueData: """{app}\graviton.exe"" --url ""%1"""
Root: HKCU; Subkey: "{#Browser}"; ValueType: string; ValueData: "Graviton"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#Browser}\DefaultIcon"; ValueType: string; ValueData: "{app}\graviton.exe,0"
Root: HKCU; Subkey: "{#Browser}\shell\open\command"; ValueType: string; ValueData: """{app}\graviton.exe"""
Root: HKCU; Subkey: "{#Browser}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Graviton"
Root: HKCU; Subkey: "{#Browser}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{cm:About}"
Root: HKCU; Subkey: "{#Browser}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\graviton.exe,0"
Root: HKCU; Subkey: "{#Browser}\Capabilities\StartMenu"; ValueType: string; ValueName: "StartMenuInternet"; ValueData: "Graviton"
Root: HKCU; Subkey: "{#Browser}\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "GravitonURL"
Root: HKCU; Subkey: "{#Browser}\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "GravitonURL"
Root: HKCU; Subkey: "{#Browser}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "GravitonHTML"
Root: HKCU; Subkey: "{#Browser}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "GravitonHTML"
Root: HKCU; Subkey: "{#Browser}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xhtml"; ValueData: "GravitonHTML"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Graviton"; ValueData: "{#Browser}\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\graviton.exe"; ValueType: string; ValueData: "{app}\graviton.exe"; Flags: uninsdeletekey

[Run]
Filename: "{app}\graviton.exe"; Description: "{cm:LaunchProgram,Graviton}"; Flags: nowait postinstall skipifsilent
Filename: "ms-settings:defaultapps?registeredAppUser=Graviton"; Description: "{cm:DefaultBrowser}"; Flags: shellexec nowait postinstall skipifsilent unchecked

[UninstallDelete]
; What an update that did not get to its end leaves, see src/shell/update.rs.
Type: files; Name: "{app}\.graviton-update.exe"
Type: files; Name: "{app}\.graviton-new.exe"
Type: files; Name: "{app}\graviton-old-*.exe"
Type: files; Name: "{app}\graviton.exe.swap-info"
Type: files; Name: "{app}\graviton.exe.swap-restart"
Type: files; Name: "{app}\.graviton-media-new"
Type: files; Name: "{app}\.graviton-media-old"
Type: files; Name: "{app}\.graviton-text-new"

[Code]
{ Nobody can write to a program that runs. }
function Runs: Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if FileExists(ExpandConstant('{app}\graviton.exe')) then
    try
      F := TFileStream.Create(ExpandConstant('{app}\graviton.exe'), fmOpenReadWrite or fmShareExclusive);
      F.Free;
    except
      Result := True;
    end;
end;

{ One that has just been closed still saves what it has. }
function StillRuns: Boolean;
var
  I: Integer;
begin
  for I := 1 to 20 do begin
    Result := Runs;
    if not Result then
      Exit;
    Sleep(250);
  end;
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and StillRuns do
    Result := SuppressibleMsgBox(CustomMessage('Running'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  Data := ExpandConstant('{#Data}');
  if (Step = usPostUninstall) and DirExists(Data) then
    if SuppressibleMsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then begin
      DelTree(Data, True, True, True);
      { Proton's program, if somebody signed in with that. }
      DelTree(Data + '-programs', True, True, True);
    end;
end;
