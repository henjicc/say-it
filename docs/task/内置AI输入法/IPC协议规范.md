# 说吧输入法 IPC 线协议规范（`sayit-ime-ipc` v1）

本规范定义 Windows TSF 极薄外壳（`sayit-tsf-x64.dll` / `sayit-tsf-x86.dll`，托管于 `https://github.com/henjicc/sayit-weasel`）与「说吧！」Rust 主进程（`src-tauri/src/ime/`）之间的本地通信协议。

---

## 一、独立身份标识（与原版小狼毫 100% 隔离）

| 项 | 值 |
|---|---|
| 文本服务 CLSID (`c_clsidTextService`) | `{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}` |
| Profile GUID (`c_guidProfile`) | `{D2E8F4A1-6C73-49B2-8E15-9A3C7B6E2F04}` |
| 语言栏按钮 GUID (`c_guidLangBarItemButton`) | `{5B9C3E7A-2F14-48D6-A7E2-1C4D8F6A3B90}` |
| 组合串显示属性 GUID (`c_guidDisplayAttributeInput`) | `{9E1D6F4B-7A28-4C53-B8E1-4F2A9C7D5E32}` |
| 候选列表 UIElement GUID | `{4A8E2C6D-5B91-4E37-9C24-7D1F8A3E5B61}` |
| 系统显示名 | 中文环境：`说吧输入法`；非中文环境：`SayIt IME` |
| 注册表根键 | `Software\SayIt\IME` |
| Named Pipe 名称 | `\\.\pipe\SayItImePipe_<session_id>` |

`<session_id>` 为十进制 Windows 会话 ID，由 `ProcessIdToSessionId(GetCurrentProcessId(), &session_id)` 获取。不使用用户名拼接，避免 AppContainer / UWP 环境下用户名解析不一致。

---

## 二、传输层与安全边界

1. **管道模式**：`PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED`，字节流模式（`PIPE_TYPE_BYTE | PIPE_READMODE_BYTE`），`PIPE_UNLIMITED_INSTANCES`，单连接全双工复用同步请求与服务端异步推送。
2. **服务端安全描述符（SDDL）**：
   - DACL：授予 `SY`（LocalSystem）与 `BA`（Administrators）`GA`；授予当前登录用户 SID 与 `AC`（`ALL APPLICATION PACKAGES`，`S-1-15-2-1`）精简读写掩码 `0x0012019B`（显式排除 `FILE_CREATE_PIPE_INSTANCE = 0x0004`，防止沙盒进程抢占同名管道实例），并启用 `PIPE_REJECT_REMOTE_CLIENTS` 禁止远程 SMB 访问。
   - SACL：`S:(ML;;NW;;;LW)`（Low Mandatory Label），允许低完整性与 AppContainer 进程向管道写入数据。
3. **跨会话防护**：服务端每次接受连接后，通过 `GetNamedPipeClientProcessId` + `ProcessIdToSessionId` 校验客户端进程是否与服务端处于同一 Windows 桌面会话；不一致时立即关闭连接。

---

## 三、帧格式（Length-Prefixed UTF-8 JSON）

双向通信均采用长度前缀帧：

```text
+-----------------------------------+-----------------------------------+
| 4 字节无符号小端整数 length (u32) | length 字节 UTF-8 JSON 负载       |
+-----------------------------------+-----------------------------------+
```

- 最大单帧负载 `MAX_FRAME_BYTES = 65536`（64 KiB）。
- `length == 0` 或 `length > 65536` 视为协议错误，立即断开连接。

---

## 四、超时与断连静默直通规则（防卡死红线）

| 参数 | 数值 | 说明 |
|---|---|---|
| 管道连接等待 | `<= 30 ms` | `CreateFileW` 立即尝试；仅 `ERROR_PIPE_BUSY` 时 `WaitNamedPipeW(..., 30)` 重试一次 |
| 按键请求超时 (`key_event` / 候选操作) | `60 ms` | 重叠 I/O + 条件变量硬超时，严格小于 80 ms 红线 |
| 控制请求超时 (`start_session` / `echo` / `focus_in` 等) | `80 ms` | 超时即 `CancelIoEx`、关闭连接并进入冷却 |
| 断连冷却期 | `1500 ms` | 冷却期内击键直接返回未处理（`*pfEaten = FALSE`），零系统调用、零卡顿 |
| 焦点切换探活间隔 | `200 ms` | `FocusIn` 事件在距上次失败 `>= 200 ms` 时允许立即重连 |

当「说吧！」主进程未运行、已退出或 `ImeSettings.enabled == false` 时，TSF DLL 必须立即静默放行所有按键（英文直通），**绝不拉起任何外部服务进程**。

---

## 五、密码框与只读保护规则

TSF 客户端在焦点切入时检测：
1. 焦点 `HWND` 的 Edit/RichEdit 类 `ES_PASSWORD` 样式；
2. TSF `ITfContext` 的 `GUID_PROP_INPUTSCOPE` 属性（`IS_PASSWORD` / `IS_NUMERIC_PASSWORD` / `IS_ALPHANUMERIC_PIN` / `IS_NUMERIC_PIN`）；
3. `GUID_COMPARTMENT_KEYBOARD_DISABLED` 与 `GUID_COMPARTMENT_EMPTYCONTEXT`。

命中受保护字段时：
- 通过 `focus_in` 上报 `is_password: true` 或 `is_readonly: true`；
- 本地直接放行所有按键（`*pfEaten = FALSE`），不向主进程发送任何按键内容；
- 拒绝执行任何服务端推送的 `set_composition` / `commit_text`，若存在残留组合串则立即清空。

---

## 六、消息信封与指令集

### 6.1 公共状态对象 `status` 与配置对象 `config`

```json
{
  "ascii_mode": false,
  "composing": false,
  "disabled": false,
  "full_shape": false,
  "schema_id": "sayit_loopback",
  "schema_name": "说吧输入法"
}
```

```json
{
  "inline_preedit": true,
  "enhanced_position": false
}
```

### 6.2 客户端请求（`kind = "req"`）

```json
{
  "v": 1,
  "kind": "req",
  "id": 42,
  "session_id": 1,
  "op": "<op_name>",
  "payload": {}
}
```

| `op` | `payload` 字段 | 响应 `data` 说明 |
|---|---|---|
| `start_session` | `app_name: string`, `pid: u32`, `tid: u32`, `hwnd: u64`, `is_immersive: bool`, `is_password: bool`, `arch: "x64" \| "x86" \| "arm64"` | `{ session_id, status, config }` |
| `end_session` | `{}` | `{}` |
| `echo` | `{}` | `{ session_id, enabled }` |
| `focus_in` | `hwnd: u64`, `pid: u32`, `tid: u32`, `is_password: bool`, `is_readonly: bool`, `is_immersive: bool` | `{ status, config }` |
| `focus_out` | `hwnd: u64` | `{}` |
| `update_input_pos` | `left: i32`, `top: i32`, `right: i32`, `bottom: i32`, `hwnd: u64` | `{}` |
| `key_event` | `keycode: u32`, `mask: u32`, `vkey: u32`, `scan_code: u32`, `is_key_up: bool` | 见 6.3 按键响应结构 |
| `commit_composition` | `{}` | 见 6.3 按键响应结构 |
| `clear_composition` | `{}` | 见 6.3 按键响应结构 |
| `select_candidate` | `index: usize` | 见 6.3 按键响应结构 |
| `highlight_candidate` | `index: usize` | 见 6.3 按键响应结构 |
| `change_page` | `backward: bool` | 见 6.3 按键响应结构 |
| `set_mode` | `ascii_mode: bool`, `full_shape?: bool` | `{ status }` |

### 6.3 服务端响应（`kind = "resp"`）

```json
{
  "v": 1,
  "kind": "resp",
  "id": 42,
  "ok": true,
  "code": 0,
  "error": "",
  "data": {
    "eaten": true,
    "commit": "",
    "preedit": "nihao",
    "cursor": 5,
    "composing": true,
    "status": {
      "ascii_mode": false,
      "composing": true,
      "disabled": false,
      "full_shape": false,
      "schema_id": "sayit_loopback",
      "schema_name": "说吧输入法"
    },
    "config": {
      "inline_preedit": true,
      "enhanced_position": false
    },
    "candidates": [
      { "text": "你好", "comment": "", "label": "1" }
    ],
    "highlighted": 0,
    "page": 0,
    "is_last_page": true
  }
}
```

### 6.4 服务端主动推送（`kind = "push"`，语音流式上屏与状态同步）

通过同一全双工管道由服务端主动下发，TSF 读线程入队后经 STA `HWND_MESSAGE` 窗口派发 `WM_SAYIT_PUSH` 在宿主 UI 线程安全执行 TSF EditSession：

```json
{
  "v": 1,
  "kind": "push",
  "session_id": 1,
  "op": "set_composition",
  "payload": {
    "text": "正在识别的流式文本",
    "cursor": -1
  }
}
```

| `op` | `payload` 字段 | TSF 行为 |
|---|---|---|
| `set_composition` | `text: string`, `cursor: i32`（`-1` 表示末尾） | 非密码框下开启/更新内联组合串与下划线属性，移动光标并上报最新光标 `RECT`；空字符串等价取消 |
| `commit_text` | `text: string` | 非密码框下原生插入 `text` 并结束组合串（不经过剪贴板） |
| `cancel_composition` | `{}` | 清空并结束当前组合串 |
| `update_status` | `ascii_mode: bool`, `full_shape: bool`, `schema_id?: string`, `schema_name?: string` | 同步语言栏图标与 TSF Conversion Compartment |

---

## 七、错误码表

| `code` | 名称 | 含义 |
|---|---|---|
| `0` | `OK` | 成功 |
| `1` | `INVALID_FRAME` | 帧长度非法或 JSON 解析失败 |
| `2` | `UNSUPPORTED_VERSION` | 协议版本 `v` 不支持 |
| `3` | `UNKNOWN_OP` | 未知 `op` 指令 |
| `4` | `SESSION_NOT_FOUND` | 指定的 `session_id` 不存在 |
| `5` | `IME_DISABLED` | 输入法总开关已关闭（客户端应静默放行） |
| `6` | `PROTECTED_FIELD` | 目标会话处于密码框或只读态，拒绝处理/注入 |
| `7` | `INTERNAL_ERROR` | 服务端内部处理异常 |
