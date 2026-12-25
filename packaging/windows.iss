; Inno Setup script. Build with: ISCC /DAppVersion=2.0.0 /DRepository=https://... packaging\windows.iss
; Both values are in Cargo.toml.
#ifndef AppVersion
  #error Pass the version with /DAppVersion=x.y.z
#endif
#ifndef Repository
  #error Pass the address of the project with /DRepository=https://...
#endif

[Setup]
AppId={{7E0B5B0C-3C55-4B0E-9E55-2A7D7B1C6F31}
AppName=rustyteX
AppVersion={#AppVersion}
AppPublisher=rustyteX
AppPublisherURL={#Repository}
DefaultDirName={autopf}\rustyteX
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
SetupIconFile=rustytex.ico
UninstallDisplayIcon={app}\rustytex.exe
OutputDir=..\dist
OutputBaseFilename=rustyteX-{#AppVersion}-windows-x64-setup
Compression=lzma2
LZMANumBlockThreads=4
SolidCompression=yes
WizardStyle=modern
ShowLanguageDialog=auto

; The one of the computer is used.
[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

; Replace the included TeX completely when updating, so old and new files are never mixed.
[InstallDelete]
Type: filesandordirs; Name: "{app}\resources\TinyTeX"

[Files]
Source: "..\dist-tex\TinyTeX\*"; DestDir: "{app}\resources\TinyTeX"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\target\release\rustytex.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.html"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\rustyteX"; Filename: "{app}\rustytex.exe"
Name: "{autodesktop}\rustyteX"; Filename: "{app}\rustytex.exe"; Tasks: desktopicon

; Offer rustyteX under "Open with" for .tex files without replacing the current default app.
[Registry]
Root: HKA; Subkey: "Software\Classes\.tex\OpenWithProgids"; ValueType: string; ValueName: "rustyteX.tex"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\rustyteX.tex"; ValueType: string; ValueData: "LaTeX document"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\rustyteX.tex\DefaultIcon"; ValueType: string; ValueData: "{app}\rustytex.exe,0"
Root: HKA; Subkey: "Software\Classes\rustyteX.tex\shell\open\command"; ValueType: string; ValueData: """{app}\rustytex.exe"" ""%1"""

; TeX creates cache files and may have extra packages.
[UninstallDelete]
Type: filesandordirs; Name: "{app}\resources"

[Run]
Filename: "{app}\rustytex.exe"; Description: "{cm:LaunchProgram,rustyteX}"; Flags: nowait postinstall skipifsilent
