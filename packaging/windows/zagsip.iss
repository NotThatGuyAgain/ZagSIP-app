#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef PackageDirectory
  #error PackageDirectory is required
#endif
#ifndef ReleaseDirectory
  #error ReleaseDirectory is required
#endif

[Setup]
AppId=com.zagsip.desktop
AppName=ZagSIP
AppVersion={#AppVersion}
AppPublisher=ZagSIP
DefaultDirName={localappdata}\Programs\ZagSIP
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
DisableProgramGroupPage=yes
OutputDir={#ReleaseDirectory}
OutputBaseFilename=ZagSIP-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\native\icons\icon.ico
UninstallDisplayIcon={app}\zagsip.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#PackageDirectory}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\ZagSIP"; Filename: "{app}\zagsip.exe"
Name: "{userdesktop}\ZagSIP"; Filename: "{app}\zagsip.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\zagsip.exe"; Description: "Launch ZagSIP"; Flags: nowait postinstall skipifsilent
