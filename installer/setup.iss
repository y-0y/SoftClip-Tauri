#define AppTitle "轻笺 SoftClip"
#define AppVersion "1.0.3"
#ifndef BinDir
  #define BinDir "..\src-tauri\target\release"
#endif
[Setup]
AppId={{D6289785-A8C2-43AA-B294-4ABBA4F12F73}
AppName={#AppTitle}
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\SoftClip-Rust
DefaultGroupName={#AppTitle}
VersionInfoVersion={#AppVersion}.0
OutputDir=..\artifacts
WizardStyle=modern
DisableProgramGroupPage=yes
UsePreviousGroup=no
UsePreviousAppDir=yes
DisableDirPage=no
OutputBaseFilename=SoftClip-Tauri-{#AppVersion}-Setup
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
SetupIconFile=..\src-tauri\assets\softclip.ico
CloseApplications=yes
CloseApplicationsFilter=softclip-rust.exe
RestartApplications=no
UninstallDisplayIcon={app}\softclip-rust.exe
UninstallDisplayName={#AppTitle}

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Files]
Source: "{#BinDir}\softclip-rust.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
Type: files; Name: "{userprograms}\SoftClip Rust 轻笺\SoftClip Rust 演示.lnk"
Type: files; Name: "{userprograms}\SoftClip Rust 轻笺\SoftClip Rust 独立档案.lnk"
Type: dirifempty; Name: "{userprograms}\SoftClip Rust 轻笺"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"

[Icons]
Name: "{group}\{#AppTitle}"; Filename: "{app}\softclip-rust.exe"
Name: "{userdesktop}\{#AppTitle}"; Filename: "{app}\softclip-rust.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\softclip-rust.exe"; Description: "启动{#AppTitle}"; Flags: postinstall nowait skipifsilent

[Code]
const
  WebView2Guid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function WebView2Installed: Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\' + WebView2Guid, 'pv', Version) and (Version <> '');
  if not Result then
    Result := RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\' + WebView2Guid, 'pv', Version) and (Version <> '');
  if not Result then
    Result := RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\' + WebView2Guid, 'pv', Version) and (Version <> '');
end;

function InitializeSetup: Boolean;
var
  Code: Integer;
begin
  Result := True;
  if not WebView2Installed then
  begin
    if MsgBox('未检测到 Microsoft Edge WebView2 Runtime，轻笺启动时需要它。' + #13#10 + #13#10 +
              '是否先打开微软官方下载页？选择“否”将继续安装。', mbConfirmation, MB_YESNO) = IDYES then
    begin
      ShellExec('open', 'https://developer.microsoft.com/microsoft-edge/webview2/', '', '', SW_SHOW, ewNoWait, Code);
      Result := False;
    end;
  end;
end;
