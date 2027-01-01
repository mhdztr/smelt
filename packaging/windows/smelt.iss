#ifndef AppVersion
  #define AppVersion "1.0.3"
#endif

[Setup]
AppId={{7B6F5C4E-8F29-4C8B-B17F-38D63C9A1001}
AppName=smelt
AppVersion={#AppVersion}
AppPublisher=mhdztr
AppPublisherURL=https://github.com/mhdztr/smelt
AppSupportURL=https://github.com/mhdztr/smelt/issues
AppUpdatesURL=https://github.com/mhdztr/smelt/releases
DefaultDirName={localappdata}\Programs\smelt
DefaultGroupName=smelt
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=smelt-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Files]
Source: "..\..\target\x86_64-pc-windows-msvc\release\smelt.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath(ExpandConstant('{app}'))

[Code]
function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Param) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;
