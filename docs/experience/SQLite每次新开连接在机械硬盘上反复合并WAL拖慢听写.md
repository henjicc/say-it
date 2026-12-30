# SQLite 每次新开连接在机械硬盘上反复合并 WAL 拖慢听写

## 现象

1. 最初在机械硬盘上，开发者追踪里「保存原文」阶段稳定 170～220ms，「输出到目标软件」也偏长；单独在 SSD 上测写一条历史只要约 11ms。
2. 改用短连接 + `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` 后，长期使用中又出现反向退化：`history.sqlite3` 本体仅几百 KB，但 `history.sqlite3-wal` 膨胀到 20～84 MB，单次写入耗时随 WAL 线性涨到 400ms+（双阶段落盘白白多等约 0.8 秒）。

## 原因

- **最后一条连接关闭触发同步合并**：每次读写都新开短连接时，默认最后一条连接关闭会把 WAL 合并回主库并删除 `-wal`，下一次写入再重建，机械盘上同步落盘约 140ms。
- **`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` 叠加短连接导致 WAL 永不回卷**：最后一条连接关闭时不合并 WAL，但仍会关闭并清理 `-shm`（共享内存索引），从而丢失已回填帧数 `nBackfill`。下一次短连接打开时必须整份扫描 `-wal` 做冷恢复（`walIndexRecover`）并将 `nBackfill` 重置为 0，导致写入永远无法从第 1 帧回卷、只能不断向文件末尾追加；另外 `PRAGMA journal_size_limit` 是连接级设置，短连接快速路径若漏设也会阻止截短。

## 做法

- **保持 `-shm` 常驻而非禁止关闭合并**：
  - 原生端（`native/src/history_db.rs`）改为进程内按规范路径缓存复用单条 SQLite 连接，并在首次打开遇到超过 4 MiB 的遗留 WAL 时主动执行一次 `PRAGMA wal_checkpoint(TRUNCATE)`。
  - Tauri 端（`src-tauri/src/application/history.rs`）保持正式库的一条空闲 WAL 锚点连接（不开启任何事务，不阻塞 checkpoint），并确保每条连接都设置 `PRAGMA journal_size_limit=4194304`。短连接关闭时因锚点存在不会做同步落盘，同时 `-shm` 常驻使 WAL 满 1000 页正常回卷并截短到 4 MiB 内。
- **迁移、重置、损坏恢复与退出前必须先释放持久连接**：
  - 路径比对需规范化（Windows 下忽略大小写并 `canonicalize` 父目录），加锁复查暂停标记消除 TOCTOU 竞态；
  - 迁移（含首次引导原地切换清理旧目录前）、重置数据、损坏备份与进程退出/重启前必须先关闭缓存连接/锚点连接再执行 `PRAGMA wal_checkpoint(TRUNCATE)`，防止 Windows 文件锁导致 `os error 32`。
- 排查这类耗时：先看追踪里的阶段细分与 `-wal` 文件体积，再在**用户实际数据目录所在的盘**上复制一份数据库计时。
