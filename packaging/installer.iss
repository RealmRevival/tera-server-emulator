; SPDX-License-Identifier: AGPL-3.0-only
; Inno Setup script for the TERA emulator. packaging/package.ps1 -Installer passes
; /DAppVersion=<version> /DSourceDir=<staged package folder> /DOutputDir=<folder> /DOutputName=<file name>.
; A per-user install into %LOCALAPPDATA%\Programs needs no administrator rights and stays
; writable, so the launcher can update it in place and keep its data folder next to it.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\package\TeraEmulator"
#endif
#ifndef OutputDir
  #define OutputDir "..\target\package"
#endif
#ifndef OutputName
  #define OutputName "tera-emulator-setup"
#endif

[Setup]
AppId={{6C3E1F7A-2B4D-4E8F-9A61-5D7C0B3E9F24}
AppName=TERA Emulator
AppVersion={#AppVersion}
AppVerName=TERA Emulator {#AppVersion}
AppPublisher=tera-server-emulator contributors
AppPublisherURL=https://github.com/RealmRevival/tera-server-emulator
AppSupportURL=https://github.com/RealmRevival/tera-server-emulator/issues
AppUpdatesURL=https://github.com/RealmRevival/tera-server-emulator/releases
LicenseFile={#SourceDir}\LICENSE
DefaultDirName={localappdata}\Programs\TERA Emulator
DefaultGroupName=TERA Emulator
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\ui\tera.ico
UninstallDisplayIcon={app}\tera-launcher.exe

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\TERA Emulator"; Filename: "{app}\tera-launcher.exe"; WorkingDir: "{app}"
Name: "{group}\Uninstall TERA Emulator"; Filename: "{uninstallexe}"
Name: "{userdesktop}\TERA Emulator"; Filename: "{app}\tera-launcher.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
; Also runs after a silent update started by the launcher, which then reopens.
Filename: "{app}\tera-launcher.exe"; Description: "{cm:LaunchProgram,TERA Emulator}"; WorkingDir: "{app}"; Flags: nowait postinstall

[UninstallDelete]
; Characters, settings and the generated game data stay unless the user removes them.
Type: filesandordirs; Name: "{app}\data\updates"
