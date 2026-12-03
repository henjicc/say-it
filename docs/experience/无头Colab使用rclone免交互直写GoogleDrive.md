# 无头 Colab 使用 rclone 免交互直写 Google Drive

## 问题与根因

通过无头命令行工具（如 `colab-cli` / `colab exec`）自动化运行 Colab GPU 训练时，直接挂载个人 Google Drive 会遇到两类硬障碍：

1. **`colab drivemount` 无法免交互持久化**：每次新建会话都会重新打印一次性授权链接并阻塞等待浏览器确认与回车；在无头终端中其本地回调也常在 120–180 秒后超时失败，无法融入无人值守训练流水线。
2. **GCP Service Account 不能直接写入个人 Drive 共享目录**：Google 已收紧服务账号存储配额策略，Service Account 对个人 Gmail 账号的共享目录没有可用存储配额，上传大文件会触发 `403 storageQuotaExceeded`（仅 Google Workspace 企业版 Shared Drive 例外）。

若退而求其次把十几 GB 的权重直接从活跃 GPU 会话慢速拉回本地，会在下载期间白白消耗大量高配 GPU 算力单元。

## 正确做法

使用 **`rclone` + 个人账号一次性 OAuth Refresh Token**，替代 FUSE 挂载（`drive.mount`）：

1. **本机一次性授权（约 30 秒，长期有效）**
   - 本机安装 `rclone` 后，在交互终端执行：
     ```powershell
     rclone config create gdrive drive scope=drive
     ```
   - 浏览器自动弹出 Google 授权页时，**务必选中目标大空间主账号**并点击允许；授权完成后，包含长期有效 Refresh Token 的配置会保存在本机 `%APPDATA%\rclone\rclone.conf`（或 `rclone config file` 所示路径，**绝不提交进 Git 仓库**）。
   - 使用 `rclone` 内置已发布 OAuth Client ID 时，Refresh Token 长期有效，不会每 7 天过期；若改用自建 GCP OAuth Client ID，需将 Consent Screen 发布为 `Production`（停留在 `Testing` 模式会每 7 天失效）。

2. **无头 Colab 会话内高速直传并及时释放 GPU**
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
