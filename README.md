# 轻笺 SoftClip · Tauri 2

Windows 11 x64，Vue 3、TypeScript、Tailwind CSS、Rust、SQLite。1.0.4 正式版沿用 1.0.3 的安装标识、加密库与偏好设置。安装前请从托盘退出旧版和体验版。不会自动合并体验版的历史。

## 正式版打包

在项目根目录使用 PowerShell 与带简体中文语言文件的 Inno Setup 6。生成的未签名安装包位于项目上一级目录。

```powershell
$env:TAURI_CONFIG = $null
npm.cmd run build
if ($LASTEXITCODE) { throw 'Frontend build failed' }
cargo +stable-x86_64-pc-windows-gnu build --manifest-path src-tauri/Cargo.toml --locked --release --no-default-features
if ($LASTEXITCODE) { throw 'Release build failed' }
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer/release.iss
```

## 安全演示

解压 SoftClip-Preview-Windows-x64.zip，保留 WebView2Loader.dll 和 SoftClip-Preview.exe 在同一目录。双击 SoftClip-Preview.exe。此包使用 preview-only 特性，强制走合成数据分支。需要系统 WebView2 Runtime。列表含 115 条内存样例，首图为生成的合成山景。关闭后重置。复制只写演示内存，迁移和设置只模拟，另存为不落盘，不初始化历史库、配置、原生监听、热键或托盘。

```powershell
.\preview\SoftClip-Preview.exe --settings
.\preview\SoftClip-Preview.exe --storage
.\preview\SoftClip-Preview.exe --view search --size 440x490 --theme dark
.\preview\SoftClip-Preview.exe --view preview-image --snapshot .\sample.png
```

可选视图为 history、welcome、empty、paused、search、text、images、pinned、no-match、error、preview-text、preview-image、settings、privacy、storage、confirm。主题支持 system、light、dark、high-contrast。截图由 WebView2 捕获客户区，不包含系统外框。

## 构建与测试

使用 Node 24、Rust stable Windows GNU x64、MinGW，安装 rustfmt 和 clippy。项目根目录执行以下命令。浏览器预览始终使用合成数据。

```powershell
npm.cmd ci
npm.cmd run build
.\check.ps1
Set-Location src-tauri
cargo +stable-x86_64-pc-windows-gnu build --locked --release --features preview-only
cargo +stable-x86_64-pc-windows-gnu build --locked --release
Set-Location ..
.\snapshot.ps1 history 860x660 light
.\Test-NativeWindow.ps1 -Exe .\src-tauri\target\release\softclip-rust.exe
.\tests\selection.ps1
.\tests\selection.ps1 -Release
npm.cmd run dev
```

selection.ps1 在 isolated/selection-preview 或 isolated/selection-release 下启动 WebView2，经调试协议发送真实鼠标和按键，覆盖选中项消失后的相邻行与焦点、按钮上方向键切行、批量、取消固定、空集以及 Tab、搜索编辑和输入法组合。它只使用 --preview 合成数据，不读取真实历史或系统剪贴板。

两条 cargo build 写入同一个目标，保留演示包时先复制第一条的 EXE 和 DLL。第二条生成正式入口候选。检查脚本使用工程内 isolated 目录，cargo fmt 使用本机装有 rustfmt 的 stable MSVC 工具链。原回归套件中的 0.2.0 互读仍需要 SOFTCLIP_V02 指向独立旧源码。

**正式候选只允许带 --preview 进行本轮验证。** 不带该参数会按原路径访问 %LOCALAPPDATA%\SoftClip-Rust，启用 Win32 桥和单实例，已完成首次设置时驻留托盘。新旧版共享锁、Preferences、位置指针及 SQLite schema 1。不得以真实历史、剪贴板或既有安装做测试，不使用旧安装脚本打包此候选。

## Windows 11 x64 独立体验版

体验版使用真实剪贴板，首次启用后才记录。默认安装到 `%LOCALAPPDATA%\Programs\SoftClip-Trial`，历史与设置保存在 `%LOCALAPPDATA%\SoftClip-Trial`，卸载保留数据。与原版的默认快捷键相同，体验前请从托盘退出原版。

在项目根目录用 PowerShell 编译，需安装带简体中文语言文件的 Inno Setup 6。体验版使用独立的安装脚本，后续构建普通版本时请在新终端执行。

```powershell
npm.cmd run build
if ($LASTEXITCODE) { throw 'Frontend build failed' }
$env:TAURI_CONFIG='{"identifier":"com.softclip.trial","productName":"轻笺 SoftClip 体验版"}'
cargo +stable-x86_64-pc-windows-gnu build --manifest-path src-tauri/Cargo.toml --locked --release --features trial
if ($LASTEXITCODE) { throw 'Trial build failed' }
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer/trial.iss
```

## 操作与边界

- Ctrl+K 或 Ctrl+F 搜索，↑↓ 选记录，列表 Home / End、F3、Esc、Ctrl+,、Delete 沿用原操作。Enter 默认仅复制。仅自动回贴已开启且热键带入原目标时显示粘贴。Ctrl+Enter、旁边的复制和合并复制始终只复制。
- 方向键或 Home / End 切行时焦点同步到列表，Enter、F3、Delete 只作用于当前可见的选中行；按钮的 Tab 与 Enter、搜索框编辑和输入法组合不受影响。
- 选中行被删除、取消固定或刷新后消失时，改选原位置下一条仍在的记录，末行则取上一条，并滚动到可见处；没有任何记录时解除选中并禁用固定、更多、复制和删除。
- 类型、固定和最近复制时间组合筛选。多选支持 Shift 范围、全选已加载、批量固定、取消固定和删除。按列表顺序以 CRLF 合并纯文字，含分隔符合计不超过 64 KiB。
- 窄窗图片操作收在更多和右键菜单。贴图可用原生标题栏移动，独立置顶。正式版使用系统保存框导出完整 PNG。
- src-tauri/src/main.rs 管理原生会话和窗口，commands.rs 限定窗口身份、系统对话框和后台任务。图窗按标签只读绑定图。平台接口位于 platform，库和迁移位于 store.rs、location.rs。页面无通用文件、系统剪贴板、命令行或 SQL 权限。
- 1.0.3 原测试中的两项 Slint 几何与可见区测试仅在基线副本运行。新界面使用浏览器布局和 IntersectionObserver，保留段落测试，新增时间分页、整批回滚、合并边界、IPC 与 PNG 检查。
