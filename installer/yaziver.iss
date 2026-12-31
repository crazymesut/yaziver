; YaziVer-setup.exe (Inno Setup 6). build.yml builds it from the same files as the zip:
;   ISCC /DAppVersion=0.4.0 /DSourceDir=C:\path\to\out\YaziVer /OC:\path\to\dist installer\yaziver.iss

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with yaziver.exe and the other files of the package>
#endif

[Setup]
; Never change AppId: it is how Windows and later setups recognize this program.
AppId={{B43F85F7-6ACD-49D8-BD7D-CC0750BFF5D9}
AppName=YaziVer
; No AppVersion on purpose: "Installed apps" would keep showing it after an in-app update.
AppVerName=YaziVer
AppPublisher=Mesut KURT
AppPublisherURL=https://github.com/crazymesut/yaziver
VersionInfoVersion={#AppVersion}
; For the current user only: no admin rights, and YaziVer can write to its own folder,
; which in-app updates need. Do not move this to Program Files.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\YaziVer
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\assets\icons\icon.ico
UninstallDisplayIcon={app}\yaziver.ico
OutputBaseFilename=YaziVer-setup
WizardStyle=modern
SolidCompression=yes
ShowLanguageDialog=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[CustomMessages]
en.DeleteSettings=Also delete your sites, certificates and print history?%n%nChoose No if you plan to install YaziVer again.
tr.DeleteSettings=Siteleriniz, sertifikalarınız ve yazdırma geçmişiniz de silinsin mi?%n%nYaziVer'i yeniden kuracaksanız Hayır deyin.
de.DeleteSettings=Auch Ihre Websites, Zertifikate und den Druckverlauf löschen?%n%nWählen Sie Nein, wenn Sie YaziVer wieder installieren möchten.
es.DeleteSettings=¿Eliminar también sus sitios, certificados e historial de impresión?%n%nElija No si piensa volver a instalar YaziVer.
fr.DeleteSettings=Supprimer aussi vos sites, vos certificats et l'historique d'impression ?%n%nChoisissez Non si vous comptez réinstaller YaziVer.

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icons\icon.ico"; DestDir: "{app}"; DestName: "yaziver.ico"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\YaziVer"; Filename: "{app}\yaziver.exe"; IconFilename: "{app}\yaziver.ico"

[Run]
; The first start creates the config and the certificate and turns on start at login.
Filename: "{app}\yaziver.exe"; Description: "{cm:LaunchProgram,YaziVer}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Left by an in-app update (see src/update.rs) and by SumatraPDF.
Type: files; Name: "{app}\*.yaziver-old-*"
Type: filesandordirs; Name: "{app}\.yaziver-update-*"
Type: files; Name: "{app}\SumatraPDF-settings.txt"
Type: filesandordirs; Name: "{app}\sumatrapdfcache"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

function SettingsDir: String;
begin
  Result := ExpandConstant('{userappdata}\yaziver');
end;

{ The same value as in src/autostart.rs. }
function StartAtLogin: String;
begin
  Result := '"' + ExpandConstant('{app}\yaziver.exe') + '" app';
end;

{ Also stops a copy that runs from another folder (an unzipped one): both use the same ports. }
procedure StopYaziVer;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM yaziver.exe /IM yaziver-cli.exe', '',
    SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(500);
end;

procedure RunCli(Params: String);
var
  Code: Integer;
begin
  if not Exec(ExpandConstant('{app}\yaziver-cli.exe'), Params, '', SW_HIDE,
    ewWaitUntilTerminated, Code) then
    Code := -1;
  Log('yaziver-cli ' + Params + ': ' + IntToStr(Code));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopYaziVer;
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Old: String;
begin
  if CurStep <> ssPostInstall then
    exit;
  { Start at login may still point to an unzipped copy. If it is off, leave it off. }
  if RegQueryStringValue(HKCU, RunKey, 'YaziVer', Old) then
    RegWriteStringValue(HKCU, RunKey, 'YaziVer', StartAtLogin);
  { With an existing config YaziVer skips its first-start setup, but uninstalling removed
    the trust in the certificate. Does nothing when it is trusted already. Windows asks the
    user to confirm, so not in a silent install. }
  if FileExists(SettingsDir + '\config.toml') and not WizardSilent then
    RunCli('trust-ca');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Value: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    StopYaziVer;
    if RegQueryStringValue(HKCU, RunKey, 'YaziVer', Value) and
      (CompareText(Value, StartAtLogin) = 0) then
      RegDeleteValue(HKCU, RunKey, 'YaziVer');
    { Windows asks the user to confirm this too. }
    if not UninstallSilent then
      RunCli('untrust-ca');
  end;
  if (CurUninstallStep = usPostUninstall) and DirExists(SettingsDir) and not UninstallSilent then
    if MsgBox(CustomMessage('DeleteSettings'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(SettingsDir, True, True, True);
end;
