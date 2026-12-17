# 0.2 ↔ Rust 合成库互读

在 Rust 工程根目录执行。需要 .NET 10 SDK、Rust、可还原的 NuGet 包，以及同级的原版源码（不是安装目录）。不直接运行此处的 csproj。测试会在临时目录拼装夹具项目，只复制用到的旧版源码，不启动旧应用，不读真实历史或剪贴板。

```powershell
$env:SOFTCLIP_V02 = (Resolve-Path ..\SoftClip-0.2.0).Path
cargo test --lib legacy_roundtrip -- --ignored --nocapture
```

1. C# 旧版建立合成库，写入并固定 204 字长文、写入 PNG 与缩略图，迁移到自定义位置。
2. Rust 读取旧配置与位置，搜索「目标」、核对原文和总字符数，重复写入文字与图片验证 ID 不变。修改快捷键、写入含组合字符和换行的文字，再次迁移并重开。
3. C# 重新读取 Rust 生成的配置、路径和数据库，检查固定项、全文、图像、去重。另读 Rust 全新建立的库，以验证反向兼容。

在 Windows 上，两端使用此测试账号的真实 DPAPI。非 Windows 单元测试用同格式的 AES-GCM 合成数据替代两端 DPAPI；它只能验证其余兼容流程，不能代替 Windows 验收。这个替身不参与正式构建。

若要同时检查 128 MiB 固定容量及 256 MiB 总容量，请在临时盘预留至少 512 MiB 空间，再运行：

```powershell
cargo test --lib encrypted_byte_limits -- --ignored
```
