# 无头 Colab 使用 rclone 免交互直写 Google Drive

## 问题与根因

通过无头命令行工具（如 `colab-cli` / `colab exec`）自动化运行 Colab GPU 训练时，直接挂载个人 Google Drive 会遇到两类硬障碍：

1. **`colab drivemount` 无法免交互持久化**：每次新建会话都会重新打印一次性授权链接并阻塞等待浏览器确认与回车；在无头终端中其本地回调也常在 120–180 秒后超时失败，无法融入无人值守训练流水线。
2. **GCP Service Account 不能直接写入个人 Drive 共享目录**：Google 已收紧服务账号存储配额策略，Service Account 对个人 Gmail 账号的共享目录没有可用存储配额，上传大文件会触发 `403 storageQuotaExceeded`（仅 Google Workspace 企业版 Shared Drive 例外）。

若退而求其次把十几 GB 的权重直接从活跃 GPU 会话慢速拉回本地，会在下载期间白白消耗大量高配 GPU 算力单元。

## 正确做法

使用 **`rclone` + 个人账号一次性 OAuth Refresh Token**，替代 FUSE 挂载（`drive.mount`）：

1. **创建专属 GCP Desktop OAuth Client ID 并发布至 Production（一次性，约 3 分钟）**
   - **不要使用 `rclone` 默认留空的公共 `client_id`**：共享客户端长期受全网限流（直接报 `403 rateLimitExceeded`）且计划退役，必须自建个人 GCP 项目专属凭据。
   - 在目标 Google 账号的 GCP Console 中完成 4 步：
     1. 启用 **Google Drive API**（`drive.googleapis.com`）。
     2. 在 **Google Auth Platform → 客户端** 创建类型为 **桌面应用（Desktop app）** 的 OAuth 客户端，记下 `client_id` 与 `client_secret`。
     3. 在 **Google Auth Platform → 品牌（Branding）** 填写应用名称、用户支持邮箱、开发者联系邮箱，并补齐**应用首页**、**隐私权政策链接**与**已获授权的网域**（纯个人自用无自有站点时可填 `https://rclone.org/`、`https://rclone.org/privacy/` 与 `rclone.org`）后点击保存——新版控制台在补齐品牌页前会禁用「发布应用」按钮。
     4. 在 **Google Auth Platform → 受众群体（Audience）** 点击 **发布应用（Publish app）→ 确认推送至正式版（Production）**。纯个人自用无需提交官方验证审核；切换为正式版后 Refresh Token 长期有效，不再每 7 天过期。

2. **本机一次性授权（约 15 秒，长期有效）**
   - 本机安装 `rclone` 后，在交互终端执行（带入自己的 `client_id` / `client_secret`）：
     ```powershell
     rclone config create gdrive drive scope=drive client_id=<YOUR_CLIENT_ID> client_secret=<YOUR_CLIENT_SECRET>
     ```
   - 浏览器弹出 Google 授权页时，**务必选中目标大空间主账号**；遇到「此应用未经 Google 验证」提示时点击 **高级 → 转至 `<应用名>`（不安全）→ 继续**。
   - 授权完成后，包含长期有效 Refresh Token 的配置保存在本机 `%APPDATA%\rclone\rclone.conf`（或 `rclone config file` 所示路径，**绝不提交进 Git 仓库**）。用 `rclone about gdrive:` 确认显示正确总容量且无 `403` 即生效。

3. **无头 Colab 会话内高速直传并及时释放 GPU**
   - 训练/量化完成后，在远端 Colab VM 一次性安装 `rclone`（`curl https://rclone.org/install.sh | sudo bash`），将本机 `rclone.conf` 通过 `colab exec` 写入远端临时路径（如 `/tmp/rclone.conf`，权限 `600`）。
   - 执行多线程大块直传（走 Google 机房内网，实测 150–400 MB/s，十几 GB 权重约 1 分钟传完）：
     ```bash
     rclone --config /tmp/rclone.conf copy /content/<output_dir> gdrive:<remote_dir> \
       --transfers 8 --drive-chunk-size 128M --fast-list --progress
     ```
   - 校验远端文件大小/校验和通过后，立即删除 `/tmp/rclone.conf` 并执行 `colab stop -s <session>` 释放 GPU。
   - 后续可在本地零算力成本从 Google Drive 下载，或拉起免费 CPU Colab 实例直接将 Drive 中权重同步至 ModelScope / HuggingFace。

## 相比 `drive.mount` 的优势

- **真正免交互**：一次授权，后续任意新会话与子代理全自动运行。
- **高可靠不丢文件**：显式 `rclone copy` + 校验和核对，避免 FUSE 挂载在断连或写缓存未刷盘时损坏 checkpoint。
- **省算力**：几十秒完成数十 GB 落盘即可立刻释放高价 GPU。

## 无头 Colab 长时训练必加护栏

1. **短间隔心跳保活 + 断点实时同步**：无头 Colab 会话若超过约 30–45 分钟无内核请求，即使后台 `nohup` 训练进程仍在跑，也容易被空闲回收。应每 **10–15 分钟**执行一次轻量状态巡检，并在训练每落盘一个 checkpoint 时顺手 `rclone copy` 同步到 Drive，即使遭遇抢占也能从最近 checkpoint 秒级续训。
2. **严禁无条件停卡**：自动化拉取或上传脚本中，执行 `colab stop` 前必须强制校验上一步退出码（如 PowerShell 设置 `$ErrorActionPreference = "Stop"` 并核对 `$LASTEXITCODE`）以及权重文件完整性（如 `safetensors.safe_open` 张量数与文件体积核验），确认归档无误后再释放会话，避免因脚本参数写错直接删掉刚训好的权重。
