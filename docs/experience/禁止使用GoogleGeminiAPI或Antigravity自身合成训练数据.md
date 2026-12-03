# 禁止使用 Google Gemini API 或 Antigravity 自身合成训练数据

## 问题与根因

为本地小模型批量合成微调/评测数据时，通过 Google Cloud Vertex AI（Gemini API）发送带结构化数据集生成特征的高频请求，触发了 **Google Cloud Platform Service Specific Terms — Section 17（Use Restrictions for AI/ML Services）** 的反模型蒸馏风控，导致整个 GCP 项目被直接暂停（`CONSUMER_SUSPENDED`），并连带阻断挂在同一 GCP 项目下的 Google Drive OAuth 客户端（如 `rclone` 凭据）。

## 永久红线

1. **严禁调用任何 Google AI API 合成训练/微调数据**：包括 Vertex AI、Google AI Studio / Gemini API，无论是否使用免费赠金或不同模型档位，一律禁止用于生成、重写或蒸馏其他机器学习模型的训练数据集。
2. **严禁直接让 Antigravity 主代理或子代理模型本身生成合成训练数据**：代理本身运行在 Gemini 上，不得由主代理或子代理直接充当数据合成器（仅可负责编写脚本、校验规则与编排合规引擎）。
3. **Google Cloud 项目的合规边界**：Google Cloud / Gemini API 仅可用于合规的终端应用在线推理（如桌面端实时听写润色、翻译、语音问答）及个人云盘 API 正常读写。

## 正确做法

- **工程硬拦截**：在合成脚本客户端层（如 `v12_clients.py`）直接对 `call_vertex_json` 抛错封禁，防止任何脚本或回退逻辑误触 Google API。
- **数据合成替代通道**：优先使用用户明确指定的外部合成 CLI，或选用**许可证明确允许衍生训练的开源权重模型**（如 Apache-2.0 / MIT 协议的 Qwen / DeepSeek 等开源模型在自有算力或合规托管平台上运行）。
- **权限与项目隔离**：申诉恢复期间切勿另建新 GCP 项目规避限制；日常也应避免把关键存储 OAuth 客户端与高风险实验性 API 混在同一敏感调用链中。
