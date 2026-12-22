; Windows installer. Build after "cargo build --release":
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

[Setup]
AppId={{{#AppGuid}}
AppName=cielgram-rs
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
UninstallDisplayIcon={app}\cielgram.exe
CloseApplications=force
RestartApplications=no
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
en.DeleteData=Also delete your cielgram data (the Telegram login, settings and cache)?%n%n%1%n%nA portable copy of cielgram on this computer uses the same folder. Choose "No" to keep it.
ru.DeleteData=Удалить и ваши данные cielgram (вход в Telegram, настройки, кэш)?%n%n%1%n%nЭтой же папкой пользуется портативная копия cielgram на этом компьютере. «Нет» сохранит данные.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#ExeSource}"; DestDir: "{app}"; DestName: "cielgram.exe"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

; NoIcons: for installer tests, so no shortcut is left behind.
#ifndef NoIcons
[Icons]
Name: "{autoprograms}\cielgram-rs"; Filename: "{app}\cielgram.exe"
Name: "{autodesktop}\cielgram-rs"; Filename: "{app}\cielgram.exe"; Tasks: desktopicon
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
