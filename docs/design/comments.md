# 评论、批注与划词笔记

状态：已实现（2026-12-06），只差 §5 的「所有评论」页和文件夹页的「查看评论」（第 4 期；CLI 的 `quiet comments --in` 已能按文件夹列出）。问题收集表 6 票「希望支持评论、批注或划词笔记」，用户列为下个版本 TOP5，按最终态做。

## 0. 结论

- **模型对齐飞书文档**：评论（讨论串）和正文分开存；正文里只有锚点。飞书的锚点是文字样式上的 `comment_ids`，讨论串是 `comment { quote, is_solved, is_whole, reply_list }`。我们照这个来。
- **文字锚点是文字的一个标记**（`Marks::comments`，和粗体、颜色同一层），所以打字、删字、拆段合段、拖动块、剪切粘贴到别处、撤销重做都天然跟着走，不需要另写一套位置变换。
- **整块锚点**（图片、附件、代码块、画板、数据表、表格、分割线这些没有可加标记文字的块）是块上的 `Block::comments`。
- **锚点没了评论不消失**：讨论串单独存；正文里找不到它的 id 时，界面显示「原文已删除」和创建时引用的原文。
- **讨论串不进撤销历史**（和飞书、Google 文档一样，⌘Z 不会撤掉一条评论），但锚点在正文里，删掉带评论的文字再撤销，锚点回来，评论重新挂上。
- **DocxXML** 文件末尾一个 `<comments>`；锚点写成 `<span comment-ids="…">` 和块标签上的 `comment-ids`。
- **Markdown** 正文一个字不改：讨论串和锚点（引用原文 + 前后文）存在 `.quiet/comments/<设备id>/<文档id>.json`，每台设备只写自己的文件，读的时候合并，和设备元数据一样不会产生同步冲突。
- **同步合并**：`merge3` 合并讨论串（按 id 求并集，回复求并集，解决状态取后改的）；锚点先摘下来按引用原文记住，正文合并完再挂回去，所以一边加评论、一边改同一段，不算冲突。

## 1. 数据模型（`fdl_core::comments`）

```rust
pub struct Thread {
    pub id: String,           // "c" + 12 位 base36，文档内唯一
    pub quote: String,        // 锚点文字；保存时刷新成当前锚着的文字，锚点没了就停在最后一次
    pub whole: bool,          // 全文评论（飞书 is_whole），本来就没有锚点
    pub solved: Option<Solved>,   // { by, at }
    pub replies: Vec<Reply>,  // 第一条就是评论本身
}
pub struct Reply { pub id: String, pub author: String, pub at: u64 /* ms */, pub edited: Option<u64>, pub text: RichText }
```

- `Document::comments: Vec<Thread>`，按创建先后排。
- `Marks::comments: Vec<String>`（排好序、去重）。`typing_marks` 不带它：在评论文字末尾接着打字不算进评论，在中间打字算（飞书一样）。
- `Block::comments: Vec<String>`：只给没有可标记文字的块。代码块因为「代码块不带样式」的不变量也用整块锚点。
- 署名：设置里的「评论署名」，默认取系统用户全名；CLI 用 `--author`（Agent 写自己的名字，如 `Claude`、`Codex`）。

## 2. 编辑内核（`editor::Core`）

| 操作 | 说明 |
|---|---|
| `add_comment(author, text)` / `add_page_comment(author, text)` | 给当前选区（文字选区可跨块；块选择时文字块标文字、其余块标整块）挂一个新讨论串，返回 id。不进撤销历史：同时把锚点补进撤销/重做栈里同一块、同一段文字还在的快照，撤销别的编辑时它不掉 |
| `reply_comment` / `edit_reply` / `delete_reply` | 只改讨论串 |
| `solve_comment(id, by)` / `reopen_comment` | 解决 / 重新打开 |
| `delete_comment(id)` | 删讨论串，并从正文和所有快照里摘掉它的锚点 |
| `comments::spans(doc)` | 每个讨论串当前锚在哪些块的哪些区间（整块锚点的区间为空），给渲染、评论栏和 CLI 用；在 `comments.rs`，不是 `Core` 的方法 |

- `keep_outside_history` 保留当前的 `doc.comments`。
- 粘贴、复制块（`fresh_ids`）摘掉锚点：复制带评论的文字不复制评论（飞书一样）。拖动块不摘。
- 不变量（fuzz）：正文里的每个评论 id 都有讨论串；代码块文字没有标记；保存再读回不变。

## 3. 存储

### DocxXML

```xml
<p>正文<span comment-ids="c1a2b3c4d5e6f">被评论的文字</span>继续</p>
<img path=".assets/a.png" comment-ids="c7g8h9" align="center"/>
<comments>
  <comment id="c1a2b3c4d5e6f" quote="被评论的文字" solved-by="韩梅梅" solved-at="2026-12-06T10:00:00.000Z">
    <reply id="r9x8y7" author="韩梅梅" at="2026-12-06T09:00:00.000Z">这里要改<br/>第二行</reply>
    <reply id="r6w5v4" author="Claude" at="2026-12-06T09:05:00.000Z" edited="2026-12-06T09:06:00.000Z">已改</reply>
  </comment>
</comments>
```

- 没有评论就不写 `<comments>`，老文件读写字节不变。旧版 Quiet 会把 `<comments>` 当未知块原样保留（显示成一个未知块），`comment-ids` 属性被忽略。
- 回复正文是行内内容（链接、提及文档都行），和段落同一套读写。

### Markdown

`.quiet/comments/<设备id>/<文档id>.json`：

```json
{ "v": 1, "threads": [ { "id": "c…", "whole": false,
    "quote": ["被评论的文字", 1765000000000],
    "anchor": [{ "exact": "被评论的文字", "prefix": "正文", "suffix": "继续", "block": 3 }, 1765000000000],
    "solved": [{ "by": "…", "at": 1765000000000 }, 1765000000001],
    "deleted": null,
    "replies": [ { "id": "r…", "author": "…", "at": 1765000000000, "text": ["<行内 DocxXML>", 1765000000000], "edited": null, "deleted": null } ] } ] }
```

- 带时间戳的字段写成 `[值, 时间戳]`（混合时钟毫秒，和 `.quiet/meta/` 一样）。打开时把每台设备的文件合并（讨论串、回复按 id 求并集；`quote`、`anchor`、`solved`、`deleted` 和回复的 `text`、`deleted` 取时间戳晚的），再按 W3C Web Annotation 的 TextQuoteSelector 找回锚点：先在 `block` 序号附近找 `exact`，用前后文消歧，找不到就整篇找，再找不到就是「原文已删除」。
- 保存时只写本设备文件里变了的字段（和设备元数据的规矩一样）。
- 文件在 Finder 里改名、移动：id 不变，评论跟着走。外部编辑器改了正文：下次打开按引用原文重新找。
- DocxXML ⇄ Markdown 转换：Markdown → DocxXML 讨论串搬进 `<comments>`；反过来 `Store::convert` 还没写 sidecar，讨论串会丢（旧正文连评论存成了版本），待补。
- `remote::engine::synced` 加上 `.quiet/comments/<设备>/<id>.json`，`own_only` 同理只推本设备的。

## 4. 同步合并（`merge3`）

1. 三份文档各自 `anchors::extract`：摘下锚点，记成 `{id → TextQuote}`。
2. 摘掉锚点的正文照常按块三方合并。
3. 讨论串三方合并：一边新增取那边；两边都有，回复按 id 合并（各自新增的都留，编辑取 `edited` 晚的，删除的删），`solved` 一边改了取那边，两边都改取时间晚的；一边删了讨论串、另一边没动就删，另一边回复过就留。
4. 合并后的正文 `anchors::apply` 挂回锚点：我方的优先，我方没有的用对方的。

## 5. 界面（桌面）

- **正文高亮**：带评论的文字底下一层很淡的黄色（`Theme` 新 token `comment_bg`），选中的讨论串那段加深；已解决的不高亮。整块评论在块右侧边缘一条细竖线。
- **加评论**：选中文字后浮动工具栏里的「评论」按钮、右键菜单「评论」、快捷键 ⌘⌥M（飞书同款）；块菜单里「评论」。弹出评论输入卡片，⌘↩ 发送，Esc 取消。
- **评论栏**：文档有未解决评论时，正文右侧留出 300pt 的评论栏（窗口太窄就收起，只在正文右边缘显示气泡数，点开浮层显示）。卡片纵向对齐锚点所在行，互相挤开不重叠（飞书的做法）；选中一张卡片，正文对应那段加深，其余卡片让位使它对齐锚点。点正文高亮，选中对应卡片并滚到它。卡片里：引用原文（或「原文已删除」）、回复列表、回复框、「解决」勾、更多菜单（编辑、删除、复制链接）。
- **顶栏**：评论图标带数量，点开切换评论栏；评论栏顶部「显示已解决」开关和「全文评论」入口。
- **所有评论**：侧栏/⌘K 的「所有评论」页：按文档分组列出整个文件夹（含子文件夹）的评论，筛选「未解决 / 已解决 / 全部」「我的」，搜索；点一条打开文档并定位。文件夹页的「…」菜单有「查看评论」只看这个文件夹。数据来自 `Store` 的评论索引（打开文件夹时扫，保存时更新）。

## 6. CLI 和 MCP

已实现，以 `crates/cli/src/help.rs` 为准，说明见 [CLI.md](CLI.md)「评论」：

```
quiet comments [DOC] [--in FOLDER] [--status open|solved|all]
quiet comment DOC#REF TEXT [--quote PHRASE [--occurrence N]] [--author NAME]
quiet comment DOC --page TEXT [--author NAME]
quiet comment reply DOC ID TEXT [--author NAME]
quiet comment edit DOC ID --reply RID TEXT
quiet comment solve|reopen DOC ID
quiet comment delete DOC ID [--reply RID]
```

- 署名：`--author`，否则 `QUIET_AUTHOR`，否则系统账户名。
- `quiet run` 的 JS：`doc.comments/comment/reply/editReply/solve/reopen/deleteComment`、`lib.comments`；`quiet call` 的操作名 `comments`、`comment_add`、`comment_reply`、`comment_edit`、`comment_solve`、`comment_reopen`、`comment_delete`。`quiet mcp` 的 `quiet` 工具就是命令行，同样能用。
- `read` 的输出暂不带评论，Agent 读评论用 `quiet comments`。
- 「批注」流程：用户在 Quiet 里划词评论，Agent 用 `quiet comments` 读到，按评论改正文，以自己的名字回复并解决。skill（`skills/quiet-md/`）里写了这套做法。以后 Codex/Claude 插件的「批注」按钮也可以把用户的批注直接写成评论（作者是用户），再交给 Agent。

## 7. 网页、iPad、手机

都是同一个根 crate（GPUI），评论栏和卡片复用；窄屏（手机、iPad 竖屏分屏）不留评论栏，点高亮或顶栏评论图标从底部弹出评论面板，能看、能回复、能解决。

## 8. 分期（全部是最终态的一部分，按依赖顺序施工）

1. 内核：模型、DocxXML、Core 操作和撤销、fuzz、锚点摘挂、Markdown sidecar、merge3、同步路径。
2. CLI / MCP。
3. 桌面界面：高亮、加评论、评论栏、顶栏入口。
4. 所有评论页、文件夹评论、评论索引。
5. 窄屏：网页、iPad、手机的评论面板。
6. 指南（中英）、FORMAT.md、ARCHITECTURE.md、CLI.md。
