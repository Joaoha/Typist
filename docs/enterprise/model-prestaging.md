# Speech models: pre-staging, hashes and licences

Typist transcribes on the device with a downloaded speech model. Each built-in
model has a pinned HTTPS URL on `blob.handy.computer` (the upstream Handy
project's model mirror) and a pinned SHA-256 in
`src-tauri/src/managers/model.rs`. A download, or a pre-staged copy, is hashed
before it is moved into place or extracted; a mismatch deletes the file and
fails. The test `built_in_models_use_https_and_pinned_hashes` keeps that true.

## Pre-staging without internet access

1. Download the model file(s) on an administrator workstation from the URLs
   below and check the SHA-256 (`Get-FileHash -Algorithm SHA256` or
   `shasum -a 256`).
2. Place them, **with the same file names**, in the machine-wide staging
   folder, writable only by administrators:

   | Platform | Folder                                                                                                                           |
   | -------- | -------------------------------------------------------------------------------------------------------------------------------- |
   | Windows  | `%ProgramData%\Typist\models` (the Intune install script's `-StageModels` copies `.\models\*` there and sets users to read-only) |
   | macOS    | `/Library/Application Support/Typist/models`                                                                                     |
   | Linux    | `/usr/share/typist/models`                                                                                                       |

3. Optionally set `DisableModelDownloads = 1` (see [managed-policy.md](managed-policy.md)).

When a user selects or "downloads" a model, Typist copies the staged file into
the user's model folder (`%APPDATA%\com.joao.typist\models` on Windows),
verifies the pinned SHA-256 and extracts it if it is an archive. Nothing is
fetched from the network. Custom models a user adds by hand have no pinned
hash and are never taken from the staging folder.

Disk use: the staged copy is copied per user. For many users per device,
pre-stage only the model you standardise on.

## Built-in models

| Id                            | File                                 | SHA-256                                                            | Size (MB) | Licence of the original weights                                                                   |
| ----------------------------- | ------------------------------------ | ------------------------------------------------------------------ | --------- | ------------------------------------------------------------------------------------------------- |
| small                         | ggml-small.bin                       | `1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b` | 465       | MIT (OpenAI Whisper)                                                                              |
| medium                        | whisper-medium-q4_1.bin              | `79283fc1f9fe12ca3248543fbd54b73292164d8df5a16e095e2bceeaaabddf57` | 469       | MIT (OpenAI Whisper)                                                                              |
| turbo                         | ggml-large-v3-turbo.bin              | `1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69` | 1549      | MIT (OpenAI Whisper)                                                                              |
| large                         | ggml-large-v3-q5_0.bin               | `d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1` | 1031      | MIT (OpenAI Whisper)                                                                              |
| breeze-asr                    | breeze-asr-q5_k.bin                  | `8efbf0ce8a3f50fe332b7617da787fb81354b358c288b008d3bdef8359df64c6` | 1030      | Apache-2.0 (MediaTek Research Breeze ASR 25)                                                      |
| parakeet-tdt-0.6b-v2          | parakeet-v2-int8.tar.gz              | `ac9b9429984dd565b25097337a887bb7f0f8ac393573661c651f0e7d31563991` | 451       | CC-BY-4.0 (NVIDIA) \*                                                                             |
| parakeet-tdt-0.6b-v3          | parakeet-v3-int8.tar.gz              | `43d37191602727524a7d8c6da0eef11c4ba24320f5b4730f1a2497befc2efa77` | 456       | CC-BY-4.0 (NVIDIA) \*                                                                             |
| moonshine-base                | moonshine-base.tar.gz                | `04bf6ab012cfceebd4ac7cf88c1b31d027bbdd3cd704649b692e2e935236b7e8` | 55        | MIT (Moonshine, English)                                                                          |
| moonshine-tiny-streaming-en   | moonshine-tiny-streaming-en.tar.gz   | `465addcfca9e86117415677dfdc98b21edc53537210333a3ecdb58509a80abaf` | 31        | MIT (Moonshine v2)                                                                                |
| moonshine-small-streaming-en  | moonshine-small-streaming-en.tar.gz  | `dbb3e1c1832bd88a4ac712f7449a136cc2c9a18c5fe33a12ed1b7cb1cfe9cdd5` | 99        | MIT (Moonshine v2)                                                                                |
| moonshine-medium-streaming-en | moonshine-medium-streaming-en.tar.gz | `07a66f3bff1c77e75a2f637e5a263928a08baae3c29c4c053fc968a9a9373d13` | 192       | MIT (Moonshine v2)                                                                                |
| sense-voice-int8              | sense-voice-int8.tar.gz              | `171d611fe5d353a50bbb741b6f3ef42559b1565685684e9aa888ef563ba3e8a4` | 152       | FunASR Model License v1.1 (commercial use permitted with attribution and the model name retained) |
| gigaam-v3-e2e-ctc             | giga-am-v3-int8.tar.gz               | `d872462268430db140b69b72e0fc4b787b194c1dbe51b58de39444d55b6da45b` | 151       | MIT (Sber GigaAM) \*                                                                              |
| canary-180m-flash             | canary-180m-flash.tar.gz             | `6d9cfca6118b296e196eaedc1c8fa9788305a7b0f1feafdb6dc91932ab6e53f7` | 146       | CC-BY-4.0 (NVIDIA) \*                                                                             |
| canary-1b-v2                  | canary-1b-v2.tar.gz                  | `02305b2a25f9cf3e7deaffa7f94df00efa44f442cd55c101c2cb9c000f904666` | 691       | CC-BY-4.0 (NVIDIA)                                                                                |
| cohere-int8                   | cohere-int8.tar.gz                   | `ea2257d52434f3644574f187dcdcf666e302cd11b92866116ab8e14cd9c887f0` | 1708      | Apache-2.0 (Cohere Transcribe)                                                                    |

Also bundled: Silero VAD v4 (`silero_vad_v4.onnx`, MIT).

Licence sources checked on 26 October 2026: Whisper (MIT, OpenAI), Breeze ASR 25
(Apache-2.0, model card), Canary 1B v2 (CC-BY-4.0, model card), Cohere
Transcribe (Apache-2.0, model card and release post), Moonshine (MIT for the
English and streaming models, repository licence; the non-English legacy
models are non-commercial and are **not** in the built-in list), SenseVoice
(FunASR Model License, maintainer clarification on commercial use).
Rows marked \* are from the upstream model family's published licence but were
not re-checked against the individual model card in this review; confirm them
before standardising on one of those models.

Two caveats for records and legal review:

- The files on `blob.handy.computer` are conversions and quantisations made by
  the upstream Handy maintainer. The pinned hashes prove you get the file the
  app was built against, not that the conversion matches the original weights.
- CC-BY-4.0 and the FunASR licence require attribution. Keep this table (or
  equivalent notices) with any internal distribution of the model files.
