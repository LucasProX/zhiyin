# zhiyin 内置语音组件与来源

zhiyin 的原创部分沿用[非商业使用许可](LICENSE)。这里列出的模型、运行库和上游转换工作由各自权利人提供，各自的条款独立适用。用户可以自行选择是否开启本人音色和游戏术语功能。西班牙语组件请参见[语音模型说明](notes/SpanishVoices.md)和[翻译模型说明](notes/SpanishTranslation.md)。

## 贴近本人音色

- [Kyutai Labs, Pocket TTS](https://github.com/kyutai-labs/pocket-tts) 提供[模型权重](https://huggingface.co/kyutai/pocket-tts)，按 [CC BY 4.0](notes/licenses/PocketTTS-CC-BY-4.0.txt) 署名。上游 [KevinAHM 导出工具](https://github.com/KevinAHM/pocket-tts-onnx-export) 和 [sherpa-onnx 的 Pocket TTS 说明](https://k2-fsa.github.io/sherpa/onnx/tts/pocket.html) 记录了 ONNX 转换流程。
- 当前采用 k2-fsa [tts-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models) 的 `sherpa-onnx-pocket-tts-int8-2026-01-26`。文件为上游已经转换、部分量化的版本。zhiyin 未重新训练或修改这些权重，只读取必要模型、词表及其许可，不提取上游示例说话人。原始说明和许可保留于本地 `engine/personal/`。
- 请只录制自己的声音。首次开启「本人音色」时，使用者可以录制、试听并确认保存一段样音。这段参考音频由 Windows 当前账户加密保存在本机，可在「偏好设置 → 我的音色」重录或删除。日常翻译不保存发言录音。用户样音不包含在安装包内。

## 游戏短句识别

- [FunAudioLLM / Alibaba Group, SenseVoiceSmall](https://github.com/FunAudioLLM/SenseVoice) 提供[上游模型](https://huggingface.co/FunAudioLLM/SenseVoiceSmall)。保留原名和 [FunASR 模型协议](notes/licenses/FunASR-MODEL-LICENSE.txt)，另见[上游协议原文](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)。
- 使用 k2-fsa [asr-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models) 的 `sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17`。这是[上游转换的 INT8 模型](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html)。zhiyin 只选择中文识别，模型和词表未修改，保留转换包的 README 与 LICENSE，不提取测试录音。发布前应再次核对模型条款与拟分发方式。

## 本地推理

- [k2-fsa, sherpa-onnx v1.13.8](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.8) 使用 [Apache 2.0](notes/licenses/Sherpa-ONNX-Apache-2.0.txt)。采用 Windows x64 CPU 共享库，接口来自其 C API，版权归 Xiaomi Corporation 等贡献者。
- [Microsoft, ONNX Runtime v1.28.2](https://github.com/microsoft/onnxruntime/tree/v1.28.2) 随上述运行库提供，使用 [MIT 许可](notes/licenses/ONNX-Runtime-MIT.txt)。另见[第三方声明](notes/licenses/ONNX-Runtime-Notices.txt)。
- [准备脚本](tools/prepare-personal.ps1) 固定三个上游压缩包及其 SHA-256。运行时通过 [Rust 模块](src/personal.rs)与[中文识别器](src/personal/callouts.rs)核对文件长度及摘要，校验失败不加载相应模型。基础翻译和语音活动检测的来源见 [LICENSE-SPEECH.txt](LICENSE-SPEECH.txt)。

内置测试素材 [demo-zh.wav](assets/demo-zh.wav) 是通过 Windows 普通话桌面语音生成的单声道合成样例，内容为“左边有两个人，我们一起过去”。它不包含本机用户的录音，发布时需一并复核素材使用条件。
