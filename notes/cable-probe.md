# 虚拟线和录音验收

## 0.2.0 的手动验收步骤

以下是验收方法和预期结果。请在本机录音环境测试，先退出不希望收到测试内容的通话或频道。

1. 记录原先的默认录音和播放设备。打开 Lilt，确认自动开启后再打开 Windows 录音机。录音机应使用默认输入或标准 `CABLE Output`。
2. 开一段录音。不按键说「原声测试」，按住侧键 4 说「左边有两个人，我们一起过去」并松开。等译音发送完毕，再不按键说「测试结束」。回放应依次听到原声、短暂停顿后的英语、原声。按键期间的中文应从这段录音中消失。
3. 在两个跟随默认输入的程序中同时录音，最小化 Lilt 并切换前台窗口。两个程序应收到同样的三段内容。若第二句仍是中文，先重新建立录音流，再核对是否直接读取了实体麦克风。
4. 在单独的本机测试中，让一个录音程序固定使用实体麦克风，再开始录音。此时该程序可能直接录到中文，另一个读取虚拟线的程序应继续正常工作。查看 Lilt 是否能列出可见的绕过程序。完成后恢复先前的应用输入设置。
5. 检查按住超过 15 秒和连续按下两次的情况。前者应取消整句，后者应取消上一句尚未完成的翻译或播放。松键后新说的原声可以与英语同时出现。
6. 关闭翻译，核对默认录音角色已恢复，默认播放设备未被改动。再次开启并退出，重复核对。若启动后手动改选了其他默认麦克风，Lilt 应停止接管并保留新选择。原设备断开时，重连后检查是否恢复。

以上步骤只能验证本机录音。远端游戏还需单独确认语音激活阈值、降噪、静音与游戏发言键是否放行译音。

## 自动化检查

在项目根运行。第二项需要离线引擎与本机英语 SAPI，在内存中经过实际混音逻辑，无需切换默认设备。

```powershell
if (Test-Path .\.local\env.ps1) { . .\.local\env.ps1 }
cargo test --release --locked bridge::
cargo test --release --locked offline_fixture_through_live_mixer -- --ignored --nocapture
```

## 0.2.0 双路回读

先关闭 Lilt 和其他使用虚拟线的程序，只在空闲的标准 48 kHz VB-CABLE 上运行。测试会检查虚拟线未被设为任何默认设备，且没有外部读写者，并在运行时复查。

```powershell
$env:LILT_TEST_PRIVATE_CABLE = '1'
try {
    cargo test --release --locked bridge::tests::two_virtual_clients -- --ignored --nocapture
} finally {
    Remove-Item Env:LILT_TEST_PRIVATE_CABLE -ErrorAction SilentlyContinue
}
```

在本机使用两个独立 WASAPI 读取流，测试信号依次经过原声测试音、按住期间的中文样例、松开后合成的英文、恢复后的测试音。两个流都读到了前后两段测试音，按住区间内部的最大均方根均为 0，英语包络相关系数均为 0.9943。测试通过真实 VB-CABLE 传输，用程序模拟按键和输入，没有录制真人声音。它不能证明固定选择实体麦克风的应用已收到译音。

另用实际正式版可执行文件测试了正常退出和主进程异常退出。启动后，三类 Windows 默认录音端点均变为 CABLE Output。两次退出后均恢复为运行前的 Star Y360，播放端点始终是 Star Y360，活动恢复记录已清除。

## 独立 VB-CABLE 探针

`tools/cable-probe.rs` 是开发工具，发行包不包含它。它能单独验证标准虚拟线、离线样例和英语合成。它使用 `audio::play` 写入虚拟线，不会经过正式应用的实体麦克风、按键逻辑或默认输入切换。

```powershell
$manifest = '.\tools\cable-probe\Cargo.toml'
$target = Join-Path $PWD '.local\cable-probe\target'
cargo build --locked --release --manifest-path $manifest --target-dir $target
$dir = Join-Path $target 'release'
if (!(Test-Path -LiteralPath (Join-Path $dir 'engine'))) {
    Copy-Item -LiteralPath .\engine -Destination $dir -Recurse
}
$probe = Join-Path $dir 'lilt-local-cable-qa.exe'
& $probe
```

无参数时只列出控制台、多媒体和通信角色、标准端口与虚拟线的活动会话，不打开音频流。用 `& $probe --meter` 可查看虚拟线上外部会话的音量、三秒峰值及设备偏好。峰值为零仅代表采样期间未检测到音量。Lilt 正在运行时看到 `Blocked`，可能只是正式桥接已在使用虚拟线。

**只有在关闭 Lilt 桥接、退出所有虚拟线读写程序并确认线路空闲后，才运行 `& $probe --signal`。** 这项独立测试要求输入和输出的所有默认角色均未指向 VB-CABLE，标准端口唯一，虚拟线没有外部活跃会话。正式应用允许多个程序同时读取，探针为了隔离测试信号会拒绝这些读者。

`--signal` 从内置普通话样例生成英语译文并用 SAPI 合成，将译音送入标准虚拟播放端，回读虚拟录音端样本。每 10 毫秒计算一次均方根，要求对齐后包络相关系数至少为 0.80 且峰值至少为 0.002。音频在内存中处理。探针不打开实体麦克风，不向物理扬声器播放，也不修改默认设备或应用偏好。运行中会继续检查外部会话，仍无法保证线路硬件独占。

## 0.1.1 的历史结果

旧版本在这台机器上恢复了安装驱动后指向虚拟线的默认设备，六个角色均读回 Star Y360。首次测试时 Wallpaper Engine 仍占用虚拟播放端，虽然峰值为零，探针仍阻止送音。经用户同意短暂停止并恢复动态壁纸后，检测到虚拟线空闲。

当时的内置样例译文是 “There are two people on the left, let's go together.”。标准虚拟录音端以 48 kHz 双声道回读到 172800 帧，峰值 0.5919。与 2.99 秒合成音对齐后，包络相关系数为 0.9904。它只衡量旧版样例在虚拟线上的回读一致性，不能据此判断 0.2.0 的按键隔离、翻译质量、联机延迟或真实玩家的收听结果。
