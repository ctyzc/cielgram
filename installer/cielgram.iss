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

; Where the program goes, and where builds up to 0.2.0 put it.
#ifndef HomeDir
  #define HomeDir "{localappdata}\Programs\cielgram"
#endif
#ifndef LegacyDir
  #define LegacyDir "{localappdata}\Programs\cielgram-rs"
#endif
#ifndef StartupDir
  #define StartupDir "{userstartup}"
#endif
#ifndef TaskbarDir
  #define TaskbarDir "{userappdata}\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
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
DefaultDirName={#HomeDir}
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
en.CloseOther=Another cielgram is installed in this folder and is running. Quit it (also from the tray icon), then run Setup again. It will be moved to %1, nothing is deleted.
ru.CloseOther=В этой папке лежит другой cielgram, и он запущен. Закройте его (и значок в трее тоже) и запустите установку снова. Он переедет в %1, ничего не удалится.
en.MoveFailed=Could not move the other cielgram out of %1. Close everything that uses that folder, then run Setup again.
ru.MoveFailed=Не удалось перенести другой cielgram из папки %1. Закройте всё, что использует эту папку, и запустите установку снова.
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

function SameDir(A, B: String): Boolean;
begin
  Result := CompareText(RemoveBackslashUnlessRoot(A), RemoveBackslashUnlessRoot(B)) = 0;
end;

function LegacyExe: String;
begin
  Result := ExpandConstant('{#LegacyDir}\cielgram.exe');
end;

// Installed by this installer into the old folder, and now going into the new one.
function LeavingLegacy: Boolean;
begin
  Result := not SameDir(ExpandConstant('{app}'), ExpandConstant('{#LegacyDir}'))
    and FileExists(ExpandConstant('{#LegacyDir}\unins000.exe'));
end;

// The previous folder is offered again by default, and the in-app update of 0.2.0 passes it
// in /DIR: both move to the new one. A folder the user picked stays. An in-app update never
// moves another client out of the way (it runs unattended): that waits for a manual Setup.
procedure InitializeWizard;
begin
  if SameDir(WizardForm.DirEdit.Text, ExpandConstant('{#LegacyDir}'))
    and not (IsUpdate and DirExists(ExpandConstant('{#HomeDir}\tdata'))) then
    WizardForm.DirEdit.Text := ExpandConstant('{#HomeDir}');
end;

procedure RegisterExtraCloseApplicationsResources;
begin
  if LeavingLegacy and FileExists(LegacyExe) then
    RegisterExtraCloseApplicationsResource(False, LegacyExe);
end;

// Repoints a folder's shortcuts from one exe to another.
procedure Retarget(Dir, From, Dest: String);
var
  Found: TFindRec;
  Shell, Shortcut: Variant;
begin
  if not FindFirst(Dir + '\*.lnk', Found) then
    Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    repeat
      try
        Shortcut := Shell.CreateShortcut(Dir + '\' + Found.Name);
        if CompareText(Shortcut.TargetPath, From) = 0 then
        begin
          Shortcut.TargetPath := Dest;
          Shortcut.WorkingDirectory := ExtractFileDir(Dest);
          Shortcut.IconLocation := Dest + ',0';
          Shortcut.Save;
        end;
      except
        Log('Could not repoint ' + Found.Name + ': ' + GetExceptionMessage);
      end;
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

procedure RetargetAll(From, Dest: String);
begin
  Retarget(ExpandConstant('{#ProgramsDir}'), From, Dest);
  Retarget(ExpandConstant('{#DesktopDir}'), From, Dest);
  Retarget(ExpandConstant('{#StartupDir}'), From, Dest);
  Retarget(ExpandConstant('{#TaskbarDir}'), From, Dest);
end;

// Another Telegram client (it keeps its login in tdata beside the exe) may live in the chosen
// folder. It is moved aside whole, with its shortcuts, so that nothing of it is overwritten.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  App, Exe, Aside, Uninstaller: String;
  N: Integer;
begin
  Result := '';
  App := RemoveBackslashUnlessRoot(ExpandConstant('{app}'));
  if not DirExists(App + '\tdata') then
    Exit;
  Exe := App + '\cielgram.exe';
  Aside := App + '-old';
  N := 1;
  while DirExists(Aside) do
  begin
    N := N + 1;
    Aside := App + '-old' + IntToStr(N);
  end;
  if FileExists(Exe) and not CanWrite(Exe) then
  begin
    Result := FmtMessage(CustomMessage('CloseOther'), [Aside]);
    Exit;
  end;
  if not RenameFile(App, Aside) then
  begin
    Result := FmtMessage(CustomMessage('MoveFailed'), [App]);
    Exit;
  end;
  // Its uninstaller still points at the old paths and would delete the new program.
  Uninstaller := Aside + '\unins000.exe';
  if FileExists(Uninstaller) then
    RenameFile(Uninstaller, Uninstaller + '.disabled');
  RetargetAll(Exe, Aside + '\cielgram.exe');
end;

// Another program's "cielgram" shortcut is renamed, not overwritten.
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
    if (CompareText(Shortcut.TargetPath, ExpandConstant('{app}\cielgram.exe')) <> 0)
      and (CompareText(Shortcut.TargetPath, LegacyExe) <> 0) then
      RenameFile(Link, Kept);
  except
    Log('Could not read ' + Link + ': ' + GetExceptionMessage);
  end;
end;

// Takes away what this installer had put into the old folder. Anything else there stays.
procedure RemoveLegacy;
var
  Dir: String;
begin
  Dir := ExpandConstant('{#LegacyDir}');
  if not DeleteFile(LegacyExe) and FileExists(LegacyExe) then
  begin
    Log('The old copy is still in use and stays: ' + LegacyExe);
    Exit;
  end;
  DeleteFile(Dir + '\README.md');
  DeleteFile(Dir + '\LICENSE');
  DeleteFile(Dir + '\THIRD_PARTY_LICENSES.txt');
  DeleteFile(Dir + '\THIRD_PARTY_NOTICES.txt');
  DeleteFile(Dir + '\unins000.exe');
  DeleteFile(Dir + '\unins000.dat');
  RemoveDir(Dir);
  RetargetAll(LegacyExe, ExpandConstant('{app}\cielgram.exe'));
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    KeepOtherLink(ExpandConstant('{#ProgramsDir}'));
    if WizardIsTaskSelected('desktopicon') then
      KeepOtherLink(ExpandConstant('{#DesktopDir}'));
  end;
  // After the new files and shortcuts are there.
  if (CurStep = ssPostInstall) and LeavingLegacy then
    RemoveLegacy;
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
