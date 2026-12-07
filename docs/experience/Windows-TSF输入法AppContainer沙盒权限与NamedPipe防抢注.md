# Windows TSF 输入法 AppContainer 沙盒权限与 Named Pipe 防抢注

## 问题背景

在 Windows 上通过 Text Services Framework（TSF）实现系统级输入法时，桌面应用若保持免提权的用户级安装（`$LOCALAPPDATA`）并通过 Named Pipe 与主进程通信，会遇到三类高发且隐蔽的系统边界坑：

1. **UWP / Edge 沙盒无法加载 TSF DLL**：`$LOCALAPPDATA` 下的目录默认缺少 `ALL APPLICATION PACKAGES`（`S-1-15-2-1`）读取与执行权限，导致 COM 注册虽然成功，但 Microsoft Edge、Windows 设置、UWP 搜索框等 AppContainer 进程直接静默拒绝加载输入法。
2. **Named Pipe 放宽给 AppContainer 时存在同机抢注风险**：如果直接用 `GRGW`（含 `GENERIC_WRITE`）给 `AC`（AppContainer）或当前用户授权，`FILE_GENERIC_WRITE` 在 Named Pipe 对象上包含 `FILE_CREATE_PIPE_INSTANCE (0x0004)`，沙盒或低权限进程可能创建同名管道实例劫持通信。
3. **升级或卸载时 DLL 被宿主进程占用导致删除报错**：任意已加载输入法的宿主（记事本、浏览器、资源管理器）都会锁定 DLL 句柄，直接 `DeleteFile` 必报共享冲突。

## 根因与做法

1. **受信任共享目录 + 先锁 ACL 后复验哈希**：
   - 通过 `SHGetKnownFolderPath(FOLDERID_ProgramData)` 获取受信任路径（不依赖可变环境变量），在 `%ProgramData%\SayItIME` 部署 64/32 位 DLL；
   - 先创建目录并调用 `SetNamedSecurityInfoW` 明确授予 `SYSTEM`/`Administrators` 完全控制、`ALL APPLICATION PACKAGES (S-1-15-2-1)` 与 `Users` 只读执行（`GENERIC_READ | GENERIC_EXECUTE`），再复制文件并在受保护目录目标位按内置清单重算 SHA256，消除 TOCTOU；
   - 分别调用 `System32\regsvr32.exe /s` 与 `SysWOW64\regsvr32.exe /s` 注册 64 位与 32 位 COM/TSF Profile。
2. **精确位掩码 SDDL + 同会话校验 + 客户端显式权限**：
   - 管道名按 `ProcessIdToSessionId` 隔离（`\\.\pipe\SayItImePipe_<session_id>`），避免 AppContainer 下用户名解析不一致；
   - SDDL 采用 `D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user_sid})(A;;0x0012019B;;;AC)S:(ML;;NW;;;LW)`：
     - **当前用户 `{user_sid}` 必须保留 `GA`（含 `FILE_CREATE_PIPE_INSTANCE`）**，否则非提权运行的主进程在首个客户端接入后尝试创建第二个管道实例时，Windows 内核会拒绝主进程自身（`ERROR_ACCESS_DENIED`）导致监听循环直接退出、管道从系统消失；
     - 仅对 `AC`（AppContainer 沙盒）限定 `0x0012019B`（排除 `FILE_CREATE_PIPE_INSTANCE = 0x0004`）防止沙盒抢注；
   - **C++ 客户端 `CreateFileW` 绝不能传 `GENERIC_WRITE`**（Windows 内核会将其隐式展开包含 `0x0004`，导致 AppContainer 客户端连接 `0x0012019B` 管道时直接 `ERROR_ACCESS_DENIED`），必须显式请求 `FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | FILE_READ_EA | FILE_WRITE_EA | SYNCHRONIZE | READ_CONTROL`（即 `0x0012019B`）；
   - 启用 `reject_remote_clients(true)`，并在每次 `connect()` 后用 `GetNamedPipeClientProcessId` + `ProcessIdToSessionId` 校验客户端与服务端同属当前桌面会话。
3. **占用文件延迟清理**：
   - 注销 TSF Profile 阻止新宿主加载后，若删除旧 DLL 失败，将其重命名为同目录 `.old.<timestamp>` 并调用 `MoveFileExW(path, NULL, MOVEFILE_DELAY_UNTIL_REBOOT)`；清理历史 `.old.*` 时跳过本次刚生成的延迟条目，避免二次重命名。

## 适用范围

所有在 Windows 上以独立 TSF COM DLL + 主进程 Named Pipe 架构工作的输入法或文本服务模块，以及需要在免提权安装器中按需提权注册系统组件的桌面软件。
