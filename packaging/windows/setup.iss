; The Windows installer (docs/RUST.md stage 15b-3), built by scripts/package.sh with Inno Setup 6:
;   iscc /DAppVersion=<version> /DNumVersion=<x.y.z> /DSourceDir=<staged app folder> /DOutputDir=<folder> setup.iss
; Per user, no admin prompt: into %LOCALAPPDATA%\Programs\Puppi3's Track Analyzer. The data folder
; (%LOCALAPPDATA%\Puppi3's Track Analyzer) isn't the app's: the uninstaller leaves it.
; A silent run (/SILENT, the update in 15b-4) closes a running copy and starts the new one after.

#ifndef AppVersion
  #error Pass /DAppVersion=<version>
#endif
#ifndef NumVersion
  #define NumVersion AppVersion
#endif

[Setup]
; fixed for good: Windows tells installs of this app apart by it
AppId={{AB952A54-FD8E-45AB-9E76-1BDCB2E6A6B6}
AppName=Puppi3's Track Analyzer
AppVersion={#AppVersion}
AppVerName=Puppi3's Track Analyzer {#AppVersion}
AppPublisher=Puppi3
AppPublisherURL=https://github.com/puppi3-music/puppi3s-track-analyzer
AppSupportURL=https://github.com/puppi3-music/puppi3s-track-analyzer/issues
VersionInfoVersion={#NumVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Puppi3's Track Analyzer
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile={#SourceDir}\icon.ico
UninstallDisplayIcon={app}\icon.ico
UninstallDisplayName=Puppi3's Track Analyzer
OutputDir={#OutputDir}
OutputBaseFilename=puppi3s-track-analyzer-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; the analyzer has no window, so Windows can't ask it to close: it is stopped (it keeps nothing unsaved between
; requests; the page refuses to update while a job runs)
CloseApplications=force
RestartApplications=no

[Tasks]
Name: desktopicon; Description: "A shortcut on the desktop"; Flags: unchecked

[InstallDelete]
; an older version's files that this one no longer has
Type: filesandordirs; Name: "{app}\bin"
Type: filesandordirs; Name: "{app}\resources"
Type: filesandordirs; Name: "{app}\licenses"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Puppi3's Track Analyzer"; Filename: "{app}\bin\puppi3s-track-analyzer.exe"; IconFilename: "{app}\icon.ico"
Name: "{autodesktop}\Puppi3's Track Analyzer"; Filename: "{app}\bin\puppi3s-track-analyzer.exe"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

[Run]
; also after a silent update, which passes /starterargs=--no-open: the page that started it reloads itself (15b-4)
Filename: "{app}\bin\puppi3s-track-analyzer.exe"; Parameters: "{param:starterargs|}"; Description: "Open Puppi3's Track Analyzer"; Flags: nowait postinstall

[UninstallDelete]
Type: dirifempty; Name: "{app}"
