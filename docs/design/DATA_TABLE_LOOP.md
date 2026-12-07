# 数据库表格优化：借鉴 Loop 的形态

状态：已被 [DATA_TABLE_REDESIGN.md](DATA_TABLE_REDESIGN.md) 取代（2026-12-01）。本文只保留为 Loop 表格的调研记录，不再作为实现依据。对照微软 Loop 的 Table 组件与现状（`crates/core/src/table`、`src/table`），给出改进方案。存储和引擎沿用 [DATA_TABLE_V2.md](DATA_TABLE_V2.md)，定位沿用 [DATA_TABLE_DIRECTION.md](DATA_TABLE_DIRECTION.md)：数据表是用户和 Agent 共同维护的结构化数据集，不降级成无类型网格。和代码对不上时以代码为准。

## 一、问题

引擎已经完整：23 种字段、公式、关联/查找引用、筛选/排序/分组/统计、SQLite 格式 2、CLI 写入接口。问题不在能力，在入口。

1. **内嵌块像一个小应用。** 文档里的数据库块默认带一行标题（图标、表名、工具图标，`src/table/menus.rs::inline_header`）、行号列和统计栏，和正文不是同一条基线。
2. **创建门槛高。** 新建默认 5 列 × 5 行（`model.rs::blank_table_in`），先配置、后录入。
3. **加字段先选类型。** 23 种类型摊在一个选择器里（`fields.rs`），录入前要做配置。
4. **块级视图缺失。** `TableRef` 只有 `src / table / view / height / width`，同一文件的所有块共享一个视图条件，无法"这页看这些、那页看那些"。

## 二、Loop 的 Table 组件：事实

- 它是**文档里的一块可协作表格**，不是数据库：列类型少，数字列底部只有 Sum / Average / Count / Min / Max 几个统计（[Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5231813/can-tables-inside-a-loop-component-do-formulas)），2024 年才加上筛选（[Tech Community 报道](https://developer.cloud.tencent.cn/news/1354480)），没有计算列、关联、查找引用（[Microsoft Q&A](https://learn.microsoft.com/en-au/answers/questions/5228527/does-loop-support-a-database-support-many-differen)）。
- 做对的是形态：斜杠即插入、空白即开始用、没有标题行，表格左上方只有一行极简工具（拖动柄、表设置、排序、筛选、移动、更多），与表格同起点、不压住单元格（[Tech Community 的筛选发布图](https://techcommunity.microsoft.com/blog/microsoft365insiderblog/introducing-filters-in-microsoft-loop-tables-and-boards/4225058)）；同一块粘到别的页面、聊天、邮件里，还是同一份数据。
- 短板恰好是 Quiet 的机会：**筛选是全局的**，同一个组件嵌到几个页面，改一处筛选所有地方一起变（[Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5313816/loop-table-personal-filter)）；表头不能换行、不能调高（[Microsoft Q&A](https://learn.microsoft.com/pt-br/answers/questions/5584366/ajuste-do-cabe-alho-na-tabela-do-loop)）。

**Loop 表格的能力清单（2026-12 核对）：**

- 字段只有六种：Text / Number / Date / Person / Vote / Label；列头菜单可重命名、改类型、向左/右插入、升/降序、删除、调列宽。
- 工具条一行，位于表格左上：拖动柄、表设置（网格图标 + 下拉）、排序、筛选、移动、更多。
- 筛选：多条件 AND，图标带规则数；作用于整个组件，所有嵌入处共享（2024 年上线）。
- 统计：数字列底部 Sum / Average / Count / Min / Max 下拉。
- 记录：行首展开进入详情视图；`+ New` 加行，表格底部常驻。
- 只有表格视图（Board 是另一种组件）；无分组、无多视图、无块级筛选。
- 单元格文本可加粗、改色，但列头不换行、行高不可调、不能合并单元格、不能冻结列、无计算列/公式。

**结论：学形态，不学功能。** 数据表的能力保持；把进入成本与内嵌观感降到 Loop 水平，并补上 Loop 做不到的块级视图。

## 三、现状与差距

| 维度 | Loop | Quiet 现状 | 结论 |
|---|---|---|---|
| 创建 | `/table` 得到空白表格 | 5 列 5 行，先建字段选类型 | 降到 1 列 1 行，输入生长 |
| 内嵌外壳 | 无标题，左上角一行工具，无行号 | 标题行 + 悬浮工具 + 行号 + 统计栏 | 去外壳，工具改为左上常驻一行 |
| 字段类型 | 少而自动 | 23 种，先配后用 | 常用置顶 + 粘贴推断 |
| 视图 | 全局筛选（短板） | 单一视图，无块级条件 | 加块级 `where`，做成优势 |
| 统计 | 每列底部一个下拉 | 底部统计栏，仅全屏可见 | 列头加轻入口（P3） |
| 规模 | 几十到几百行 | 几千到几万行，虚拟滚动 | 保持 |
| 协作 | 实时多人、跨应用 | 本地文件 + SQLite | 不做 |

Quiet 文档里的**普通表格块**（`BlockKind::Table`，支持合并单元格、底色）已经覆盖 Loop 那种轻表格用例。数据库该保持"类型化数据集"的差异，不向下兼容。

## 四、方案

### P0 内嵌块去外壳（1–2 天）

目标：文档里的数据库块看起来就是一张表。

1. **隐藏标题行。** 内嵌时不再有单独的标题行；工具收成表格左上方的一行，占自己的行高（不悬浮、不压住表头），左对齐：表设置 / 排序 / 筛选 / 全屏 / …；分组、填色、行高留在全屏，保持这一行只有 Loop 那样的五个入口。表名不显示（文件名在侧栏；页内自建的表可在「…」里重命名）。
   - 文件：`src/table/menus.rs::inline_bar`、`src/table/mod.rs::render`、`src/editor/datatable.rs`
2. **隐藏行号列。** 内嵌不画 gutter（`GUTTER_W = 56`，`style.rs`），全屏保留；行勾选、整行拖动只在全屏。
   - 文件：`src/table/grid.rs::cols` 增加"内嵌"参数
3. **行高。** 内嵌固定 `RowHeight::Fit`（每行按内容测高），全屏按视图设置；块高上限 `INLINE_MAX_ROWS_H` 不变。
4. **统计栏只留全屏。**
5. **空表 1 列 1 行**，随输入生长（与 P1 一起改）。

验收：嵌在笔记里的块与正文同一基线、无标题行、无行号；连续录入 3 行不需要打开任何面板；截图对比。

### P1 创建与录入零配置（2–3 天）

1. **新建默认 1 列 1 行。** `Base::blank_table_in` 改为 1 列 1 行；同步 CLI `table new`、`sample.rs`、测试与 fuzz 的预期。
2. **粘贴自动扩列。** 现在 `keys.rs::paste` 只写入选区覆盖的已有列；改为溢出时按内容加列，一次最多 +20 列，超出提示；新列类型按第一行内容推断（复用 `field.rs` 的推断）。
3. **类型菜单常用置顶。** `FieldType::ALL` 的飞书顺序不动；UI 顶部加"常用"一组（文本、数字、单选、多选、日期），其余按原分组折叠进"更多类型"；标题列锁定文本不变。
4. **新建后聚焦标题格**，直接打字。
5. Tab 到最后一列自动加列属于键盘行为变更，按项目规则要单独确认，不放进默认方案。

验收：`/数据库` → 录入第一行不超过 2 次操作（插入 + 打字）。

### P2 块级视图参数（3–5 天，差异化价值最高）

1. **数据。** `TableRef` 增加 `where: Option<String>`（DocxXML 属性 `where`），默认 None。
2. **语法。** 复用 CLI 的 `--where`：`Field OP Value`，多条用 `;` 分隔，字段名里的 `;`、`=` 用反斜杠转义；OP 支持 `= != ~ !~ > >= < <= empty notempty before after`（也认 等于 / 不等于 / 包含 / 不包含 / 为空 / 不为空 / 早于 / 晚于）；日期支持 `today this_week past_7 …`。
   - `split_cond` 从 `crates/cli/src/tables.rs` 提取到 `crates/core/src/table`（如 `query::parse_where`），CLI 和 block 共用一套，不再各写一份。
3. **渲染。** 新增 `query::run_where(base, t, view, extra: Option<&Filter>)`，或在调用处 clone view 合并条件（与 CLI 现在的做法一致：`Filter { all: true, conds }` 前插）。所有消费点走同一个入口：
   - 网格渲染
   - 卡片缩略 `Still::of`
   - Markdown / HTML 导出 `block_markdown` / `block_grid`
   - 打印
4. **按字段名存，不存 FieldId。** 字段改名或删除后条件失效；块头显示"筛选条件失效"并可一键清除或重选，不静默忽略。
5. **交互。** 内嵌块悬停工具加"筛选此页"，复用 `panels::Kind::Filter`；改动写进 `TableRef.where`，不写回文件里的视图。全屏视图的筛选仍写入文件。
6. **兼容。** 旧文件无 `where` 照常；`all-blocks.xml` 增加带 `where` 的规范写法并保持字节级往返；`fuzz_tests.rs` 的 `step` 加文档层的随机块级条件。
7. **边界。** `where` 只影响显示与导出：不改记录、不改视图配置；搜索（`block_text`）仍收录全表；增删改不受影响。

验收：同一份「X 反馈」表在两个页面各配不同 `where`，互不影响；改文件里的视图筛选后，两个块的条件仍各自生效；导出按各块条件。

### P3 细节（看反馈）

- 列头右侧的统计快捷下拉（对应 Loop 每列底部的 Sum 下拉；Quiet 已有统计栏，只是入口远）。
- 列头允许两行（名称 + 类型）。

## 五、明确不做

- 实时多人协作、跨应用组件（本地文件 + SQLite 的定位不同）。
- 把数据库降级成无类型网格（普通表格块已覆盖；数据库的差异是类型化数据集）。
- 多视图页签、看板 / 日历 / 甘特（既定方向不做）。

## 六、兼容与影响面

- **DocxXML**：`TableRef` 新字段一律 `#[serde(default)]`；`all-blocks.xml` 加规范写法；旧文档读入不受影响。`store::FORMAT` 不动（文档 block 的变化不影响库布局）。
- **指南**：`shared-mock/guides/src/07-data-tables.xml` 中英两份同步"新建默认 1 列"；改 UI 后按 `shared-mock/guides/shots/shots.sh` 重拍截图。
- **测试**：`scripts/check.sh` 零警告；动了编辑引擎则 `FDL_FUZZ_SEEDS=2000 cargo test --release random_edits`；`all-blocks.xml` 字节级往返。
- **CLI**：`quiet table new` 默认 1 列；where 语法统一后 `help.rs` 同步。

## 七、排期建议

P0 1–2 天，P1 2–3 天，P2 3–5 天，P3 看反馈。

建议先做 **P0 + P2**：P0 让嵌入体验接近 Loop，P2 把 Loop 的缺陷变成 Quiet 的优势，两项合起来是一次能对外讲的更新；P1 在同一轮收尾。

## 八、实现记录（2026-12-01）

- **P0 已做**：内嵌块去掉标题行、行号 gutter 和外框，网格直接落在正文里；工具收成表格左上方的一行，占自己的行高、左对齐、常驻显示，按 Loop 精简为表设置 / 排序 / 筛选 / 全屏 / … 五个入口（分组、填色、行高留在全屏），不悬浮也不遮表头；行高固定“适应内容”，统计不再常驻，块高上限不变。
- **P1 已做**：新建默认 1 列 1 行，创建后直接聚焦首格；在末列粘贴多列内容时自动补列，并按内容推断类型；字段类型菜单把文本 / 数字 / 单选 / 多选 / 日期置顶为“常用”。
- **P2 已做**：`TableRef` 增加块级 `filter`，存为 DocxXML 的 `where` 属性；语法与 CLI `--where` 完全一致，只作用于这一处，不改文件里的视图；撤销会跟随块恢复。
- **P3 已做**：列头名称允许两行、与类型同处；列头悬停出 sigma，直接打开该列统计（求和 / 平均 / 计数 / 最小 / 最大，按类型给出）；「…」菜单增加“重命名表格”（仅页内自建的表）。
- **未做**：在末列按 Tab 自动加一列。它会改变表格的键盘边界，先看实际录入反馈再定。
- **验证**：`scripts/check.sh`（release 测试、指南往返、全 target clippy 零警告）；`FDL_FUZZ_SEEDS=2000` 的随机编辑；`all-blocks.xml` 字节级往返。
