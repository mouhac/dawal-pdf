; Installateur Windows de Dawal PDF (Inno Setup 6 : https://jrsoftware.org/isinfo.php)
; Construction : powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
;
; Installation « par utilisateur » (comme VS Code) : pas de droits administrateur,
; l'application va dans %LOCALAPPDATA%\Programs\Dawal PDF.

#define AppName "Dawal PDF"
#ifndef AppVersion
  #define AppVersion "0.4.0"
#endif
#define AppPublisher "Eureka Digital Business"
#define AppExe "dawal_pdf.exe"
#define BuildDir "..\build\windows\x64\runner\Release"

[Setup]
AppId={{7EFEF6DC-3518-4549-B36D-E0FB357F89C1}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL=https://github.com/mouhac/dawal-pdf
AppSupportURL=https://github.com/mouhac/dawal-pdf/issues
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=DawalPDF-Setup-{#AppVersion}
SetupIconFile=..\windows\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "Créer un raccourci sur le Bureau"; GroupDescription: "Raccourcis :"
Name: "pdfassoc"; Description: "Proposer Dawal PDF dans « Ouvrir avec » pour les fichiers .pdf"; GroupDescription: "Fichiers PDF :"

[Files]
Source: "{#BuildDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; Licences des polices libres compilées dans Dawal (OFL, GUST : à fournir avec le logiciel).
Source: "..\core\fonts\README.md"; DestDir: "{app}\licences\polices"; Flags: ignoreversion
Source: "..\core\fonts\licences\*"; DestDir: "{app}\licences\polices"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Mêmes clés que l'application (core/src/system.rs) : Dawal apparaît dans « Ouvrir avec »
; et dans Paramètres > Applications par défaut. Windows laisse l'utilisateur confirmer.
Root: HKCU; Subkey: "Software\Classes\DawalPDF.Document"; ValueType: string; ValueData: "Document PDF"; Flags: uninsdeletekey; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\Classes\DawalPDF.Document\DefaultIcon"; ValueType: string; ValueData: """{app}\{#AppExe}"",0"; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\Classes\DawalPDF.Document\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "DawalPDF.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletekey; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\DawalPDF\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#AppName}"; Flags: uninsdeletekey; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\DawalPDF\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Lecteur et éditeur PDF"; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\DawalPDF\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "DawalPDF.Document"; Tasks: pdfassoc
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppName}"; ValueData: "Software\DawalPDF\Capabilities"; Flags: uninsdeletevalue; Tasks: pdfassoc

[Run]
Filename: "{app}\{#AppExe}"; Description: "Lancer {#AppName}"; Flags: nowait postinstall skipifsilent
