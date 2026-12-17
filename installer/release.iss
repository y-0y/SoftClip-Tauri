#define AppTitle "轻笺 SoftClip"
#define BinDir "..\src-tauri\target\release"
#define Binary BinDir + "\softclip-rust.exe"
#if GetStringFileInfo(Binary, "ProductName") != "SoftClip"
  #error Build the SoftClip release executable before packaging.
#endif
#define AppVersion GetStringFileInfo(Binary, "ProductVersion")

[Setup]
AppId={{D6289785-A8C2-43AA-B294-4ABBA4F12F73}
AppName={#AppTitle}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}.0
DefaultDirName={localappdata}\Programs\SoftClip-Rust
DisableDirPage=no
UsePreviousAppDir=yes
DisableProgramGroupPage=yes
DefaultGroupName={#AppTitle}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
WizardStyle=modern
SetupIconFile=..\src-tauri\assets\softclip.ico
OutputDir=..\..
OutputBaseFilename=SoftClip-Tauri-{#AppVersion}-Setup
UninstallDisplayIcon={app}\softclip-rust.exe
UninstallDisplayName={#AppTitle}
CloseApplications=yes
CloseApplicationsFilter=softclip-rust.exe,WebView2Loader.dll
RestartApplications=no

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Files]
Source: "{#Binary}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"

[Icons]
Name: "{group}\{#AppTitle}"; Filename: "{app}\softclip-rust.exe"
Name: "{userdesktop}\{#AppTitle}"; Filename: "{app}\softclip-rust.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\softclip-rust.exe"; Description: "启动{#AppTitle}"; Flags: postinstall nowait skipifsilent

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
