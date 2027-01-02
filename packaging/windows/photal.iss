; The Windows installer (Inno Setup 6). packaging/windows/build.ps1 fills the staging folder and calls it:
;   iscc /DAppVersion=1.0.0 /DSourceDir=<staging> /DOutputDir=<out> packaging\windows\photal.iss
; It installs for the current user only: no administrator rights are asked for.
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{B0F4E1D7-6C52-4B0E-9C1B-2E7A54D3A6F8}
AppName=Photal
AppVersion={#AppVersion}
AppVerName=Photal {#AppVersion}
AppPublisher=IbnKabed
AppPublisherURL=https://github.com/ibnkabed/photal-desktop
AppSupportURL=https://ibnkabed-support.pages.dev/?app=photal
AppUpdatesURL=https://github.com/ibnkabed/photal-desktop/releases
AppCopyright=Copyright (c) 2026 IbnKabed
VersionInfoVersion={#AppVersion}.0
VersionInfoCompany=IbnKabed
VersionInfoProductName=Photal
VersionInfoDescription=Photal Setup
DefaultDirName={localappdata}\Programs\Photal
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=Photal-Setup
SetupIconFile=..\..\assets\app-icon\photal.ico
UninstallDisplayIcon={app}\photal.exe
UninstallDisplayName=Photal
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
ChangesAssociations=yes
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "arabic"; MessagesFile: "compiler:Languages\Arabic.isl"

[CustomMessages]
english.AddToPath=Let command windows find photal-cli
arabic.AddToPath=إتاحة الأمر photal-cli في نوافذ الأوامر
english.Document=Photal document
arabic.Document=مستند Photal

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
Name: "path"; Description: "{cm:AddToPath}"; Flags: unchecked

[InstallDelete]
Type: filesandordirs; Name: "{app}\assets"
Type: filesandordirs; Name: "{app}\free-fonts"
Type: filesandordirs; Name: "{app}\library"
Type: filesandordirs; Name: "{app}\licenses"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Photal"; Filename: "{app}\photal.exe"
Name: "{autodesktop}\Photal"; Filename: "{app}\photal.exe"; Tasks: desktopicon

[Registry]
; Photal's own documents open in it. For pictures it is only one of the choices under Open with.
Root: HKCU; Subkey: "Software\Classes\.pcraft"; ValueType: string; ValueName: ""; ValueData: "IbnKabed.Photal.Document"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\IbnKabed.Photal.Document"; ValueType: string; ValueName: ""; ValueData: "{cm:Document}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\IbnKabed.Photal.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\photal.exe,0"
Root: HKCU; Subkey: "Software\Classes\IbnKabed.Photal.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\photal.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Applications\photal.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Photal"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\photal.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\photal.exe"" ""%1"""
#define Ext(str E) "Root: HKCU; Subkey: ""Software\Classes\Applications\photal.exe\SupportedTypes""; ValueType: string; ValueName: ""." + E + """; ValueData: """""
#emit Ext("psd")
#emit Ext("psb")
#emit Ext("png")
#emit Ext("jpg")
#emit Ext("jpeg")
#emit Ext("tif")
#emit Ext("tiff")
#emit Ext("webp")
#emit Ext("bmp")
#emit Ext("gif")
#emit Ext("svg")
#emit Ext("pdf")
#emit Ext("dng")
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: path; Check: PathLacksApp

[Run]
Filename: "{app}\photal.exe"; Description: "{cm:LaunchProgram,Photal}"; Flags: nowait postinstall skipifsilent

[Code]
function PathLacksApp: Boolean;
var
  Paths: String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Paths) then
    Paths := '';
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Paths) + ';') = 0;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Paths, App: String;
  At: Integer;
begin
  if Step <> usUninstall then
    exit;
  if RegQueryStringValue(HKCU, 'Environment', 'Path', Paths) then
  begin
    App := ';' + ExpandConstant('{app}');
    At := Pos(Uppercase(App) + ';', Uppercase(Paths) + ';');
    if At > 0 then
    begin
      Delete(Paths, At, Length(App));
      RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Paths);
    end;
  end;
end;
