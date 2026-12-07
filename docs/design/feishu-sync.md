# 设计草案：与飞书文档、飞书知识库双向同步

状态：用户已批准（2026-12-06，经总控转达），按 §11 的决策施工。

来源：用户问题收集表第一名，被提到 23 次：「希望与飞书文档或知识库双向同步」。

调研依据：飞书开放平台官方文档（`open.feishu.cn/llms.txt` 及各页的 `.md` 版本，2026-12-05 读取）、飞书官方开源的 `larksuite/cli`（MIT，2026-12-05 的 main）。在线接口还没有实际调用过，凡是标「待验证」的结论都要在第 8 节的在线验证里确认。

---

## 0. 一页结论

**可行，而且比一般笔记应用接飞书容易得多。** 原因只有一个：Quiet 的原生格式 DocxXML 就是飞书的文档 XML。飞书 2026 年新出的 `docs_ai` 接口（官方 lark-cli 的 `docs +fetch` / `+update` 走的就是它）直接以这种 XML 读写文档，还能按块 ID 插入、替换、移动、删除。离线验证里，飞书官方给出的 XML 样例几乎原样进出 Quiet 的解析器（§8.1）。

**最大的难点不是格式，而是接入门槛：**

1. **用哪个飞书应用的身份接入。** 飞书的接口必须挂在一个「应用」上。全网用户都能装的「商店应用」要 ISV 资质（企业主体）和飞书审核，企业用户还要各自的管理员批准安装；「自建应用」只能在建它的那个企业里用。官方 lark-cli 的解法是：用户扫码确认，飞书在用户自己的租户里**自动注册一个个人应用**（§3.2 路线 B）。这条路不需要我们的服务器，但接口还没写进公开文档。
2. **`docs_ai` 接口也没写进公开文档索引。** 官方 CLI 在用，但没有公开的参考页和频控说明。公开、稳定的是老的 docx v1 块接口（JSON），能力更弱（没有「移动块」，改块类型要删了重建）。方案把两者都放在同一层接口后面，`docs_ai` 不可用时退回 docx v1。
3. **频控按「每个应用、每个租户」算。** 写接口每租户每秒 3 次，单篇文档每秒 3 次编辑；读接口每租户每秒 5 次。个人用户无所谓；一个企业里很多人共用同一个商店应用时，轮询会互相挤占，必须靠事件推送。

**推荐路线：**

- **架构**：飞书作为一个独立的「连接器」，不塞进现有的 `SyncRemote`（那是 Git 式的整库提交模型）。按文档做块级三方合并，直接复用现有的 `merge3`、冲突提示条、同步状态和调度。本地文件始终是真身，飞书是另一份副本。
- **接入**：默认走路线 B（扫码自动注册个人应用，内容直连飞书，不经过我们的服务器），路线 C（自己填 App ID/Secret）兜底；同时去办 ISV 资质，做路线 A（Quiet 官方商店应用 + Cloudflare 中转事件）作为企业用户的最终形态。
- **范围**：最终形态三种都做：单篇文档、Quiet 文件夹 ⇄ 知识库节点树（子文档正好对应飞书的父子页面）、整个知识空间。
- **先做在线验证**（§8.2），要用户本人点一次「授权」。

---

## 1. 现状

### 1.1 Quiet 里已有的飞书相关能力

| 能力 | 位置 | 和本功能的关系 |
|---|---|---|
| **DocxXML 原生格式** | `crates/core/src/docxml.rs`，FORMAT.md | 就是飞书文档 XML。未知元素原样保留成 `BlockKind::Raw`，行内未知元素也原样保留，所以飞书独有的块（任务、会话卡片、OKR、html5-block…）拉下来不会丢，推回去也还在 |
| 粘贴 | `paste.rs`（`lark-doc` 类名、`data-lark-language`） | 从飞书网页复制的 HTML 能识别；同步不用它 |
| 子文档 | FORMAT.md「Child pages」：`Plan/Plan.xml` + 同目录其余文件是它的子页面 | 正好对应知识库「节点下挂子节点」。当初就是为兼容飞书做的 |
| 飞书主题 | `assets/themes/feishu.css`、`src/feishu_theme.rs` | 视觉对齐；同步不依赖 |
| 字数统计、表格选择、折叠等交互 | `doc_stats.rs`、`table/` 等 | 都按飞书做，和同步无关 |
| 导入 | `guide_import.rs`、`markdown.rs`、`siyuan/` | 没有飞书导入。飞书导出的 docx/Markdown 可以走现有导入，但那是一次性的 |

### 1.2 现有同步架构

- `crates/core/src/remote/`：`Http`（curl / ureq / iOS 各一份）、`SyncRemote`（「一个仓库的一个分支」：head、tree、blob、commit，Git 式整库快照）、`engine::sync`（拉取 → 逐文件三方合并 → 推一个提交），实现有 GitHub 和 Quiet 官方云（`remote/cloud/`）两种。
- 合并：`merge3(base, ours, theirs)`（`crates/core/src/merge.rs`），按块对齐（LCS + 相似度）、递归合并容器、同一块两边都改就取我方并记冲突。冲突记录和提示条在 `remote/cloud/conflict.rs` 和桌面界面里。
- 调度：桌面运行时每个文件夹一个同步线程 + 文件监听 + WebSocket 推送（cloud-sync.md §6.3）。
- 状态与界面：设置 › 同步 一页管所有文件夹（cloud-sync.md §0.1），侧栏标题旁的状态图标，冲突提示条「这一段在 <设备名> 上也改过」。

**有没有可插拔的「远端」？** 有 `SyncRemote` trait，但它是「整个文件夹 = 一棵 Git 树」的模型：远端存的是文件字节，有提交、有父提交、有内容寻址的 blob。飞书不是这样：没有整库快照，没有提交，单位是「一篇文档 = 一棵块树 + 一个递增的 revision」，目录结构是另一套 API（知识库节点、云空间文件夹）。硬套 `SyncRemote` 等于在飞书上模拟 Git，写一次要重建整篇文档，块 ID、评论锚点全丢。所以飞书做成**并列的连接器**，复用的是下面几层，不是 trait 本身：

| 复用 | 不复用 |
|---|---|
| `Http` 及其三个实现、`Error` 分类（Offline / Auth / RateLimited …） | `SyncRemote`、`engine::sync` 的整库提交流程 |
| `merge3` 和冲突记录、冲突提示条 | 对象格式、分块上传 |
| 同步运行时的线程、文件监听、状态模型、状态图标 | Quiet 云的账号和配额 |
| `docxml::parse` / `serialize`、`markdown::losses` 的「列出会丢什么」做法 | |

---

## 2. 飞书开放平台调研

### 2.1 文档（docx）

两套接口：

**A. docx v1 块接口（公开、稳定，2022 年起的新版文档接口）**

| 接口 | 要点 |
|---|---|
| `GET /docx/v1/documents/:id` | 标题和最新 `revision_id`。每租户 5 次/秒 |
| `GET /docx/v1/documents/:id/blocks` | 全部块，JSON，分页每页最多 500；可指定 `document_revision_id`（读历史版本要编辑权限）。5 次/秒 |
| `POST …/blocks/:block_id/children` | 在某块下按 `index` 插入子块，一次 1–50 个。3 次/秒 |
| `POST …/blocks/:block_id/descendant` | 一次插入带嵌套的块树，最多 1000 个，临时 ID 换真实 ID（`block_id_relations`） |
| `PATCH …/blocks/:block_id`、`PATCH …/blocks/batch_update` | 改文字（`update_text_elements`，**块 ID 不变**）、改样式、表格增删行列/合并、分栏增删列/改比例、换图（`replace_image`）、换附件。批量一次最多 200 个块，不能重复 |
| `DELETE …/children/batch_delete` | 按下标区间删子块 |
| `POST /docx/v1/documents/blocks/convert` | Markdown/HTML 转块（只覆盖文本、标题、列表、代码、引用、待办、图片、表格） |

所有写接口都带 `document_revision_id`（-1 = 最新）和幂等的 `client_token`，返回写后的新 revision。**没有「移动块」和「改块类型」**：只能删了重建，新块 ID 不同，挂在上面的评论会脱钩。单篇文档的编辑（创建、删除、更新）合计每秒 3 次，超了返回 429。

块类型（50 多种）和创建/读/改的支持情况见官方「文档概述 › 使用限制」。和 Quiet 有关的结论：图片、文件只能先建空块、再以块 ID 为父节点上传素材、再 `replace_image`；分栏列、表格单元格不能直接作为子块插入，要走父块的 insert 请求；高亮块（callout）只能容纳文本、标题、列表、待办、引用；**流程图/UML（diagram）块不能创建也不能读**；任务块只能读 ID；画板块能建能读 token，内容走画板接口。

**B. `docs_ai` 接口（官方 lark-cli 在用，未写进公开文档索引）**

| 接口 | 要点 |
|---|---|
| `POST /docs_ai/v1/documents/:id/fetch` | `format: xml \| markdown`；`export_option.export_block_id` 带上块 ID，`export_style_attrs` 带样式；可按 `outline / section / range / keyword` 局部读取；返回 `revision_id`、`content`（XML）、`reference_map`（资源和评论的旁注） |
| `PUT/PATCH /docs_ai/v1/documents/:id` | 指令：`str_replace`、`block_insert_after`、`block_replace`（单块或同父连续区间）、`block_delete`、`block_move_after`（**支持所有块类型的移动**）、`block_copy_insert_after`、`append`、`overwrite`；带基准 `revision_id`；返回新 revision、新块列表、`warnings`（有降级时）、`partial_success` |
| `POST /docs_ai/v1/documents` | 用 XML 新建文档，父位置可以是云空间文件夹、知识库节点或 `my_library` |

XML 语法（lark-cli `skills/lark-doc/references/lark-doc-xml.md`）和 Quiet 的 DocxXML 是同一套标签：`title`、`p`、`h1`–`h9`、`ul/ol/li`、`checkbox`、`blockquote`、`pre/code`、`hr`、`img`、`source`/`figure`、`table/colgroup/thead/tbody`、`grid/column width-ratio`、`callout emoji background-color border-color`、`latex`、`cite type="user|doc"`、`whiteboard`、`sub-page-list`、`bookmark`、`button`、`time`… 颜色名也一样（`light-orange` 这类）。

**结论**：`docs_ai` 是同步的理想底座（格式零转换、能移动块、能局部读）；但它没有公开文档和频控承诺，要在线验证它对第三方应用是否开放、需要什么权限。方案在连接器内部抽一层 `FeishuDoc`（§4.3），两套接口各一个实现。

### 2.2 知识库（wiki v2）

| 接口 | 要点 |
|---|---|
| `GET /wiki/v2/spaces` | 能访问的知识空间（团队空间；旧版个人空间已下线）。100 次/分钟 |
| `GET /wiki/v2/spaces/:space_id/nodes?parent_node_token=` | 子节点，每页最多 50；每个节点带 `obj_token`、`obj_type`（docx/sheet/bitable/file…）、`has_child`、`obj_edit_time`、`node_type`（实体/快捷方式）。100 次/分钟 |
| `GET /wiki/v2/spaces/get_node` | 由节点 token 查 `obj_token`（docx 的 `obj_token` 就是 `document_id`） |
| `POST …/nodes`（创建）、`…/move`（带子节点跨空间移动）、`…/update_title`、`…/copy` | 100 次/分钟 |
| `move_docs_to_wiki` | 云空间文档挪进知识库（异步任务） |

公开接口里**没有删除知识库节点**（待验证：用云空间的删除文件接口删它挂载的 docx 是否连带删节点）。

`obj_edit_time` 是做「整棵树哪些文档变了」的廉价办法：一个 50 节点的目录一次请求就知道谁改过，不用逐篇查 revision。

### 2.3 事件订阅

- 文档事件要逐个文件订阅（`POST /drive/v1/files/:token/subscribe`），**只有文档的所有者或管理者能订阅**；之后有「文件编辑」`drive.file.edit_v1`、标题变更、删除到回收站、彻底删除等事件。只有编辑权限的文档收不到，只能轮询。
- 投递方式两种：**长连接**（应用用 SDK 和飞书建一条 WebSocket，不需要公网地址，**只支持自建应用**），或 **Webhook**（飞书 POST 到开发者的公网地址，商店应用只能用这种）。
- 所以：自建应用（路线 B、C）可以从桌面端直接开长连接收事件，**不需要我们的服务器**；商店应用（路线 A）必须由我们的服务端收 Webhook，再经现有 Quiet 云的 WebSocket 推给桌面端（Cloudflare Workers + Durable Objects 已有这条推送链路）。

### 2.4 鉴权

- `tenant_access_token`（应用身份）和 `user_access_token`（用户身份）。同步只用**用户身份**：能读写的范围就是这个人在飞书里本来能看能改的文档，创建的文档归这个人。
- 授权码流程：`accounts.feishu.cn/open-apis/authen/v1/authorize`，**支持 PKCE**；回调地址必须事先在应用后台登记（公开文档没说支不支持 `127.0.0.1` 任意端口，待验证）；换 token（v3：`accounts.feishu.cn/oauth/v3/token`）**仍要 `client_secret`**。
- 设备码流程（RFC 8628）：`accounts.feishu.cn/oauth/v1/device_authorization`，lark-cli 在用，不需要回调地址，扫码或点链接确认。对桌面应用最合适。
- `user_access_token` 有效期约 2 小时；要拿 `refresh_token` 必须开 `offline_access` 权限，`refresh_token` 只能用一次、有效期约 7 天（都以返回值为准）。意味着**一周不打开 Quiet 就要重新扫码**（除非有后台刷新：商店应用路线可以由服务端代为刷新）。
- 应用自动注册（lark-cli `config init --new`）：`POST accounts.feishu.cn/oauth/v1/app/registration`，`archetype=PersonalAgent`，设备码流程，用户确认后在**用户所在租户**里生成一个应用，返回 `client_id` + `client_secret`。

### 2.5 素材、评论、版本

- 素材：上传 `POST /drive/v1/medias/upload_all`（≤20 MB，更大的分片上传），`parent_type=docx_image|docx_file`，`parent_node=块 ID`；下载 `GET /drive/v1/medias/:token/download`（支持 Range）或批量换 24 小时临时链接。
- 评论：全文评论和划词评论都能读、能加、能解决；块和文字元素上带 `comment_ids`。更新文字时只能把已有评论 ID 挪到同一块的其他元素上，不能新增。
- 版本：飞书有「文档版本」接口（创建、列出、删除命名版本），和 Quiet 的版本历史可以互相引用，后期再做。

### 2.6 频控（官方「频控策略」）

频控「应用于每个 API、每个应用、每个租户」，自建应用和商店应用的档位相同。同步相关的：

| 接口 | 限制 |
|---|---|
| 读文档、读块 | 5 次/秒/租户 |
| 建块、改块、删块 | 3 次/秒/租户；**单篇文档所有编辑合计 3 次/秒** |
| 知识库节点 | 100 次/分钟/租户 |
| 订阅文档事件 | 50 次/秒 |
| 超限 | 429 + `x-ogw-ratelimit-reset`（秒），照它等 |

个人版用户一人一个租户，完全够用。企业用户如果一百人共用同一个商店应用，读接口合计也只有每秒 5 次：首次同步要排队、轮询必须让位给事件。路线 B 下每人一个应用，各算各的，这一点反而更宽松。

### 2.7 个人用户和企业用户各要做什么

| | 个人版（`my.feishu.cn`，一人一个租户，自己就是管理员） | 企业 / 团队版 |
|---|---|---|
| **路线 A 商店应用** | 在 Quiet 里点「连接飞书」→ 浏览器里安装应用并同意授权，开箱即用 | 员工点「连接飞书」→ 应用未安装时提交申请 → **管理员在管理后台批准**（或预先安装并设可用范围）→ 员工授权。高级权限还要飞书平台审核 |
| **路线 B 自动注册个人应用** | 扫码确认一次，开箱即用（待验证个人版是否允许） | 扫码确认；**企业是否允许员工自建应用、新应用的权限是否要管理员审核，取决于企业后台设置**（自建应用的权限默认要租户管理员审核，管理员可设免审）。管不住的企业里可能卡在审核 |
| **路线 C 自己建应用填 ID** | 去开发者后台建自建应用、开权限、填回调或开长连接，再把 App ID/Secret 粘进 Quiet。十分钟，门槛高 | 同左，通常由 IT 统一建好分发；企业 IT 最可控 |
| 知识库 | 自己的知识空间直接用 | 要是知识空间成员；只读成员只能单向拉取 |
| 文档事件 | 自己拥有的文档可订阅 | 只有所有者/管理者能订阅，其余文档靠轮询 |

---

## 3. 接入路线

### 3.1 路线 A：Quiet 官方商店应用

- 我们在飞书开放平台建「Quiet」商店应用，上架应用中心（可先「非公开上架」，拿链接就能装）。要 **ISV 资质**：企业主体认证。
- 授权：系统浏览器 + 授权码 + PKCE，回调到 `api.quiet.md/v1/feishu/callback`（固定域名，不依赖本机端口），换 token 用的 `client_secret` 只在 Worker 里。refresh token 由服务端加密保管、到期前代刷，用户一周不开 Quiet 也不掉线。
- 事件：Webhook 到 Worker → 按租户和文档路由到用户的 Account DO → 现有 WebSocket 推给在线设备；离线设备下次上线拉。
- 服务端只经手 token 和「哪篇文档变了」的通知，**不经手文档内容**：内容始终由客户端直连 `open.feishu.cn`。
- 代价：ISV 资质和上架审核要用户本人（企业主体）办，周期以周计；企业用户要管理员批准。

### 3.2 路线 B：扫码自动注册个人应用（lark-cli 同款）

- 「连接飞书」时 Quiet 调应用注册的设备码流程，显示二维码和链接；用户在飞书手机端扫码或点链接确认，飞书在用户租户里建一个名为「Quiet」的个人应用，Quiet 拿到它的 App ID/Secret 存进钥匙串；接着用同一个应用走设备码授权拿 `user_access_token`。
- 好处：不需要 ISV 资质，不需要我们的服务器，事件可以开长连接直接收；每人一个应用，频控各算各的。
- 风险：注册接口没进公开文档，飞书随时可能改或收紧（只对自家 CLI 开放）；企业租户里可能要管理员审核；用户的飞书后台会多出一个应用。
- refresh token 7 天：桌面端常驻时自己续；长期不开就要重新扫一次码。

### 3.3 路线 C：自己建自建应用

设置里「高级：使用自己的飞书应用」，粘 App ID/Secret；Quiet 列出要开的权限清单和要配置的事件（一键复制）。给企业 IT 和路线 B 被封时兜底。实现和路线 B 共用，只是应用来源不同。

### 3.4 推荐

**B 为默认 + C 兜底，先上线；同时办 ISV 资质做 A，A 就绪后成为企业用户的默认。** 连接器只认「一个应用 + 一个用户 token + 事件来源」三样东西，三条路线只是这三样的来源不同（§4.2），不影响其余设计。

是否办 ISV 资质、用哪个主体，是用户的决定（见 §10 待决策）。

---

## 4. 架构

### 4.1 分层

```text
crates/core/src/remote/feishu/        （fdl_core，不依赖 GPUI）
├── auth.rs        设备码 / 授权码 + PKCE、应用注册、token 刷新；三条路线的凭据来源
├── api.rs         HTTP：重试、429 退避、client_token 幂等、Feishu/Lark 两个品牌的域名
├── doc.rs         trait FeishuDoc + DocsAi / DocxV1 两个实现
├── tree.rs        知识库节点树、云空间文件夹的列举与增删改移
├── media.rs       素材上传下载
├── lens.rs        Quiet Document ⇄ 飞书能表示的 Document（降级透镜，§5.2）
├── engine.rs      一篇文档的同步（§6.1）、一棵树的同步（§6.2）
├── events.rs      长连接 / 经 Quiet 云转发的事件；轮询兜底
├── state.rs       本机同步状态（基准、映射、待办日志）
└── fake.rs        内存里的假飞书：块树 + revision + 频控 + 事件，给测试和界面开发用
src/feishu/        桌面运行时和界面（复用 src/cloud/ 的线程、监听、状态图标）
crates/cli/src/feishu.rs   `quiet feishu …`（CLI 与 GUI 对等）
cloud/api/src/feishu.ts    路线 A 才有：回调、换 token、代刷、Webhook 收事件
```

### 4.2 凭据

```rust
pub enum AppSource { Store, Registered { app_id: String }, Custom { app_id: String } }
pub struct Link { brand: Brand /* Feishu | Lark */, tenant: String, user_open_id: String, app: AppSource }
```

App Secret（路线 B/C）和 refresh token（路线 B/C）存系统钥匙串，和 Quiet 云的登录一样按服务器分开存。路线 A 的 refresh token 在服务端，客户端只拿短期 access token。

### 4.3 `FeishuDoc`

```rust
pub trait FeishuDoc {
    /// 最新（或指定）版本：revision、带块 ID 的 Document、资源旁注。
    fn fetch(&self, doc: &str, revision: Option<i64>) -> Result<Fetched>;
    /// 在 base 版本上执行一串块操作，返回新 revision 和新块的 ID。
    fn apply(&self, doc: &str, base: i64, ops: &[Op]) -> Result<Applied>;
    fn revision(&self, doc: &str) -> Result<i64>;
}
pub enum Op {
    InsertAfter { anchor: Anchor, xml: String },        // 一段块（可嵌套），anchor = 某块 ID 或某父块的开头
    Replace { first: String, last: String, xml: String },
    EditText { block: String, text: RichText },          // 只改文字：块 ID 和评论都保留
    Move { after: Anchor, blocks: Vec<String> },
    Delete { first: String, last: String },
    SetProps { block: String, props: Props },            // 对齐、颜色、折叠、语言、表格/分栏属性
}
```

- `DocsAi`：`fetch` 直接拿 XML，`docxml::parse`；`InsertAfter / Replace / Move / Delete` 一一对应它的指令；`EditText` 和 `SetProps` 走 docx v1 的 `batch_update`（两套接口用同一个 token 和块 ID，待验证）。
- `DocxV1`：块 JSON ⇄ `Document` 的转换器（新写，按 §5.1 的表）；`Move` 退化成删除 + 重建；`Replace` 退化成删除 + 插入。

块 ID 不写进 Quiet 的文件（sync.md §3.4 决定暂不做稳定块 ID）。块和飞书块的对应关系靠**基准快照**算（§6.1），所以不需要 Quiet 侧的稳定 ID。

### 4.4 要不要我们的服务端

| | 路线 A | 路线 B / C |
|---|---|---|
| 换 token、保管 secret | 要（Worker） | 不要 |
| 收事件 | 要（Webhook → DO → WebSocket） | 不要（桌面端长连接） |
| 文档内容 | 永远不经过 | 不经过 |

### 4.5 离线

本地照常编辑；联网后按第 6 节合并。飞书侧长期离线期间的改动靠 revision 一次拉齐。token 过期 → 状态「需要处理：重新连接飞书」，本地编辑不受影响，重连后补推。

### 4.6 和 Quiet 官方云同步并存

一个文件夹可以同时「上 Quiet 云」和「连飞书」。两条同步各自三方合并，互不感知；同一改动从两条路回到同一台设备时，内容一致的改动在合并里自然消掉，不会重复。飞书的连接配置（哪个文件夹对哪个节点、每篇文档对哪个 docx）写在文档元数据里，随 Quiet 云同步到其他设备（`Meta` 新字段一律 `#[serde(default)]`）；基准快照、待办日志是每台设备自己的（`.quiet/local/<设备 id>/feishu/`，不同步）。多台设备都连了同一个飞书账号也没关系：谁先推谁的生效，其余设备合并时发现内容已经一样就不再推。**新建飞书文档**只由「这个文件第一次出现的那台设备」做，映射立刻写进元数据，避免两台设备各建一篇。

---

## 5. 映射

### 5.1 逐类型对照

| Quiet（`BlockKind`） | 飞书 | 处理 |
|---|---|---|
| 标题、正文 `Text`、`Heading{1–9, seq_auto}` | `page` 标题、`text`、`heading1–9`（`seq="auto"`） | 一一对应 |
| `Bullet`、`Ordered{seq}`、`Todo{done}` | `bullet`、`ordered`（`sequence`）、`todo`（`done`） | 一一对应 |
| 子段落（缩进） | 文本块的子块 | 一一对应（飞书的文本类块都能有子块） |
| `Quote` | `quote_container`（旧的 `quote` 读进来也认） | 一一对应 |
| `Code{lang, caption, wrap}` | `code`（语言枚举、`wrap`） | 语言名双向映射（飞书是枚举）；`caption` 待验证 |
| `Divider` | `divider` | 一一对应 |
| `Callout{emoji, bg, border, text_color}` | `callout`（`emoji_id`、背景/边框/文字色枚举） | 颜色同名；emoji 走飞书的 emoji 枚举，枚举外的 emoji 降级成 💡 并记损失。**飞书高亮块只容纳文本、标题、列表、待办、引用**：Quiet 高亮块里的代码、表格、图片、分栏 → 见 §5.2 |
| `Grid` / `Column{ratio}` | `grid`（2–5 列）/ `grid_column`（`width_ratio` 1–99 整数） | 比例取整，透镜按 ±1% 视为相同；超过 5 列 → §5.2 |
| `Table`（合并单元格、列宽、表头行、格内多块） | `table`（`merge_info`、`column_width`、`header_row/column`）/ `table_cell` | 一一对应；格内不能再放表格（Quiet 也不允许） |
| `Image{src, width, height, caption, crop}` | `image`（token、宽高、`caption`、对齐） | 图片文件 ⇄ 素材 token（§6.4）；`crop` 飞书没有 → 推上去前先裁好再传，本地保留原图和裁剪参数 |
| `File`（视频或文件，卡片/预览） | `file` + `view`（`view_type` 1 卡片 / 2 预览） | 一一对应，文件 ⇄ 素材 token |
| `SubPageList` | `sub_page_list`（仅知识库文档） | 一一对应；非知识库文档里 → 降级为普通段落「子页面」 |
| `Board`（Excalidraw） | `board`（飞书画板） | 两种模型不同，**不自动互转**。见 §5.3 |
| `DataTable`（`.sqlite`） | `bitable`（多维表格） | 见 §5.3 |
| `Code{lang:"mermaid"}` | `code` 语言 mermaid；或飞书画板 `<whiteboard type="mermaid">` | **默认保持代码块**（来回无损，飞书里显示源码）。设置里可选「推送为飞书画板」：单向，推上去后飞书侧变成画板，之后不再把它拉回为 Mermaid |
| 飞书 `diagram`（流程图/UML） | — | 接口读不到内容：拉下来是 `Raw` 占位 + 「在飞书中查看」 |
| `Countdown` | — | 飞书没有。降级为「⏳ 截止 2026-12-31」文本推上去，本地保留原块（§5.2） |
| `Raw`（Quiet 不认识的飞书块：任务、会话卡片、OKR、议程、同步块、html5-block、电子表格、ISV 小组件…） | 原块 | **原样保留并原样不动**：Quiet 里显示成只读卡片「飞书任务 · 在飞书中打开」，推送时永远不改、不删、不移动它（除非用户在 Quiet 里删掉它） |
| 行内：粗斜下划删除、行内代码、文字色/底色、链接 | `text_run` 样式 | 一一对应 |
| 行内公式 `latex` | `equation` | 一一对应 |
| @文档 `InlineDocLink` | `mention_doc` / `<cite type="doc">` | 目标是本文件夹已同步的页面 → 互相换成对方的 ID（推上去 `doc-id` 是那页的文档 token；飞书读回时元素为空、标题在 `title` 属性里且总是目标文档自己的标题，所以推的时候也写那页的标题）；不在本文件夹 → 飞书侧保持引用，Quiet 侧变成指向 `<飞书网址>/docx/<token>` 的链接，比较时两者算同一个，不会每轮多出改动。同一轮新建的页面：拉下来的在本轮所有页面建好后补一遍映射；推上去时指不到的记在 `DocState.unmapped`，目标有了节点后（本轮或下一轮）自动补推。只同步单篇文档时没有文件夹，照旧算损失 |
| 指向本文件夹页面的链接（相对路径、`[[页面]]`，可带 `#标题`） | 那页的飞书网址，标题 → `#<块 id>` | 拉下来还原成相对路径和标题锚点；指向文件或其他地方的非网址链接照旧算损失 |
| @人 | `mention_user` / `<cite type="user">` | Quiet 没有人员概念：拉下来保持 `Raw` 行内元素（显示名字），原样推回 |
| 提醒 `InlineReminder` | `reminder` / `<time>` | 一一对应（毫秒时间戳） |
| 脚注、书签 | — / `bookmark` | 脚注飞书没有：降级为文末「注」段落；飞书书签拉下来是 `Raw` |
| 标题图标、封面 | 文档图标（待验证接口）、`cover`（token + 偏移） | 封面一一对应；图标能写就写 |
| 块背景色、对齐、折叠 | `background_color`、`align`、`folded` | 一一对应 |

Markdown 文件（`.md`）也能同步：解析成 `Document` 走同一套流程，写回时仍是 Markdown，Markdown 存不下的东西按 `markdown::losses` 提示一次。默认建议飞书同步的文件夹用 DocxXML。

### 5.2 降级透镜（无法对应的结构）

问题：Quiet 有、飞书放不下的结构（高亮块里的代码块、6 列分栏、倒计时、脚注……）推上去必须降级；但降级后的版本拉回来，不能反过来覆盖本地更丰富的原件。

做法：`lens::down(&Document) -> (Document, Vec<Loss>)` 把一篇文档变成「飞书能表示的样子」，规则固定、幂等（`down(down(x)) == down(x)`）：

- 高亮块里放不下的子块 → 搬到高亮块之后、紧挨着；
- 超过 5 列的分栏 → 前 4 列照旧，其余列合进第 5 列；
- 倒计时 → 文本；脚注 → 文末段落；
- 枚举外的 emoji → 💡。

推送时推 `down(本地)`；拉取时，飞书版本里某一块如果**等于 `down(本地这一块)`**，就认为飞书没改它，保留本地原件；只有飞书真的改了，才把飞书的内容合进来（此时本地那块的丰富结构让位于用户在飞书里的新改动，并记一次「在飞书改动后变为普通结构」的提示）。第一次连接时一次性列出这篇文档的损失（和「转换为 Markdown」前的提示同一个样式），之后不再打扰。

### 5.3 画板和数据表

- **L6 接入引擎之前**的做法（下面两条）。
- **飞书画板 → Quiet**：拉下来是 `Raw` 占位，显示画板缩略图（`download_as_image`）和「在飞书中编辑」；内容不进 Quiet 的 Excalidraw。
- **Quiet 画板 → 飞书**：默认推一张导出的图片（只读快照，标注「在 Quiet 中编辑」），本地 Excalidraw 仍是真身。
- **最终形态（L6，`remote/feishu/board.rs`，2026-12-06）**：Excalidraw 元素 ⇄ 飞书画板节点双向同步。下面是在线实测的接口和映射。

**接口（board v1，2026-12-06 在测试租户实测）**

| 操作 | 接口 | 要点 |
|---|---|---|
| 读 | `GET /board/v1/whiteboards/:token/nodes` | 全部节点、无分页、顺序随意（按 `z_index`）。刚写完常回 HTTP 500 + `2890007`「not ready」，重试即可 |
| 建 | `POST …/nodes` `{nodes, overwrite}` + query `client_token` | 请求里的 `id` 是**临时 id**，同批的 `parent_id`、`children`、连线端点可以引用它（前向引用也行），返回的 `ids` 与请求顺序一一对应；`client_token` 相同则原样返回、不重复建；`overwrite: true` 先清空整板 |
| 改 | `PUT …/nodes/:id` `{"node": {…}}` | **合并式**：只改给出的字段，去不掉字段；只要 `node:create` 权限。`node` 里必须带 `type`（不带回 99992402）；body 不对时回 code 0 却什么都不改 |
| 删 | `DELETE …/nodes/batch_delete` | 要 `board:whiteboard:node:delete`，测试应用没申请（回 99991679） |
| 其他 | `POST …/nodes/plantuml`（`syntax_type` 1 PlantUML、2 Mermaid、3 SVG，服务端转成节点）、`GET …/download_as_image`、`GET …/theme` | 素材上传 `medias/upload_all`，`parent_type=whiteboard`、`parent_node=画板 token` |

建文档时写 `<whiteboard type="blank"></whiteboard>` 得到空画板，`docs_ai` 建文档 / 插块的返回里 `block_token` 就是画板 token，读文档 XML 是 `<whiteboard token="…">`。

坐标：`x, y` 是左上角，`angle` 是**角度**（顺时针，Excalidraw 是弧度）；连线的 `turning_points` 相对 `(min(起点.x, 终点.x), min(起点.y, 终点.y))`；手绘 `paint.lines` 相对节点左上角、按「节点宽高 / 点的包围盒」缩放。颜色必须带 `*_color_type: 1` 才是自定义色，否则变成主题色；便签必须带作者 `user_id`，底色只能用 `theme_fill_color_code: 0–8`（九色色板的序号，读回时附 `fill_color`）：给 `fill_color` 会被当成主题码存下、画出来是**黑的**，给 `fill_color_type: 1` 直接报错。分组靠子节点的 `parent_id`（分组节点自身的位置尺寸是假的）。**画框里的子节点（含连线的自由端点）坐标相对画框左上角**，画框套画框逐层相加，分组不算一层；读回的也是相对值（`board::absolute` / `relative` 在接口边界换算，其余代码都用画板坐标）。`text.font_size` 和 `paint.width` 只收**整数**（`2.0` 也拒），`paint.width` 范围 1–47。`download_as_image` 滞后于写入，刚写完导出的是旧图（实测要等 20–50 秒）。（以上 2026-12-06 实测。）

**映射**

| Excalidraw | 飞书节点 | 说明 |
|---|---|---|
| 矩形（圆角）、菱形、椭圆 | `composite_shape`（`rect` / `round_rect`、`diamond`、`ellipse`） | 绑定文字 → 节点的 `text`；飞书其余七十多种形状拉下来是矩形（记损失） |
| 便签 | `sticky_note` | 底色取最近的九色之一（按色板序号发）；作者 = 当前用户 |
| 独立文本 | `text_shape` | 字号、颜色、左中右、上中下对齐；字体丢（飞书只有一种） |
| 箭头、直线 | `connector`（`straight` / `polyline` / `curve` / `right_angled_polyline`） | 两端绑定 → `attached_object`（`fixedPoint` 比例原样 = `position`）；箭头头部 14 种一一对应，竖线头 ⇄ ×；箭头上的文字 → `captions` + `caption_position`；折线箭头飞书自己布线，本地保留原路线 |
| 自由画笔、闭合线 | `paint`（`marker`；半透明的走 `highlight`） | 压感、闭合线的填充丢 |
| 图片 | `image` | 文件上传到这块画板拿 token，`State.files` 记住不重复传；拉下来按内容存进 `.assets`；SVG 导入的图片 token 本身就是 SVG |
| 画框 | `section` | 标题 = 画框名；子元素 `parent_id` |
| 分组（含嵌套） | `group` | 成员 `parent_id` 指向最深一层分组，分组再指向外层分组或画框 |
| 描边色 / 填充色 / 透明度 / 线型 / 线宽 | `style` | 线宽四档（1 / 2 / 4 / 6 → extra_narrow / narrow / medium / bold），本地非整档的宽度只要飞书没改就不动 |
| — | `mind_map`、`table`、`svg`、UML 等 | 拉不下来，原样留在飞书（记损失） |

**损失清单**（`board::Loss`）：手绘感和斜线填充、字体、非整档线宽、压感（马克笔会把折线画圆滑）、便签非九色、竖线箭头头、折线箭头路线、闭合线填充、链接和嵌入网页、找不到文件的图片、飞书独有节点、飞书主题色（取近似默认色）、无法同步的删除。

**同步**：以「单元」为粒度三方合并。一个单元 = 一个飞书节点（形状连同它的文字、箭头连同标签、分组）。基准快照 `board::State` 按单元记飞书节点 id、上次推出去的样子（`ours`）和飞书上次的样子（`theirs`），两者都先 `norm`（取双方都能表达的字段、四舍五入到飞书 f32 能保住的精度、去掉主题色和飞书的默认值）。飞书改了、本地没改 → 把飞书节点**叠到本地原元素上**（只改飞书表达得了的字段，粗糙度、填充花样、字体、种子、链接、自定义数据不动）；本地改了 → 推上去；两边都改 → 本地赢、记一次冲突；一边删一边改 → 改的赢。

**接口不支持的部分**：改动用 `PUT` 原地合并（节点 id 不变）；`PUT` 去不掉字段，所以「结构变化」（换类型、换父节点、连线端点接上或松开、删掉文字）和删除（没有删除权限时）改用 `overwrite` 整板重建，全部节点换新 id，`State` 跟着换映射。画板上有 Quiet 读不了的节点时不重建（会把它们清掉）：删除这一轮推不上去，下一轮从飞书拉回来，并记 `Loss::Undeleted`。有删除权限时删除走 `batch_delete`。→ 正式发布时申请 `board:whiteboard:node:delete`（路线 B 的注册权限表里加上，用户重新授权一次）。

**和文档同步的接法**（L3 接）：推文档时画板块写成 `<whiteboard type="blank">`，记下返回的画板 token；之后每轮 `board::sync(&Boards, &本地画板, &State, …)`，把合并后的画板写回本地文档；文档 XML 里 `<whiteboard token>` 不变时透镜照旧保留本地画板块。
- **多维表格 ⇄ 数据表**：Quiet 数据表的字段类型和筛选、统计本来就照飞书多维表格做的（`table/model.rs`）。最终形态：数据表块 ⇄ 文档里的 bitable 块，字段和记录经多维表格接口双向同步（`bitable_record_changed` 事件），单独一条线（§9 L7）。在它做好之前，飞书文档里的多维表格拉下来是只读占位，Quiet 的数据表推上去是一张只读快照表格。

---

## 6. 同步机制

### 6.1 一篇文档

每篇连着飞书的文档，本机存一份**基准**：上次同步成功时飞书的 revision + 那时飞书的 XML（带块 ID）+ 资源 token 表。

一次同步：

1. 读飞书最新 revision（事件、轮询或打开文档时触发）。没变、本地也没变 → 结束。
2. `theirs = fetch(最新)`（带块 ID）；`base = parse(基准 XML)`；`ours = 本地文件`。
3. `merged = merge3(lens 处理过的 base, ours, theirs)`（§5.2 的等价规则在这里起作用）。
4. 本地文件 ≠ merged → 写本地（经 `Store` 正常保存，进版本历史）。
5. `ops = diff(theirs, down(merged))`：按 `merge.rs` 同一套对齐找出 theirs 的哪些块没变、哪些改了文字、哪些挪了、哪些删了、哪里插了新块；只改文字的块用 `EditText`（保住块 ID 和评论），其余用插入/替换/移动/删除；相邻的新块合成一次插入。
6. `apply(revision = theirs.revision, ops)`。被拒（期间飞书又有人改了）→ 回到第 2 步重来，最多 3 次，之后等下一轮。成功 → 用返回的 revision 和「写后的 XML」（写后再 fetch 一次，拿到新块的 ID）更新基准。

崩溃安全：第 6 步前把 `ops` 和目标 revision 写进本机待办日志，靠 `client_token` 幂等重放；写本地和写基准用现有的临时文件 + 改名。

飞书不拒绝基于旧 revision 的修改（§8.2 #4），所以 `apply` 自己先读一次当前 revision，和 theirs 不同就当被拒；仍有一个往返的窗口可能盖掉别人这一秒内的改动，`EditText` 而不是整块替换把影响缩到块内。推送用紧凑序列化（不缩进），否则缩进空白会被收进文字（§8.2）。

### 6.2 文件夹 ⇄ 知识库节点树

- 对应关系：Quiet 文件夹 ⇄ 一个知识库节点（或整个知识空间的根，或云空间的一个文件夹）。文档 ⇄ docx 节点；**有子文档的文档**（`Plan/Plan.xml` + 同目录文件）⇄ 有子节点的节点；普通子文件夹 ⇄ 一个空白 docx 节点（飞书知识库里没有纯文件夹，节点本身就是一篇文档），它的正文对应 Quiet 里这个文件夹「自己的文档」（没有就建一个空的，和子文档模型一致）。
- 变更发现：远端用节点列表的 `obj_edit_time` 和 `has_child` 逐层比对（一层一次请求），叠加事件；本地用文件监听。
- 新建：本地新文件 → 在对应父节点下建 docx 节点并写内容；飞书新节点 → 本地建文件（文件名按标题，`layout::file_name_for` 转义）。
- 改名：本地改名 → `update_title`；飞书改标题 → 本地改名（走 `Store::relocate`，链接自动跟着改）。
- 移动：本地挪到另一个同步中的文件夹 → 知识库 `move`（带子节点）；挪出同步范围 → 相当于本地删除（见下）。飞书侧移动 → 本地移动。
- 删除（**两边都不硬删**）：
  - 本地删除 → 飞书节点挪到同一空间下的「从 Quiet 删除」节点里（可恢复）；用户在设置里可改成「也在飞书删除」（需要删除接口验证通过）。
  - 飞书删除（节点不见、删除事件）→ 本地文件进 Quiet 回收站，回收站里标「已在飞书删除」。
  - 一边删、另一边改 → 改的一边赢，删的一边恢复（和云同步的规则一致，cloud-sync.md §6.6）。
- 不认识的节点类型（电子表格、多维表格、思维笔记、文件、快捷方式）：本地显示成只读的「飞书链接」条目（打开即跳飞书），不下载、不同步内容。

### 6.3 什么时候同步

| 触发 | 动作 |
|---|---|
| 本地停止输入 5 秒（和云同步相同的去抖） | 推这篇 |
| 收到飞书事件 | 拉这篇 |
| 打开一篇连着飞书的文档 | 立即查 revision |
| 应用在前台 | 每 60 秒按树比对一次 `obj_edit_time`；后台 10 分钟；收不到事件的文档（非所有者）也靠这个 |
| 联网、唤醒、重新连接 | 全量比对一次 |
| 首次连接 | 按树逐篇拉取，限速 4 读/秒，可暂停，显示进度 |

频控：所有请求过一个按「接口类别 × 租户」的令牌桶（读 5/秒、写 3/秒、单文档写 3/秒、知识库 100/分），429 时照 `x-ogw-ratelimit-reset` 暂停这一类。

### 6.4 图片和附件

- 拉：素材 token → 下载到 `.assets/`（和粘贴图片同一个地方，按内容哈希命名），文档里写本地路径；token ⇄ 本地文件的对应存在基准的资源表里，同一张图不重复下载。
- 推：本地新图 → 先建空图片块 → 以块 ID 上传素材 → `replace_image`；资源表记下 token，之后不重传。
- 大文件 > 20 MB 走分片上传；超过飞书单文件上限的附件不推，列为「无法同步」。

### 6.5 冲突

和 Quiet 现有冲突界面完全一致，只把「设备名」换成「飞书」，必要时带改动人：

- 不同块：自动合并。
- 同一块两边都改了：本地保留我方，块上方提示条「这一段在飞书上也改过（张三）」+ 三个按钮「保留这台设备的 / 用飞书的 / 都保留」。**有冲突的块暂不推送**，其余照推；用户选完再推这一块。不点也不丢：两份都留着，提示条一直在。
- 标题两边都改了：同一个提示条样式，放在标题上方。
- 一边删整篇、一边改：改的赢（§6.2）。

### 6.6 评论（后期）

飞书评论是协作里最常用的东西。最终形态：飞书评论拉进 Quiet 的划选评论（路线图里的「划选评论」功能），Quiet 的评论推成飞书划词评论；`EditText` 优先保证评论锚点不丢。依赖划选评论先落地，排在后期。

---

## 7. 界面

照现有 设置 › 同步 的写法，飞书是这一页里的一个分区；菜单和弹层照 shadcn/Radix 的挂靠规则。

- **设置 › 同步 › 飞书**
  - 未连接：一句说明「在 Quiet 和飞书之间同步文档」+「连接飞书」按钮（旁边小字切换「Lark（国际版）」）。
  - 连接中：二维码 + 「用飞书扫码，或在浏览器中打开」链接 + 「取消」。
  - 已连接：头像、名字、所在组织；下面是**同步列表**，每行「本地文件夹 ⇄ 飞书位置（知识空间 / 节点路径）」，状态和云同步同一套（已同步 · 2 分钟前 / 正在同步 12/80 / 离线 / 需要处理 + 原因），「⋯」菜单（在飞书中打开、立即同步、暂停、断开）；末尾「添加同步…」。
  - 底部「断开飞书」；「高级：使用自己的飞书应用」（路线 C）。
- **添加同步…**（对话框，两步）：左边选本地（现有文件夹 / 新建文件夹），右边选飞书位置（知识空间 → 节点树，可搜索；或「我的空间」文件夹）；选好后列出将要发生什么（「将下载 48 篇文档」「将上传 12 篇」「3 篇有飞书放不下的内容」），确认后开始。
- **入口**：文件夹「⋯」菜单「与飞书同步…」；文档「⋯」菜单「在飞书中打开」「立即同步」；新建菜单「从飞书链接新建」（粘一个飞书文档链接，下载为本地文档并保持同步，单篇范围就是这样来的）。
- **侧栏**：连着飞书的顶层文件夹标题旁显示同一套状态图标；悬停写「已与飞书同步 · 时间」。
- **文档里**：只读的飞书专有块显示成卡片（图标 + 类型名 + 「在飞书中打开」）；冲突提示条见 §6.5。
- **需要处理**的原因（短、正面）：「重新连接飞书」「飞书拒绝了这次修改：没有编辑权限」「管理员尚未批准 Quiet」「飞书限流，稍后自动重试」。

界面上不出现的词：token、revision、块 ID、租户、应用凭证。

---

## 8. 技术验证

### 8.1 离线验证（已做）

把 lark-cli 文档里列出的飞书 XML 标签写成一篇样例，喂给 `fdl_core::docxml::parse`，再 `serialize`。测试文件不进仓库，放在共享笔记 `side-session-notes/…/feishu-sync/feishu_xml_spike.rs`。结果：

| 结果 | 标签 |
|---|---|
| **原样读成对应的块，写回不变** | `title`、`h1`–`h9`（含 `seq="auto"`）、`p`（含对齐、`br`）、粗斜下划删除、`span` 颜色、`a`、行内 `code`、`latex`、`ol/ul/li`（含 `seq`）、`checkbox`、`blockquote`、`pre lang caption`、`hr`、`img href/src`、`figure` + `source`、`table`（`colgroup`、表头底色、`vertical-align`）、`grid/column width-ratio`、`callout`、`sub-page-list` |
| **读成 `Raw`，写回原样（token 都在）** | `cite type="citation"`、`whiteboard`、`bookmark`、`sheet`、`task`、`chat_card`、`html5-block`；行内的 `cite type="user|doc"`、`button`、`time` |
| **有差别** | `<a type="url-preview">` 写回丢了 `type`（Quiet 没有「链接预览」样式，要补）；单独的 `<source/>` 写回变成 `<figure view-type="Card"><source/></figure>`（语义相同）；`img` 写回多了默认的 `align="center"`；块上的 ID 属性（`id` / `block-id` 都试了）读时被丢掉（符合预期：块 ID 存在基准快照里，不进 Quiet 文件） |

结论：**格式层几乎不用写转换器**，透镜（§5.2）和几处小补丁即可。docx v1 的 JSON 路径才需要完整转换器。

### 8.2 在线验证（2026-12-06 已做）

环境：用户的飞书（个人版，`my.feishu.cn`）。全程只动专门建的测试资源：路线 B 注册的测试应用「Quiet 同步测试（可删）」（`cli_ab9ef251ea789d03`，App Secret 在本机钥匙串 `quiet-feishu-test-app`）、「我的空间」下的测试文件夹「Quiet 同步测试（可删）」、测试知识空间「Quiet 同步测试（可删）」（`7715878539450387700`）。验证脚本在共享笔记 `feishu-sync/spike/`。

| # | 问题 | 结论 |
|---|---|---|
| 1 | 路线 B 能不能走通 | **能。** `oauth/v1/app/registration`（`archetype=PersonalAgent`）返回确认链接，打开后填应用名点「创建」，轮询拿到 App ID/Secret；接着设备码授权（`oauth/v1/device_authorization` + `oauth/v3/token`）。授权页上我们要的权限**全部是「自动批准」**：docx 读写建、知识库读写建移动、云空间、素材上传下载、文档事件订阅、删除、画板节点读和建、`offline_access`。个人版不需要任何管理员。`user_access_token` 7200 秒，`refresh_token` 604800 秒（7 天） |
| 2 | `docs_ai` 对第三方应用开不开放 | **开放。** 用的就是标准 docx 权限（读 `docx:document:readonly`，写 `docx:document:write_only`，建 `docx:document:create`）。建文档 `POST /docs_ai/v1/documents`（XML + `parent_token`，可以是文件夹或知识库节点），读 `POST …/:id/fetch`，写 `PUT …/:id`（`command` 只有 `str_replace`、`str_delete`、`block_insert_after`、`block_replace`、`block_delete`、`block_move_after`、`block_copy_insert_after`、`overwrite`；**没有** lark-cli 文档里的 `append`，用 `block_insert_after` + `block_id=-1` 代替） |
| 3 | 块 ID 怎么变 | 带 ID 读取时每个块写成 `id="doxcn…"` 属性（标题的 `id` 就是文档 ID）。`str_replace`、`block_move_after`、v1 `update_text_elements` **保留**块 ID；`block_replace` **换新 ID**；插入的块是新 ID |
| 4 | 带旧 revision 写入 | **不拒绝。** `docs_ai` 和 docx v1 都直接在最新版本上执行，返回新 revision。没有乐观并发：引擎必须写前一刻再读一次 revision，只发最小操作，写后再读确认（§6.1 第 6 步按此改） |
| 5 | 两套接口混用 | **可以。** 同一个 token、同一套块 ID，`docs_ai` 建的文档能用 v1 `batch_update` 改文字（块 ID 不变）、建图片块、`replace_image` |
| 6 | 知识库 | 建知识空间（`POST /wiki/v2/spaces`）、建节点（可指定父节点）、列子节点（带 `has_child`、`obj_edit_time`）、移动、改标题都正常；`docs_ai` 能直接写知识库节点的 docx，`<sub-page-list/>` 被接受。**删除**：`DELETE /drive/v1/files/:obj_token?type=docx` 删掉 docx 就连节点一起删，它的子节点上移一层（不连带删除） |
| 7 | 图片 | v1 建空图片块 → `medias/upload_all`（`parent_type=docx_image`，`parent_node=块 ID`）→ `replace_image` → 读出来 `<img src="token" name mime width height>`；下载字节完全一致；`docs_ai` 里写 `<img src="已有 token"/>` 能直接复用 |
| 8 | 事件长连接 | **能，不用进开发者后台。** 路线 B 注册的应用直接能拿长连接地址（`POST /callback/ws/endpoint`，AppID + AppSecret）。事件用 lark-cli 的「一键开通」页加：`{open}/page/launcher?clientID=<app_id>&addons=<JSON→gzip→base64url>`（`events::enable_url`），已登录的人点「确认」就加上了（L1 2026-12-06 用 ego lite 给测试应用加了 `drive.file.edit_v1`、`title_updated_v1`、`trashed_v1`、`deleted_v1`）。用户 token 订阅文档（`POST /drive/v1/files/:token/subscribe?file_type=docx`）后编辑，长连接 2–3 秒内收到 `drive.file.edit_v1`（带操作人 open_id）。帧是 protobuf（`pbbp2.Frame`），每个事件要回一帧，否则飞书重发 |
| 9 | L1 补测（2026-12-06） | `docs_ai` 的 `PUT` **不返回新块 ID**，也**不认 `client_token`**（同一 token 发两次插入了两次）：新块 ID 只能写后再读、对比得出（`DocsAi::apply` 这样做），写操作不能盲目重试。docx v1 写接口认 `client_token`（重复请求原样返回）。`block_id="0"` 是文档开头、`"-1"` 是末尾，插入和移动都能用；嵌套容器的开头/末尾没有锚点，用 v1 先建一个空段落当锚、插完删掉。**读取要带 `export_style_attrs`**：不带时 v1 设的对齐和文字颜色读不出来（像是丢了）。指令找不到块时不报错，回 `result: "failed"` + `degrade_code=1011`（`apply` 当作 `Rejected`）。删知识库里的文档回 `task_id`（异步），删已删的回 `1061007` |
| 10 | L9 补测（2026-12-06） | **频控**：超限有两种回法，HTTP 429，或 **HTTP 400 + `code=99991400`**，都带 `x-ogw-ratelimit-reset`（秒）；`Api` 两种都当限流、按 reset 等。`docs_ai` 建文档（`POST /docs_ai/v1/documents`）单独限 **每分钟 20 次**（`X-Ogw-Ratelimit-Limit: 20`），Quiet 新建知识库文档走 `wiki/v2 … /nodes`（每分钟 100）再 `PUT` 正文，不受影响。同一父节点下并发建节点会回 **131009**（锁冲突），稍后重试即可。列知识库子节点每分钟 100 次，是大树每轮同步的瓶颈（174 个文件夹约 33 秒一轮）。**事件要先订阅**：开通事件后还要对每篇文档用用户 token `subscribe`，飞书才推它的 `edit_v1`；只能订阅自己是所有者或管理员的文档。云空间文件夹里文档不能套文档：本地子文件夹要建成云空间文件夹（`create_folder`），否则子文档丢、删除时报 1061003 |

**Quiet 的 `all-blocks.xml` 推上飞书后**（`docs_ai` 建文档，返回 `warnings` 列出每处降级）：

- **飞书丢弃的**：`<properties>`（属性栏，内容被摊平成一段文字）、`<footnote-ref>`、`<datatable>`、`md-type`（高亮块的 Markdown 类型）、`pre` 的 `view`、表格 `caption`、外链图片（下载不到就丢）；无效的 @人 被跳过。→ 透镜（§5.2）推送前就要去掉或改写，本地保留原件。
- **变样的**：Excalidraw 画板变成一块**空白**飞书画板（内容全丢）→ 必须走 §5.3，不能直接推 `<whiteboard type="excalidraw">`；颜色名读回来是 `rgb(…)` / `rgba(…)`（`light-orange` → `rgb(255,245,235)`）→ 要一张固定的颜色反查表；`width-ratio="0.300000"`；代码块 `caption` 后面多一个换行；有序列表、标题多了只读的 `seq-marker`。
- **Quiet 序列化的缩进空白被飞书当成文字收进去**（嵌套列表、引用里每项后面多了几个空格）→ 推给飞书时用紧凑序列化（不缩进、不换行）。
- 一次整篇推送时，带不支持标签的文档里代码块的 `&lt;` 被存成了字面量；单独推同样的代码块正常。透镜先去掉不支持的标签后应当就没有这个问题，L2 用真实接口回归。
- 其余（标题 1–9、折叠、对齐、列表嵌套和编号、待办、引用、代码语言和换行、分割线、高亮块、分栏、合并单元格、格内代码和列表、公式、书签）原样往返。

---

## 9. 分期与施工线

按「200 人团队做最终态」：最终形态就是本稿全部内容，包括路线 A、画板和多维表格双向、评论。按智能体编码换算，核心约 8–10 天，L6、L7 各约 4 天，并行。

| 线 | 内容 | 依赖 |
|---|---|---|
| **L0 在线验证** | §8.2，已完成（长连接事件并入 L1） | — |
| **L1 飞书客户端** | `auth`（设备码、授权码 + PKCE、应用注册、刷新、钥匙串）、`api`（令牌桶、429 退避、幂等、Feishu/Lark 域名）、`doc`（DocsAi + DocxV1）、`tree`、`media`、`events`（长连接） | L0 |
| **L2 格式与透镜** | DocxXML 补丁（链接预览等）、`lens::down` 和等价判断、块 JSON ⇄ Document（DocxV1 用）、emoji/语言/颜色枚举表、损失清单；`all-blocks.xml` 往返不变 | 无（可立即开工） |
| **L3 同步引擎** | 单篇三方合并 + `diff → Op`、待办日志与崩溃重放、树同步（新建/改名/移动/删除）、多设备规则；`fake.rs` 假飞书 + 随机测试（照 `merge` 的 fuzz，种子数用 `FDL_FUZZ_SEEDS`） | L2；接口形状来自 L1 |
| **L4 服务端（路线 A）** | Worker 回调、换 token、代刷、Webhook 验签、事件路由到 DO、WebSocket 转发；商店应用上架材料 | ISV 资质 |
| **L5 桌面界面** | 设置分区、扫码连接、添加同步对话框、节点树选择器、状态、冲突提示条接入、只读飞书块卡片、损失提示、十种界面语言 | L1、L3 的状态模型 |
| **L6 画板** | Excalidraw 元素 ⇄ 飞书画板节点双向 | L0 验证写节点接口 |
| **L7 数据表** | 数据表 ⇄ 多维表格（字段、记录、视图）双向 + 记录事件 | L1 |
| **L8 CLI 与移动端** | `quiet feishu login / link / sync / status / unlink`；iOS/Android 复用 core，界面后接 | L1、L3 |
| **L9 质量** | 录制的 HTTP 夹具回放测试、测试租户端到端、大库（1 万篇知识库）首次同步和频控压测；2026-12-06 完成，见 §12 | 全部 |

里程碑：

1. **M1 单篇双向**（L0–L3、L5 的最小界面）：从飞书链接新建、本地改推上去、飞书改拉下来、冲突提示条。
2. **M2 文件夹 ⇄ 知识库**：树同步、子文档对应、删除和移动、首次同步进度。
3. **M3 实时与企业**：长连接事件、路线 A 上线、管理员审批流程的界面。
4. **M4 画板、多维表格、评论**。

---

## 10. 风险

| 风险 | 影响 | 对策 |
|---|---|---|
| `docs_ai` 和应用注册接口没进公开文档，飞书可能改或只对自家开放 | 最好用的路径失效 | `FeishuDoc` 两个实现，DocxV1 只用公开接口；路线 C 和 A 不依赖注册接口；L0 先验证；跟踪 lark-cli 的提交 |
| 频控按租户算 | 企业多人共用应用时同步慢 | 事件优先、按树比对 `obj_edit_time`、令牌桶、首次同步可暂停；路线 B 每人一个应用天然分开 |
| refresh token 7 天 | 一周不开就要重扫 | 常驻时自动续；路线 A 由服务端代刷 |
| 格式损失 | 用户以为丢了东西 | 透镜保证本地原件不被降级版覆盖；首次连接列出损失；飞书专有块原样保留 |
| 块 ID 变化导致评论脱钩 | 飞书协作者的评论挂空 | 只改文字时用 `EditText`；移动用 `block_move_after` 不重建 |
| 推送和飞书里的实时协作撞车 | 覆盖别人刚打的字 | 飞书不拒绝旧 revision（§8.2）：写前再读 revision、只发最小操作、写后再读；冲突块不推 |
| 企业权限 | 管理员不批、只读成员、外部文档 | 状态里说清是谁需要做什么；只读时自动降为单向拉取 |
| 合规 | 企业数据离开飞书 | 内容只在用户设备和飞书之间直连；路线 A 服务端只经手 token 和变更通知，写进隐私政策；数据驻留和 Lark 国际版按品牌分开 |
| 飞书大文档上限（块数、层级、表格单元格数） | 推送失败 | 失败的块列为「无法同步」，其余照推 |
| 两台设备都连飞书 | 重复新建 | 新建只由文件首次出现的设备做，映射随元数据同步（§4.6） |
| 知识库列子节点每分钟 100 次 | 大树（上百个文件夹）每轮同步要几十秒，首次同步更久 | 按 `obj_edit_time` 只下钻变了的子树（后续优化）；事件优先，轮询间隔放长；首次同步有进度、可暂停（L9 实测见 §12） |
| 事件订阅有门槛 | 别人的文档、太多文档收不到实时推送 | 只订阅自己是所有者/管理员的、最近改过的前 200 篇；其余靠轮询 |
| 云空间文件夹不能改名、单篇数据表改名失败 | 本地改名飞书不跟 | 列入 §12 已知问题，后续接 drive 改名接口 |

---

## 11. 决策（2026-12-06）

用户批准施工，待决策点按本稿推荐定，用户可以事后改：

1. **接入路线**：路线 B（扫码自动注册个人应用）为默认，路线 C（自己填应用）兜底，先上线；路线 A（官方商店应用 + Cloudflare 中转）并行开发，企业用户就绪后默认走 A。
2. **ISV 资质**：要办；主体和办理只能用户本人，列入最后的「只差这一步」清单。办下来之前路线 A 只在测试租户里验证。
3. **删除策略**：本地删除 → 飞书节点挪进「从 Quiet 删除」节点（可恢复）；设置里可改成「也在飞书删除」。
4. **Mermaid**：默认保持代码块；「推送为飞书画板」是可选项，单向。
5. **在线验证**：在专门建的测试应用和测试知识空间里做，不碰用户已有的飞书文档；结论回填 §8.2。

---

## 12. 验收（L9，2026-12-06）

全程只在测试应用、测试文件夹和测试知识空间（§8.2）里新建「（可删）」内容，测完删掉；本地一律用临时文档库（`QUIET_MD_HOME`）。

### 12.1 HTTP 夹具回放（离线，进 CI）

`crates/core/tests/fixtures/feishu/` 是从测试租户录下来的真实应答（open_id、租户号换成 `ou_test` / `t_test`），`client_tests.rs`、`table_sync_tests.rs` 用假 HTTP 按顺序回放：

| 接口 | 夹具 | 覆盖 |
|---|---|---|
| docs_ai | `docs_ai_*` | 建、读（带块 ID）、写、`failed` + `degrade_code`、找不到 |
| docx v1 | `docx_*` | 读 revision、子块、`batch_update`、图片块、`replace_image`、找不到 |
| 知识库 | `wiki_*` | 建节点、列子节点（分页） |
| 素材 | `medias_*` | 小文件整传、分片准备 |
| 云空间 | `drive_*` | 列文件、删除、已删 |
| 画板 | `board_*` | 建、读节点、改、无权删（→ 重新授权）、docs_ai 里的画板 |
| 多维表格 | `bitable_*` | 应用、表、字段（含公式、关联、双向）、视图、记录增删改查、订阅 |
| 事件 | `event_edit.frame`、`event_endpoint.json` | 长连接地址、protobuf 帧解码、`drive.file.edit_v1` 解析、ping 间隔 |

另有 `a_sync_longer_than_the_token_never_stops_for_it`（2.5 小时的调用：提前 10 分钟续期一次，飞书提前拒旧 token 时再续一次重发，一个都不失败）和 `a_wiki_node_with_2000_children_says_so`。

### 12.2 真实租户端到端（`tools/harness/feishu_live.py`）

经 `quiet feishu`，每台「设备」一个临时库。全部「是」：

| 项 | 结果 |
|---|---|
| 从链接新建（拉下来、本地改推上去、飞书改拉下来、再同步无改动） | 是 |
| 同一块冲突（报冲突、本地留我方、冲突块不推、其他块照推） | 是 |
| 文件夹 ⇄ 知识库：新建、改名（两边）、移动、本地删除进「从 Quiet 删除」、飞书删除进 Quiet 回收站 | 是 |
| 「也在飞书删除」：本地删掉整个文件夹，飞书上连同子孙删掉、不被提到上一层、再同步不拉回来 | 是（修后，见 12.5） |
| 文件夹 ⇄ 云空间文件夹：推上去、子文件夹成云空间文件夹、飞书改拉下来、改名、删除进「从 Quiet 删除」 | 是（修后，见 12.5） |
| 图片（推上去、拉下来进 `.assets`、再同步无改动） | 是 |
| 画板（成飞书画板、元素推上去、飞书改拉下来、再同步无改动） | 是 |
| 数据表（成多维表格节点、记录双向、再同步无改动） | 是 |
| 两台设备（接管不重复新建、无冲突、互相传改动、另一个空库连同一空间全部拉下） | 是 |
| 断网（报离线、不丢改动、恢复后推上去） | 是 |
| token 到期续期、被飞书拒后续期重发、续期失败提示重新连接 | 是 |
| 事件长连接触发拉取（轮询间隔 900 秒，飞书改完 13.9 秒本地已更新） | 是 |

### 12.3 大库与频控（`tools/perf/feishu_big.py`）

`gen_library.py --vault 10000` 的结构建进测试知识空间：174 个文件夹、9961 篇有正文的文档（建库 99 分钟，每秒 1.67 篇，按 `x-ogw-ratelimit-reset` 等了 307 次；Inbox 撞上单节点 2000 个子节点的上限，39 篇没建成）。同步进空的临时库，`QUIET_FEISHU_TRACE` 记每个请求：

| 阶段 | 用时 | 请求 | 其中 | 429 |
|---|---|---|---|---|
| 首次同步，跑 10 分钟后 SIGTERM（相当于暂停/退出） | 601 秒，925 篇 | 1447 | 列子节点 520、读正文 925 | 0 |
| 续上 | 3231 秒，再 9246 篇 | 10433 | 读正文 9247、已拉的 924 篇只查 revision、列子节点 260 | 0 |
| 再同步一次，什么都没改 | 184 秒 | 262 | 列子节点 260，**读正文 0** | 0 |

- 首次同步 1 万篇合计约 64 分钟，稳定在每秒 3 篇左右，令牌桶让请求始终在限额内，没有触发 429。进度从 `0/10170` 走到 `10170/10170`；**前 5 分钟在列节点，这段没有进度**（见 12.6）。
- 续上不重读已拉的正文，只查 revision；第二次同步不请求任何没变的内容，耗时全在列子节点（每分钟 100 次）。
- 测完全部删除（`feishu_big.py clean`）。第一次清理有约 2000 篇没删掉：Inbox 正好 2000 个子节点，又被上移挤过上限，它下面的删除全回 1061001，脚本却没检查结果；接着删根节点时，没删完的文件夹被飞书提到了空间顶层（知识库删除是异步的，见 12.5 最后一行）。改成只记删成的、每轮只删没有子节点的、根节点最后删，再清一遍到 0。

小规模对照（30 篇 + 174 个文件夹）：首次 124 秒、324 个请求；续上和二次各 33 秒、60 个请求、读正文 0。

### 12.4 桌面

- harness（`tools/harness/feishu_sync.py`，假飞书）：设置分区未连接 → 连接中 → 已连接 → 添加同步对话框 → 选好位置 → 预览 → 同步完成 → 冲突提示条 → 列表 → 断开，10 张截图都对，文件、冲突记录、元数据里的链接都核对通过；窗口在最右屏外缘，不抢焦点，跑完无残留进程。
- 真实流程走到扫码页（离屏 harness，不设 `QUIET_FEISHU_FAKE`）：设置 › 同步 › 飞书 › 连接，出现二维码和「第 1 步：在飞书里设置 Quiet」「用飞书扫码，或在浏览器打开并确认，只需一次」。扫码要用户本人：用飞书 App 扫码（或点「在浏览器中打开」），在确认页点「创建」，再在授权页点「授权」；之后添加同步就能选自己的知识库或文件夹。

### 12.5 验收中修的问题

| 问题 | 修法 |
|---|---|
| 画板、多维表格没接进 App 和 CLI 的同步 | `local::Extras` 两端共用 |
| 事件长连接收不到别人的编辑：没订阅文档 | 每轮订阅最近改过的 200 篇（`Subscriptions`）；CLI `sync --watch` 也听长连接 |
| 本地改名或改过再删除，没进「从 Quiet 删除」 | 离开判定按 revision 和标题，不只看 `obj_edit_time` |
| 树同步里飞书改的画板不下来 | 有画板的文档每轮都比 |
| 只是图片宽高不同也算改动 | 比较时去掉宽高 |
| 首次同步只有第 3 步有进度 | 三步连起来算 |
| 云空间文件夹里本地子文件夹建成了 docx，子文档丢失，删除整轮报 1061003 | 文件夹建成云空间文件夹（`make_folder` / `create_folder`），回收站也是 |
| 桌面 `Pausable` 没转发 `create_table`，飞书上新建的多维表格成了只读链接 | 补上，连同 `create_folder` |
| 首次同步在建本地页和写链接之间被打断：下次把节点再拉一份「(2)」，孤儿页当新页推上飞书（重复） | 先记 `pulling.json`，下次按记录认领那一页 |
| token 提前量 5 分钟 | 10 分钟；长同步测试 |
| 131003（单节点 2000 个子节点）报原始错误 | 只这一篇失败，桌面（十种语言）和 CLI 说「这个位置下的页面太多（上限 2000）」 |
| CLI `--json` 时进度全静音 | stderr 出 JSON Lines（`{"event":"progress",…}`），`--quiet` 才静音 |
| 脚本给的固定 token 长同步中途过期 | `QUIET_FEISHU_TOKEN_CMD`：被拒时再跑命令拿新的 |
| 「也在飞书删除」时本地删掉文件夹，飞书只删文件夹那一篇，子页面被提到上一层，下一轮又拉回本地 | `delete_down`：先删子孙（不离开的挪到上一层），等下面空了再删自己；飞书删除异步完成，中间等一会儿、已删的「找不到」算删掉。假飞书加异步删除模式，两种都测；真实租户 `delete_folder` 用例 |

### 12.6 已知问题与限制

- 列知识库子节点每分钟 100 次：174 个文件夹的树每轮约 3 分钟；首次同步前几分钟只在列节点，界面显示「正在同步…」、CLI 没有进度行。后续按 `obj_edit_time` 只下钻变了的子树。
- 事件只能订阅自己是所有者或管理员的文档，只订最近改过的 200 篇（每轮再加 20），其余靠轮询。
- 云空间文件夹改名不跟（飞书没有对应接口可用）；L7：云空间文件夹里单篇数据表改名失败（只这一篇报错）。
- 单节点下最多 2000 个子节点，超出的页面每轮报一次失败。删除会把子节点提到上一层，可能把那一层挤过 2000；**父节点超过 2000 个子节点时，它下面的节点都删不掉**（`DELETE` 回 1061001 unknown error），挪到别处或等它降到 2000 以内才能删。
- `docs_ai` 建文档每分钟 20 次；Quiet 走知识库建节点 + `PUT`，不受影响，但云空间文件夹里大量新建会慢。
- 中途打断后的认领只覆盖第 1 步（新拉的页面）；「父节点离开、子节点上移重拉」那一处同样的窗口还没覆盖。

### 12.7 怎么跑

```sh
cargo test --release -p fdl_core --lib feishu              # 夹具回放、假飞书引擎测试
python3 tools/harness/feishu_sync.py                       # 桌面（devtools 版）
python3 tools/harness/feishu_live.py                       # 真实租户，全部用例
python3 tools/perf/feishu_big.py seed 10000 STATE.json     # 大库：建、同步、删
python3 tools/perf/feishu_big.py sync STATE.json
python3 tools/perf/feishu_big.py clean STATE.json
```
