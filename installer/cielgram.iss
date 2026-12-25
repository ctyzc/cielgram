; Windows installer. Build after "cargo build --release" and "python tools/third_party.py":
;   ISCC.exe /DVersion=0.1.0 installer\cielgram.iss
; The result is installer\out\cielgram-setup-v0.1.0.exe.

#ifndef Version
  #error Pass the version: /DVersion=X.Y.Z
#endif
; The defines below are overridden only to test the installer beside a real install.
#ifndef AppGuid
  #define AppGuid "6AEE068E-E575-4955-9752-F98E8021CA52"
#endif
#ifndef ExeSource
  #define ExeSource "..\target\release\cielgram.exe"
#endif
#ifndef DataDir
  #define DataDir "{userappdata}\cielgram-rs"
#endif
#ifndef ProgramsDir
  #define ProgramsDir "{autoprograms}"
#endif
#ifndef DesktopDir
  #define DesktopDir "{autodesktop}"
#endif

[Setup]
AppId={{{#AppGuid}}
AppName=cielgram
UninstallDisplayName=cielgram
AppVersion={#Version}
AppPublisher=cielgram
AppPublisherURL=https://github.com/ctyzc/cielgram
; Per user, no administrator rights: the app can then update itself.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\cielgram-rs
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=out
OutputBaseFilename=cielgram-setup-v{#Version}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\cielgram.exe
CloseApplications=force
RestartApplications=no
; The uninstaller looks for it: run beside Setup, it would leave the new files behind.
SetupMutex=cielgram-rs-setup-{#AppGuid}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
en.DeleteData=Also delete your cielgram data (the Telegram login, settings and cache)?%n%n%1%n%nA portable copy of cielgram on this computer uses the same folder. Choose "No" to keep it.
ru.DeleteData=Удалить и ваши данные cielgram (вход в Telegram, настройки, кэш)?%n%n%1%n%nЭтой же папкой пользуется портативная копия cielgram на этом компьютере. «Нет» сохранит данные.
en.OldLink=cielgram (old)
ru.OldLink=cielgram (старый)
en.CloseFirst=cielgram is still running. Quit it (also from the tray icon), then try again.
ru.CloseFirst=cielgram ещё работает. Закройте его (и значок в трее тоже), затем повторите.
en.SetupRunning=cielgram is being installed or updated right now. Wait for it to finish, then try again.
ru.SetupRunning=Сейчас идёт установка или обновление cielgram. Дождитесь окончания и повторите.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#ExeSource}"; DestDir: "{app}"; DestName: "cielgram.exe"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Shortcuts of earlier builds, which were called cielgram-rs.
Type: files; Name: "{#ProgramsDir}\cielgram-rs.lnk"
Type: files; Name: "{#DesktopDir}\cielgram-rs.lnk"

[UninstallDelete]
; Installers downloaded by the in-app update.
Type: filesandordirs; Name: "{%TEMP}\cielgram-rs\update"

; NoIcons: for installer tests, so no shortcut is left behind.
#ifndef NoIcons
[Icons]
Name: "{#ProgramsDir}\cielgram"; Filename: "{app}\cielgram.exe"
Name: "{#DesktopDir}\cielgram"; Filename: "{app}\cielgram.exe"; Tasks: desktopicon
#endif

[Run]
Filename: "{app}\cielgram.exe"; Description: "{cm:LaunchProgram,cielgram}"; Flags: nowait postinstall skipifsilent
; The in-app update runs silently and passes /UPDATE=1: start the app again.
Filename: "{app}\cielgram.exe"; Flags: nowait; Check: IsUpdate

[Code]
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

// Another program's "cielgram" shortcut (an older client) is renamed, not overwritten.
procedure KeepOtherLink(Dir: String);
var
  Link, Kept: String;
  Shell, Shortcut: Variant;
begin
  Link := Dir + '\cielgram.lnk';
  Kept := Dir + '\' + CustomMessage('OldLink') + '.lnk';
  if not FileExists(Link) or FileExists(Kept) then
    Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Shortcut := Shell.CreateShortcut(Link);
    if CompareText(Shortcut.TargetPath, ExpandConstant('{app}\cielgram.exe')) <> 0 then
      RenameFile(Link, Kept);
  except
    Log('Could not read ' + Link + ': ' + GetExceptionMessage);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssInstall then
    Exit;
  KeepOtherLink(ExpandConstant('{#ProgramsDir}'));
  if WizardIsTaskSelected('desktopicon') then
    KeepOtherLink(ExpandConstant('{#DesktopDir}'));
end;

// A running exe cannot be opened for writing. Uninstalling then would leave it behind.
function CanWrite(Exe: String): Boolean;
var
  Probe: TFileStream;
begin
  try
    Probe := TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone);
    Probe.Free;
    Result := True;
  except
    Result := False;
  end;
end;

// A program that is just closing, or a virus scanner reading the new file, holds it
// for a moment: wait before saying it is in use.
function InUse: Boolean;
var
  Exe: String;
  Tries: Integer;
begin
  Result := False;
  Exe := ExpandConstant('{app}\cielgram.exe');
  if not FileExists(Exe) then
    Exit;
  for Tries := 1 to 10 do
  begin
    if CanWrite(Exe) then
      Exit;
    Sleep(500);
  end;
  Result := True;
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and CheckForMutexes('cielgram-rs-setup-{#AppGuid}') do
    Result := SuppressibleMsgBox(CustomMessage('SetupRunning'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
  while Result and InUse do
    Result := SuppressibleMsgBox(CustomMessage('CloseFirst'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  if (CurUninstallStep <> usPostUninstall) or UninstallSilent then
    Exit;
  Data := ExpandConstant('{#DataDir}');
  if not DirExists(Data) then
    Exit;
  if SuppressibleMsgBox(FmtMessage(CustomMessage('DeleteData'), [Data]), mbConfirmation,
      MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    DelTree(Data, True, True, True);
end;
