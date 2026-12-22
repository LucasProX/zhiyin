# Lilt 离线文字翻译模型

模型来自 [Argos 官方索引](https://github.com/argosopentech/argospm-index/blob/main/index.json)。中文和西班牙语互译会先得到英文，再用目标语种的本地模型生成文字。中间一步可能丢失人名、术语或语气。

| 目标 | 原始包与出处 | 许可及署名 |
| --- | --- | --- |
| 西班牙语 | [Argos English → Spanish 1.0](https://argos-net.com/v1/translate-en_es-1_0.argosmodel) | Argos Open Technologies, LLC。训练语料包括 OPUS 汇集的 OpenSubtitles、ParaCrawl 和 UNPC。上游将这一版训练成果列为 [CC0](https://creativecommons.org/publicdomain/zero/1.0/)。 |
| 简体中文 | [Argos English → Chinese 1.9](https://argos-net.com/v1/translate-en_zh-1_9.argosmodel) | [OPUS-MT](https://github.com/Helsinki-NLP/OPUS-MT)，Jörg Tiedemann、Santhosh Thottingal，2020。原模型适用 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。Argos 提供转换和打包。 |

[上游维护者的逐版本许可说明](https://community.libretranslate.com/t/model-licenses-for-argos-translate/2442)列出了上述两版模型的来源。[Argos 软件包许可说明](https://github.com/argosopentech/argos-translate/issues/533)及 MIT 文本一并保留。独立第三方模型沿用各自条款。

Lilt 在各语种目录保留了原始 README、元数据、SentencePiece 分词文件及 CTranslate2 模型文件。仅按需解包，未修改权重或词表，未包含 Stanza 分句器。随模型保留 Argos-MIT.txt 和 OPUS-MT-CC-BY-4.0.txt。

## 原包 SHA-256

- English → Spanish 1.0 为 D698D0EF87AD70D5D184B7FA6965905BF4368F09A2BB9FFB165A79BAC96AF0C4
- English → Chinese 1.9 为 433E7C4F034D87FBE2353161E05F18646D7999452F801A4E1F0378522B9850AB

以上校验值取自本次获取的原包，可用于复核文件是否相同。两套模型、说明和元数据共 180,378,656 字节，不计许可文本。