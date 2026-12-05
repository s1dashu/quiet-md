# Agent 安全网

状态：设计（2026-12-06），下个版本 TOP5 之一。问题收集表里相关请求十几票：Agent 改笔记时的权限、快照、一键回滚、和人同时编辑的冲突（9）；文件访问隔离、排除敏感配置（2）；改写后验证渲染一致（2）；正文版本历史、差异预览、回滚（2）；只读目录（1）；CSV 表的回写（1）。

目标：外部程序（Agent、脚本、同步）改了文档库，用户随时知道谁在什么时候改了什么，能看差异，能一键退回，单篇或整批都行；用户能把文件夹或文档设成只读或不让 Agent 碰；Agent 改到用户正在写的那篇时实时合并或标出冲突，不静默覆盖。CLI 和 MCP 能查、能退。

## 现状（2026-12-06 摸底）

有：每次保存的快照（`versions.rs`，`.quiet/history/<id>/`）、版本抽屉（预览、高亮、恢复）、外部改动读进来时强制快照（`Store::refresh_external`）、CLI 一次命令一次提交且经 `Store` 写锁和快照、提交前文件变了就停（`conflict`）、`quiet history` / `restore`、按块三方合并 `merge3`（只给同步用）、云同步的冲突条（`src/cloud/ui/conflict.rs`）。

缺：

1. 快照和写入不记「谁、为什么、哪一批」。同步、Agent、脚本的改动在库里看起来一样。
2. 没有跨文档的时间线，也没法整批退回。文件操作撤销只在窗口内存里，最多 100 步，只管树和标题。
3. 没有只读或受保护的设定，CLI、MCP、同步都没法遵守。
4. 正在编辑时被外部改了：DocxXML 拒绝保存，弹「重试 / 另存副本 / 重新载入」；Markdown 直接用编辑器的版本覆盖外部改动（外部版本只剩一份快照）。不合并。
5. 接收外部改动会清空撤销栈，用户没法 ⌘Z 退掉 Agent 的改动。
6. 不走 CLI、直接改文件的程序（Agent 的 Edit 工具、脚本、git checkout）改的不是打开的那篇时，旧内容丢了：库里没有它的基线。
7. CLI 的多文档提交不是原子的；CLI 改数据库不存快照；提交前的冲突检查在加锁之前。

## 设计

### 1. 来源和批次（core：`provenance.rs`、`journal.rs`）

每次写入带一个 `Actor`：

```rust
pub struct Actor { kind: ActorKind, name: String, detail: Option<String> }
pub enum ActorKind { App, Cli, Mcp, Script, Sync, External }
```

- 应用：`App`（设备名）。
- CLI：`Cli`；按环境变量认出在哪个 Agent 里跑：`CLAUDECODE` → Claude Code，`CODEX_*` → Codex，`CURSOR_*` → Cursor，`GEMINI_CLI` → Gemini CLI，否则看父进程名；`QUIET_ACTOR=<名字>` 可以显式指定。`quiet run` 是 `Script`。
- MCP：`Mcp`，名字取 `initialize` 的 `clientInfo.name`。
- 同步：`Sync`（云端设备名 / GitHub）。
- 不知道是谁（直接改文件的外部程序）：`External`。

一次 CLI 命令、一次 `quiet run`、一次同步、应用里一次批量操作（导入、移动一组）是一个**批次**（`batch: Uuid`）。

**变更日志**：`.quiet/journal/<device>/<YYYY-MM>.jsonl`，每行一条，只追加：

```json
{"t":1796...,"batch":"…","actor":{"kind":"cli","name":"Claude Code"},"op":"save","id":"<doc>","path":"工作/周报.md","before":"<快照名>","after_rev":"a1b2c3…","lines":[+3,-1]}
```

- `op`：`save`、`create`、`rename`、`move`、`trash`、`untrash`、`restore`、`protect`、`rollback`、`table`（数据库改动）。
- `before`：这次写入之前的快照名（每次外部写入都强制快照，见下）；回滚靠它。
- 按设备分文件，和 `.quiet/meta/<device>/` 一样，同步时各写各的不冲突；日志跟着文件夹走（文件夹自包含）。
- 保留：默认 90 天 / 每库 20 MiB，超出删最旧的月份文件；被引用的快照在日志过期前不被版本上限挤掉（`versions` 的修剪跳过日志里最近 N 批引用的快照）。

**快照附带来源**：`versions.rs` 给快照加 `<name>.who` 旁注（JSON：actor、batch、reason），版本抽屉和 `quiet history` 显示「Claude Code · 3 分钟前」。旧版本不读这个文件，不需要改 FORMAT。

### 2. 外部改动都留底（core：`shadow.rs`；app：`disk_watch` 接入）

外部程序直接改文件时，改之前的内容必须还在。

- **影子副本**：本机应用数据里（`<local data>/quiet-md/shadow/<library-id>/`）按内容哈希存每篇文本文档（`.md`、`.xml`、`.excalidraw`，单篇 ≤ 4 MiB）最近一次见到的内容，压缩存放，总预算默认 500 MiB，按最久没变的先淘汰。只在本机：外部程序在本机改的，本机知道改前是什么就够了。
- **填充**：应用扫描文件夹时（已经在读文件解析标题和链接）顺手写影子；新库首扫在后台慢慢补。
- **发现改动**：已有的 `disk_watch` + 轮询发现文件变了（mtime/size），不是本应用写的（对照 `Store` 的写入记录）→ 从影子取出旧内容存成快照（`External` 或日志里匹配到的 actor）→ 写一条日志 → 更新影子。
- CLI 经 `Store` 写入本来就会快照，同时写日志，所以影子只是兜底「不走 CLI」的那类。

### 3. 只读和保护（core：`Meta` 新字段，`Store` 统一检查）

```rust
#[serde(default)] pub guard: Guard   // Meta，文档和文件夹都有
pub enum Guard { #[default] None, AgentReadOnly, AgentHidden, ReadOnly }
```

- `AgentReadOnly`：Agent（CLI、MCP、脚本、插件）能读不能写。
- `AgentHidden`：Agent 看不到（不列出、不搜到、不能读）——放密码、日记、敏感配置。
- `ReadOnly`：谁都不能改，应用里也是只读打开，要先在应用里解锁。
- 文件夹的设定管到里面所有东西，子项只能更严不能更松。
- **在 `Store` 一层统一检查**：所有写方法拿到写锁后检查目标及祖先的 guard 和本次写入的 actor；不允许就返回 `Error::Guarded`。CLI/MCP 映射成错误码 `protected`（退出码 1），消息说明是用户设的、怎么在应用里改。同步引擎写入受 `ReadOnly` 约束吗：同步是用户自己另一台设备的改动，不拦，但照样记日志、留快照。
- **Agent 只能加严不能放松**：`quiet protect` 可以把东西设成更严，`unprotect` 只能在应用里做（CLI 收到会报 `protected`，提示去应用里改）。
- `Meta` 新字段带 `serde(default)`；旧版本不认识这个字段，会照常写（只是不执行保护），不会误读布局，不改 FORMAT。CHANGELOG 和设置里写明「保护需要 0.3 及以上」。
- 本机还可以全局设「Agent 默认只读」（设置 › 连接 Agent）：开了以后，没明确放开写入的文件夹 Agent 都只能读。

### 4. 正在编辑时被改：实时合并，不静默覆盖（app：`app.rs` 的 `refresh_external` / `flush`）

- 没有未保存的改动时：照旧读入外部版本，但**不清空撤销栈**：把外部版本当成一次编辑压进撤销栈（`Core::replace_document` 新方法：checkpoint 后换文档，尽量保留光标——按块 id 和文字偏移映射），用户 ⌘Z 就能退掉 Agent 的改动。顶部出一条提示「Claude Code 刚改了这篇 · 查看改动 · 撤销」。
- 有未保存的改动时：`merge3(基线, 编辑器里的, 磁盘上的)`：
  - 干净合并 → 直接换成合并结果（同样压进撤销栈），保存，提示「已合并 Claude Code 的改动」。
  - 有冲突 → 合并结果里冲突的块先保留用户这边，冲突条（沿用云同步的 `conflict.rs`）列出每处：保留我的 / 用对方的 / 两个都留；全部处理完再保存。期间自动保存暂停，不覆盖磁盘。
- Markdown 现在「编辑器覆盖外部改动」的路径改成同样的合并。
- 冲突的另一边总会留快照，日志里记一笔 `merge`。

### 5. 时间线、差异、回滚（app：新视图「改动记录」；core：`rollback.rs`）

- 入口：侧栏底部「改动记录」（和回收站同级），文档菜单「这篇的改动记录」，提示条上的「查看改动」。
- 时间线按批次分组：「Claude Code · 今天 14:02 · 改了 5 篇、新建 1 篇」，可按来源、文件夹、时间筛选。展开看每篇的 +/- 行数。
- 点一篇：右侧差异预览（沿用版本抽屉的只读预览和高亮，补上删除块的标记）。
- **回滚**：「退回这一篇」「退回这一批」。回滚 = 把这批里每篇恢复到 `before` 快照、撤销新建（移到回收站）、撤销移动和改名（沿用 `file_history` 的检查）。回滚本身是一个新批次（actor = App，op = rollback），所以回滚也能再退回。
- 回滚前检查每篇在那批之后还有没有被改过：没改过直接退；改过了用 `merge3(批次后的版本, 现在的, 批次前的)` 只撤掉那一批的改动，有冲突就列出来让用户选。

### 6. CLI 和 MCP

- `quiet activity [--since 2h|DATE] [--actor NAME] [--in FOLDER] [--doc DOC] [--limit N]`：列批次。
- `quiet activity show BATCH [--doc DOC]`：这一批的每篇改动和差异。
- `quiet undo BATCH [--doc DOC] [--dry-run]`：退回一批或其中一篇（规则同上，冲突时报 `conflict` 并列出）。`quiet undo --last` 退回本 actor 最近一批。
- `quiet protect PATH --agent-read-only|--agent-hidden|--read-only`；`quiet protect --list`。
- 每次写入的输出加 `batch` 字段，提示 Agent「改错了用 `quiet undo <batch>`」。
- MCP 的 `quiet` 工具同样能用这些子命令。
- 写后验证（「改写后验证渲染一致」）：提交后重新读回每个写入的文件，解析再序列化，和要写的文档比较；不一致就报 `verify` 警告并自动退回这一批。`quiet check` 已有的检查也跑一遍新写的文件。
- skill（`skills/quiet-md/`）补「改错了怎么撤、哪些地方不能碰」。

### 7. 顺带修

- CLI 多文档提交用 `Store::batch` 包起来，冲突检查挪到锁里面。
- CLI 改数据库前存表快照（`snapshot_table`）。
- 白板快照的扩展名（现在误存成 `.xml`）改对。
- 版本抽屉标出删除的块。

## 不做（这版）

- CSV 建的表被 Agent 改了笔记后字段回写（1 票）：属于数据库的「笔记字段双向同步」，另开。
- 插件系统：仓库里没有插件，`Guard` 的检查在 `Store` 一层，以后的插件自然遵守。

## 施工线

store.rs、app.rs 是热点，按顺序进。

| 线 | 内容 | 主要文件 | 依赖 |
|---|---|---|---|
| A 地基 | Actor、批次、日志、快照旁注、Guard 字段和 Store 检查、CLI 认出 Agent、CLI 提交原子化 | core `provenance.rs` `journal.rs` `versions.rs` `store.rs`、cli `session.rs` | — |
| B 影子和外部改动 | 影子副本、外部改动留底和记日志 | core `shadow.rs`、app `disk_watch.rs` `shared_store.rs` | A |
| C 编辑中合并 | 撤销栈保留、提示条、merge3 接入、冲突条 | app `app.rs` `editor/view.rs`、core `editor/core.rs` | A |
| D 时间线和回滚 | 「改动记录」视图、差异预览、回滚（core `rollback.rs`） | app 新 `activity.rs`、`history.rs` | A |
| E 保护的界面 | 侧栏和文档菜单设保护、只读打开、设置里「Agent 默认只读」 | app `sidebar.rs` `docmenu.rs` `settings.rs` | A |
| F CLI/MCP | `activity`、`undo`、`protect`、写后验证、skill 和文档 | cli | A、D 的 core 部分 |

A 先做完推 main，B–F 并行。每条线改 core 的编辑内核就加跑 `FDL_FUZZ_SEEDS=2000`；测试一律临时库。
