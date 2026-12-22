# 西班牙语离线语音

关闭本人音色或未能合成有效语音时，西班牙语译音使用单人西班牙口音 Davefx，输出 22,050 Hz 单声道浮点音频。语音模型和发音数据位于 `engine/languages/voices/`，运行时复用 `engine/personal/` 中已有的 sherpa-onnx 1.13.8 与 ONNX Runtime。在受限时长的独立进程里通过 CPU 合成，译文和合成音均用内存管道传递。开启本人音色后，英语和西班牙语共用当前 Windows 账户下已经确认保存的参考录音。选择西班牙语输出，在「偏好设置 → 我的音色」中点击「听西语效果」可只试听本人音色。日常发言直接使用生成的语音。样音不可用、合成失败、超时或生成近静音时会注明原因并改用 Davefx。

中文译音调用 Windows 普通话桌面语音，在本机为 Microsoft Huihui，采样率为 16,000 Hz。其他电脑需要有可用的 Windows 普通话桌面语音。英语沿用原有音色设置。

## 西班牙语本人音色

合成进程只对偏轻的西语参考音频副本做增益调整，最高放大 10 倍，并为峰值留出余量。调整发生在重采样前，不更改保存在本机的样音、麦克风音量或英语合成参数。若模型返回的音频接近静音，界面会显示「合成音量过低」。正常发言和本机试听都不再重新识别合成音，读错或漏读的词也可能被发出。开发者手动运行的离线自测仍可用内置样例检查发音。

本机采用 [Kyutai Pocket TTS](https://huggingface.co/kyutai/pocket-tts) 的西班牙语模型，使用 [KevinAHM 的 ONNX 导出](https://huggingface.co/KevinAHM/pocket-tts-onnx) 和 [haex-space 的 sherpa-onnx 适配](https://huggingface.co/haex-space/pocket-tts-sherpa-onnx/tree/d8f5915ed8bd94e1aa3dbd5a219360b3bb966190/es)。模型采用 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。适配者将多语种起始嵌入加入编码器并转换分词表。Lilt 使用这套已量化的文件，没有重新训练或更改权重。原始来源及变更记录保留在 engine/languages/pocket-es/README.md。运行时复用英语版的本地推理库，合成采样率 24 kHz。

## 默认音色来源

使用 k2-fsa 提供的 [sherpa-onnx 预转换语音模型](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models)，文件名为 `vits-piper-es_ES-davefx-medium-int8.tar.bz2`，下载大小为 21,171,632 字节。已核对上游发布的 SHA-256。

```
8bb8ac1cefb727caec9bd9c6c3185c673c8b42c53bd29bb25d5a7715dac37125
```

- 采用 [Piper Davefx 模型卡](https://huggingface.co/rhasspy/piper-voices/blob/main/es/es_ES/davefx/medium/MODEL_CARD) 所述的西班牙语中等质量音色。模型卡将其[训练数据](https://github.com/NabuCasa/voice-datasets)标为 CC0，并注明该音色在美国英语 Lessac 的基础上微调。原卡片保留于 [MODEL_CARD](../engine/languages/voices/MODEL_CARD)。模型和配置文件沿用下载版本。
- 保留 [eSpeak NG](https://github.com/espeak-ng/espeak-ng) 的西班牙语和英语发音数据子集，随附 [GNU GPL 第三版文本](../engine/languages/voices/eSpeak-COPYING.txt)。未修改选用的数据文件。第三方资源和程序按各自条款使用。对外分发前需核清模型和配套发音组件的许可、源码提供及署名义务。
- [sherpa-onnx 许可](licenses/Sherpa-ONNX-Apache-2.0.txt)及其他模型来源见[语音组件说明](../LICENSE-PERSONAL.md)。

## 本机短测

独立测试程序通过与主程序相同的 Windows 子进程和本地资源合成 “Hay dos personas a la izquierda. Vamos juntos.”，得到约 2.4 秒的非静音 PCM。测试未打开麦克风、播放声音或写入语音文件。该测试仅验证西语合成和取消处理，翻译效果和真人听感需要在主程序确认。
