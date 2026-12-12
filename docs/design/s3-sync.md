# 设计：S3 兼容的第三方同步（第一期）

状态：P0–P4 已实现（2026-12-10）。范围是一个顶层文件夹 ↔ 一个桶里的一个库，
其余沿用 `docs/design/sync.md` 与 `cloud-sync.md` 的既有决定。

已完成：签名、桶内布局、`SyncRemote`、本机连接/链接/钥匙串、每文件夹的同步线程、
设置页（字段如下）与侧栏状态。未做：清理云端存储的 GC 与整库清空、导入/导出两个
按钮、`quiet sync` 的命令行入口、版本抽屉（云端历史）。

## 1. 位置

同步已经是三层（见 `docs/ARCHITECTURE.md`）：

```
Http → SyncRemote → engine::sync → 后端自己的 local → 运行时 → 界面状态
```

`GitHub` 和 `QuietCloud` 各是一个 `SyncRemote`，`engine::sync` 一视同仁。
S3 是第三个实现：**不改 engine、不改格式、不改文档库**。

## 2. 桶里的布局

```
<prefix>/v1/format.json                 { "v": 1 }
<prefix>/v1/objects/blob/<aa>/<sha>     文件内容（不可变）
<prefix>/v1/objects/chunks/<aa>/<sha>   超过 32 MB 的文件：分片清单
<prefix>/v1/objects/tree/<aa>/<sha>     目录树（不可变）
<prefix>/v1/objects/commit/<aa>/<sha>   提交（不可变）
<prefix>/v1/objects/chunked/<aa>/<sha>  整文件的 blob id → 分片清单的 id
<prefix>/v1/objects/depth/<aa>/<sha>    提交的深度（十进制）
<prefix>/v1/heads/<branch>/<device>.json  这台设备的头指针（唯一可写的对象）
```

对象格式就是 `crates/core/src/remote/cloud/object.rs` 的那一套（blob / tree /
commit / chunks，git 风格 SHA-1），所以一个库可以被 Quiet 的云同步、S3、
以及以后的任何后端读懂，`engine::State.files`（path → blob id）也通用。

## 3. 头指针：每台设备一个文件，按深度选

S3 不保证支持 `If-Match` 条件写（七牛 Kodo、部分 NAS 网关就不一定），所以
不把正确性押在它身上：

- 每台设备只写 `heads/<branch>/<自己的 device id>.json`——**每个键永远只有一个写者**，
  不会丢更新。
- `head()` = `LIST heads/<branch>/`，取 `depth` 最大的；并列时取 `commit` 字典序最小的
  （确定性，所有设备算出同一个）。
- `commit(parent)` 先看当前的 `head()`，与 `parent` 不同就返回 `Error::Rejected`，
  `engine` 会重新 pull → merge → push（和 GitHub 的 CAS 失败同一条路径）。
- 所以**常见情况是严格线性**的：两台设备同时推送，后到的那台看到头已移动，重试合并。
  只有在「检查之后、写指针之前」的极小窗口里两台都写成功，才会短暂分叉；
  下一轮其中一台把对方当 head，正常合并且**不丢数据**（本地磁盘仍持有自己的版本，
  `State.files` 是三方合并的 base）。
- `depth` 存在指针和 commit 对象旁（`objects/depth/`），**不按设备时钟排序**，
  时钟只用于显示。

如果以后确认某个服务支持条件写，可以加一个「单头 + If-Match」模式（少一次 LIST），
但不作为默认。

## 4. 配置项（对齐常见的第三方 S3 面板）

| 字段 | 说明 |
|---|---|
| Endpoint | `http://s3.cn-east-2.qiniucs.com/`、`https://host:9000`、`host` 都接受；尾部 `/` 去掉；路径前缀保留 |
| Access Key | 明文存 `config.json`（不是机密） |
| Secret Key | **只在系统钥匙串**，`config.json` 只存连接 id |
| Bucket | 桶名 |
| Region ID | SigV4 的 scope；服务端 301 时按 `x-amz-bucket-region` 报出正确值 |
| Prefix | 桶内路径，默认空 |
| Addressing | `Path`（默认）/ `VirtualHosted` |
| TLS Verify | 默认校验；`Skip` 才关（自签证书），界面上要写清风险 |
| Timeout (s) | 单请求总超时，默认 30 |
| Concurrent Reqs | 并发请求数，默认 4，上限 32 |

明文 `http://` 只对自建端点开放（`Limits::allow_http`），走同一条 `UreqHttp`。

## 5. 错误与提示

`remote::Error` 原样使用：401/403 → `Auth`，404 → `NotFound`，429 → `RateLimited`，
5xx/连接失败 → 重试后 `Offline`/`Other`。区域写错时读 `x-amz-bucket-region`，
给一句「桶在 cn-east-2，把 Region ID 改成它」，不显示 HTTP 原文。

## 6. 界面

设置 › 同步 › 另一种同步方式（一行「S3 兼容存储」，与 Google / Apple / 邮箱 并列；点「配置…」展开参数，多个连接留在配置里，界面一次改一个）：

- Endpoint、Access Key、Secret Key（掩码，留空表示不改）、Bucket、Region ID、前缀、
  Addressing（路径 / 虚拟主机）、TLS Verify（校验 / 跳过）、Timeout (s)、Concurrent Reqs。
- 保存：写 `config.json`，Secret 进系统钥匙串；随后所有已链接的文件夹立即同步。
- 测试连接：HEAD 桶、写读删一个探针对象、探测条件写，结果写在按钮旁
  （支持条件写 / 忽略条件写 / 失败原因）。
- 下面列出这台电脑的每个顶层文件夹：同步状态一行，开始/停止同步、立即同步、
  暂停/继续；第一次同步两边都有文件时给「合并」。

## 7. 运行

每个已链接的文件夹一个线程（`src/s3/runtime.rs`）：文件夹有改动、点了立即同步、
或每分钟一次的轮询（S3 没有推送）时同步；本地改动等 2 秒安静后再读。失败按
`cloud::local::retry_at` 退避，同步状态写进 `<app data>/s3/folders/<key>/status.json`，
重启后侧栏立刻显示上次的状态。侧栏的状态和提示与云同步共用
（`src/sync_status.rs` 决定一个文件夹是云端的还是第三方的）。

## 8. 不做的事

- 不把文件夹「镜像」成桶里的普通文件（那要另写一套删除/冲突判定，等于复制 engine）。
- 不改 `store::FORMAT`、不往文档库里写任何同步状态。
- 不在浏览器里存 Secret Key（S3 只做桌面）。
