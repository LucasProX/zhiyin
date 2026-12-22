# Lilt 捕获端模式音效

Rust COM DLL 提供 `IAudioProcessingObject`、配置与实时接口，以及 `IAudioSystemEffects2`。只接受相同输入输出格式的交织 Float32 PCM。每次处理一进一出。没有自注册入口。

## 三类构建

- `universal` 对每个已授权的录音端点使用同一份 DLL。类标识为 `{745AED33-0088-4A9E-AC43-521A4EB9B751}`，专有导出标记为 `LILT_UNIVERSAL_CAPTURE_MFX_V1`。标记只用来防止误装其他构建，不能代替来源校验和签名。
- 默认的 Star Y360 专用构建由 [Build-StarY360.ps1](../driver/Build-StarY360.ps1) 完成。它保留编译期的 USB 接口与用户绑定和原来的输出通道，不能拿去接入其他电脑。
- `lab-host` 构建只接受独立测试进程随机创建的本地映射。它由 [test-endpoint.ps1](../../tools/test-endpoint.ps1) 放在单独的构建目录里。不可将此 DLL 打入设备包。

同时开启 `universal` 与 `lab-host` 时只生成实验宿主版本。通用设备版只传 `--features universal`。

## 通用版的运行时绑定

在初始化阶段，音效读取 Windows 提供的最后一个 MMDevice，验证录音方向和普通、通信、语音或媒体模式。它以录音端点 GUID 在 64 位 `HKLM\SOFTWARE\Lilt\Capture\Bindings\{guid}` 查找管理员配置。每个子项只有一个受信任的 Windows 用户。

| REG_SZ 值名 | 校验方式 |
|---|---|
| `OwnerSid` | 必须为规范的本机或域账户 SID，格式为 `S-1-5-21-A-B-C-RID` |
| `KsPath` | 包含数字插孔前缀的完整音频接口路径，与 `{233164C8-1B2C-4C7D-BC68-B671687A2567},1` 核对 |
| `Association` | 与 `{1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E},8` 核对，限定麦克风、阵列及耳麦节点 |

[应用和音效共用的验证逻辑](../core/src/binding.rs)识别 USB、HDAUDIO 和 INTELAUDIO 接口，以及匹配蓝牙免提总线、Wave 路径、耳麦节点与微软端点代理的 HFP 输入。当前蓝牙真机结果仅限花再 Halo Soundbar Hands-Free。只要设备标识、节点、接口或权限不匹配，就不激活处理。重新枚举产生的新 GUID 也必须重新核验。RAW、未知模式和输出端保持原样。发现阶段不会创建映射。

锁定格式时准备按录音端点、账户和控制台会话隔离的 v2 共享区。只有明确选为取音源的端点在按键期间回传静音前的音频，同端点的其他处理模式不会重复取样。其他接入端可以同步静音、接收同一句译音。锁定失败时音频原样通过，控制器须验证实际回调，不能单凭效果列表判定已接管。

## 在 NewApp 根目录验证通用版

下列命令只构建和验证，不安装或启用音效。最后的 `--expect-unbound` 仅用于尚未配置**通用版**的机器，会检查每个活动录音端点都拒绝未授权接入。已经配置通用版时，可将此参数换为已授权端点的完整 MMDevice ID，检查正向发现。

```powershell
cargo test --offline --locked --manifest-path endpoint/core/Cargo.toml binding::
cargo test --offline --locked --manifest-path endpoint/apo/Cargo.toml --features universal --lib
cargo build --offline --locked --manifest-path endpoint/apo/Cargo.toml --target-dir .local/runtime-apo-check --features universal --release --lib --example factory
& .\.local\runtime-apo-check\release\examples\factory.exe --expect-unbound
```

通用版的 [COM 测试](src/tests/universal.rs)模拟两组驱动属性和账户，使用真实的接口调用、本地共享内存和合成样本。测试同时观察 USB 普通流、同设备 RAW 流及阵列通信流，核对原声、按键静音、单一输入回传、双设备分发、中断和退出。测试专用的内存配置和本地映射连接只编入单元测试。真实机器的只读检查不采集声音，不能证明设备已安装，也不能替代游戏实录。

## 验证面

- `examples/factory.rs` 动态加载同目录下的 DLL，检查 COM 类工厂、接口、属性分配和卸载。绑定设备的构建还使用真实的 MMDevice 信息和自建的设备集合，通过 COM 初始化接口检查 24 种模式、端点顺序与发现标志组合。未调用音频流的 Start。
- `examples/stream_host.rs` 通过 DLL 获取真实 COM 实时接口，验证单声道、双声道、释放和重新接入。两个进程独立读取英语，共用一次翻译。宿主只读内置样例，不访问麦克风。
- `src/tests.rs` 验证格式协商、原地和分离缓冲、超长帧拒绝、静音缓冲、模式白名单和效果发现。实时回调不执行推理、不做 COM 查询和文件操作。映射在锁定格式阶段准备，失败时原声直通。
- 跨进程共享区、心跳、原子环形缓冲和独立重采样位于 `../core/src/wire.rs` 与 `mapping.rs`。旧的内存内处理器保留用于回归测试。

Windows 的[初始化数据](https://learn.microsoft.com/en-us/windows/win32/api/audioenginebaseapo/ns-audioenginebaseapo-apoinitsystemeffects2)和[效果发现接口](https://learn.microsoft.com/en-us/windows/win32/api/audioenginebaseapo/nf-audioenginebaseapo-iaudiosystemeffects2-geteffectslist)分别定义端点集合、模式和效果列表。开发版同时支持标准 [COM 聚合](https://learn.microsoft.com/en-us/windows/win32/com/aggregation)。工厂测试核对内外层 IUnknown、引用计数、五个接口的转发和卸载。Star Y360 专用版和通用版的花再试装均在真实 Windows 音频引擎中完成普通与通信模式回读。详见[通用版记录](../universal.md)和[Y360 说明](../README.md)。

蓝牙输入由其他录音客户端激活。桌面端只在看到近期音效回调后接入。v2 共享区已有的实例序号用于识别快速重建的音频图，避免向新图发送上一句等待中的翻译。`trial-trace` 是试装专用的阶段诊断开关，不输出音频内容。常规构建不需要启用。
