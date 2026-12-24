# zhiyin 语音组件与来源

zhiyin 的原创部分沿用[非商业使用许可](LICENSE)。这里列出的模型、运行库和上游转换工作由各自权利人提供，各自的条款独立适用。从 1.1.0 起，EXE 和 MSI 仅随附推理运行库，语音及翻译模型按需下载。用户可以自行选择是否开启本人音色和游戏术语功能。西班牙语组件请参见[语音模型说明](notes/SpanishVoices.md)和[翻译模型说明](notes/SpanishTranslation.md)。

## 贴近本人音色

- [Kyutai Labs, Pocket TTS](https://github.com/kyutai-labs/pocket-tts) 提供[模型权重](https://huggingface.co/kyutai/pocket-tts)，按 [CC BY 4.0](notes/licenses/PocketTTS-CC-BY-4.0.txt) 署名。上游 [KevinAHM 导出工具](https://github.com/KevinAHM/pocket-tts-onnx-export) 和 [sherpa-onnx 的 Pocket TTS 说明](https://k2-fsa.github.io/sherpa/onnx/tts/pocket.html) 记录了 ONNX 转换流程。
- 当前采用 k2-fsa [tts-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models) 的 `sherpa-onnx-pocket-tts-int8-2026-01-26`。文件为上游已经转换、部分量化的版本。zhiyin 未重新训练或修改这些权重，只读取必要模型、词表及其许可，不提取上游示例说话人。按需下载的英语模型保留原始说明和许可，目录为 `%LOCALAPPDATA%\Lilt\packs\en-pocket-20260126\`。
- 请只录制自己的声音。首次开启「本人音色」时，使用者可以录制、试听并确认保存一段样音。这段参考音频由 Windows 当前账户加密保存在本机，可在「偏好设置 → 我的音色」重录或删除。日常翻译不保存发言录音。用户样音不包含在安装包内。

## 游戏短句识别

- [FunAudioLLM / Alibaba Group, SenseVoiceSmall](https://github.com/FunAudioLLM/SenseVoice) 提供[上游模型](https://huggingface.co/FunAudioLLM/SenseVoiceSmall)。保留原名和 [FunASR 模型协议](notes/licenses/FunASR-MODEL-LICENSE.txt)，另见[上游协议原文](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)。
- 使用 k2-fsa [asr-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models) 的 `sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17`。这是[上游转换的 INT8 模型](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html)。zhiyin 只选择中文识别，模型和词表未修改，保留转换包的 README 与 LICENSE，不提取测试录音。发布前应再次核对模型条款与拟分发方式。

## 本地推理

- [k2-fsa, sherpa-onnx v1.13.8](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.8) 使用 [Apache 2.0](notes/licenses/Sherpa-ONNX-Apache-2.0.txt)。采用 Windows x64 CPU 共享库，接口来自其 C API，版权归 Xiaomi Corporation 等贡献者。
- [Microsoft, ONNX Runtime v1.28.2](https://github.com/microsoft/onnxruntime/tree/v1.28.2) 随上述运行库提供，使用 [MIT 许可](notes/licenses/ONNX-Runtime-MIT.txt)。另见[第三方声明](notes/licenses/ONNX-Runtime-Notices.txt)。
- [准备脚本](tools/prepare-personal.ps1) 固定三个上游压缩包及其 SHA-256。运行时通过 [Rust 模块](src/personal.rs)与[中文识别器](src/personal/callouts.rs)核对文件长度及摘要，校验失败不加载相应模型。基础翻译和语音活动检测的来源见 [LICENSE-SPEECH.txt](LICENSE-SPEECH.txt)。

内置测试素材 [demo-zh.wav](assets/demo-zh.wav) 是通过 Windows 普通话桌面语音生成的单声道合成样例，内容为“左边有两个人，我们一起过去”。它不包含本机用户的录音，发布时需一并复核素材使用条件。

## 多语言按需下载组件

新增文字模型来自 [Argos 翻译模型索引](https://github.com/argosopentech/argospm-index/blob/main/index.json)，默认语音来自 [sherpa-onnx 语音模型库](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models)。[文字模型清单](src/catalog_text.rs)和[语音清单](src/catalog_voices.rs)记录各包来源和文件摘要。各模型和语料的使用条件以相应的上游说明、模型卡和随包许可为准。

新增本人音色模型基于 [Kyutai Pocket TTS](https://huggingface.co/kyutai/pocket-tts)。法语、德语、意大利语和葡萄牙语使用 [haex-space 的转换版](https://huggingface.co/haex-space/pocket-tts-sherpa-onnx/tree/d8f5915ed8bd94e1aa3dbd5a219360b3bb966190)，荷兰语使用 [dinoqqq 的转换版](https://huggingface.co/dinoqqq/pocket-tts-dutch-sherpa-onnx/tree/772116ac9cad569e2af94dd4c99981a962e0adba)。程序按照[清单](src/catalog_pocket.rs)固定版本和文件摘要。这些新增模型由用户选择下载，未包含在安装包中。

### 俄语

俄语输入复用 Whisper。俄语输出使用 [Argos 英译俄 1.9](https://github.com/argosopentech/argospm-index/blob/main/index.json) 和 [sherpa-onnx 提供的 Piper Dmitri](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models)。两个模型均由用户确认后从上游下载，MSI 不内嵌这两个模型。翻译包附有作者 Aleksey Kutashov 的 README 和元数据。发音包保留 MODEL_CARD 和模型配置，其中列出的语料来自 [NabuCasa](https://github.com/NabuCasa/voice-datasets)。发音所需的 [eSpeak NG 数据](https://github.com/espeak-ng/espeak-ng)遵循其上游许可。
