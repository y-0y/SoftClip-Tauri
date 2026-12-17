#define AppTitle "轻笺 SoftClip 体验版"
#define BinDir "..\src-tauri\target\release"
#define Binary BinDir + "\softclip-rust.exe"
#if GetStringFileInfo(Binary, "ProductName") != AppTitle
  #error Build the SoftClip trial executable before packaging.
#endif
#define AppVersion GetStringFileInfo(Binary, "ProductVersion")

[Setup]
AppId={{60A7BDE2-F77B-41D5-9406-949F8B366500}
AppName={#AppTitle}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}.0
DefaultDirName={localappdata}\Programs\SoftClip-Trial
DisableDirPage=yes
DisableProgramGroupPage=yes
DefaultGroupName={#AppTitle}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
WizardStyle=modern
SetupIconFile=..\src-tauri\assets\softclip.ico
OutputDir=..\..
OutputBaseFilename=SoftClip-Trial-{#AppVersion}-Windows-x64-Setup
UninstallDisplayIcon={app}\SoftClip-Trial.exe
UninstallDisplayName={#AppTitle}
CloseApplicationsFilter=SoftClip-Trial.exe
RestartApplications=no

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Files]
Source: "{#Binary}"; DestDir: "{app}"; DestName: "SoftClip-Trial.exe"; Flags: ignoreversion
Source: "{#BinDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "创建体验版桌面快捷方式"

[Icons]
Name: "{group}\{#AppTitle}"; Filename: "{app}\SoftClip-Trial.exe"
Name: "{userdesktop}\{#AppTitle}"; Filename: "{app}\SoftClip-Trial.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\SoftClip-Trial.exe"; Description: "启动{#AppTitle}"; Flags: postinstall nowait skipifsilent

[Code]
const
  ClientKey = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function InitializeSetup: Boolean;
var
  Version: String;
begin
  Result := (RegQueryStringValue(HKLM32, ClientKey, 'pv', Version) or
             RegQueryStringValue(HKLM64, ClientKey, 'pv', Version) or
             RegQueryStringValue(HKCU, ClientKey, 'pv', Version)) and (Version <> '');
  if not Result then
    Result := SuppressibleMsgBox('未检测到 Microsoft Edge WebView2 Runtime。请在启动轻笺前安装此组件。是否继续安装轻笺？',
      mbConfirmation, MB_YESNO, IDNO) = IDYES;
end;
