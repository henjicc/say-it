#!/bin/sh
# tauri:dev 在 macOS 上的 cargo runner：将开发版二进制装入固定位置的 SayItDev.app、
# 用用户级固定自签名开发证书签名，再经启动器以「免责」方式拉起。
# 身份固定为「Bundle ID (com.henjicc.sayit.dev) + 证书指纹」，授权一次后跨编译与 worktree 保留。
set -e

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
node_bin="${SAYIT_NODE_EXEC:-node}"

prepared="$("$node_bin" "$repo_root/scripts/macos-dev-signing.mjs" prepare-dev-app "$1")"
launcher="$(printf '%s\n' "$prepared" | sed -n '1p')"
app_executable="$(printf '%s\n' "$prepared" | sed -n '2p')"
shift

# 开发版据此在启动器被强制结束后自行退出，避免旧实例残留。
SAYIT_DEV_LAUNCHER=1 exec "$launcher" "$app_executable" "$@"
