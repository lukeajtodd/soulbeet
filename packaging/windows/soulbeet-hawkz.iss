; Inno Setup per-user Windows installer for Soulbeet Desktop (custom build).
; Bundles soulbeet-desktop.exe + libmpv-2.dll with no UAC admin prompt required.

#ifndef AppPublisher
  #define AppPublisher "Soulbeet"
#endif
#ifndef AppPublisherURL
  #define AppPublisherURL "https://music.example.com"
#endif

[Setup]
AppId={{8F6C2B54-3D89-4E56-9C1B-7E4A2F01D8C3}
AppName=Soulbeet
AppVersion=1.0.0-hawkz
AppPublisher={#AppPublisher}
AppPublisherURL={#AppPublisherURL}
DefaultDirName={localappdata}\Soulbeet
DefaultGroupName=Soulbeet
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Soulbeet-hawkz-Setup
SetupIconFile=..\..\web\assets\favicon.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\soulbeet-desktop.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\..\dist\soulbeet-hawkz-windows-x86_64\soulbeet-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\soulbeet-hawkz-windows-x86_64\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Soulbeet"; Filename: "{app}\soulbeet-desktop.exe"
Name: "{autodesktop}\Soulbeet"; Filename: "{app}\soulbeet-desktop.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\soulbeet-desktop.exe"; Description: "{cm:LaunchProgram,Soulbeet}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\soulbeet-desktop.exe"; Flags: nowait skipifnotsilent
