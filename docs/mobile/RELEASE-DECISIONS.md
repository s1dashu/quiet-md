# iOS 正式版：自己拍板的决定

推到「可以提交 App Store」时按产品原则自己定的事，一条一行，写清楚为什么。用户第二天可以逐条推翻。

- 2026-12-04 合并：feat/mobile-sync 合进 feat/cloud-sync（dffbaf53）；`local.rs` 的 `UreqHttp` 保留 iOS 排除（iOS 走 NSURLSession）；`shared-mock/library-zh` 两边都改过，按合并后的指南源码用 `build.py --lang zh` 重新生成，不手拼。
- 2026-12-04 打包用 xcodegen 生成 Xcode 工程（`packaging/ios/project.yml`，工程不进仓库）：App Store 要求 asset catalog 图标、dSYM、归档和自动签名，手搓 .app 做不到；工程没有自己的源码，构建阶段跑 cargo 把 `quiet_md` 放进 bundle，Xcode 负责签名和归档。日常真机调试仍用 device.sh（不改签名、不碰账号）。
- 2026-12-04 环境按编译配置区分：Release（App Store）连 `https://api.quiet.md`；Debug、device.sh 和 simulator.sh 也默认连正式环境（用户 2026-12-04 定：手测一律用正式环境），只有自动化端到端（`test:` 测试登录）和服务端改动的先行冒烟显式设 `QUIET_CLOUD_API=https://staging.api.quiet.md`；地址在编译时写进二进制（`QUIET_CLOUD_API`），正式包里没有切环境的入口。
- 2026-12-04 版本号用工作区的版本（三个 Cargo.toml），build 号用 HEAD 的提交数：同一条分支上只增不减，不用手维护；`BUILD=<n>` 可以覆盖。
- 2026-12-04 隐私清单只声明真用到的：邮箱、名字、用户 ID、用户内容（都只为功能、都关联账户、都不追踪）；Required Reason API 只有文件时间戳（C617.1，容器内）和开机时间（35F9.1，Rust `Instant` 的 mach_absolute_time）。没有磁盘空间、UserDefaults 的调用，不声明。
- 出口合规（2026-12-13 改，12-04 那条 `false` 已作废）：Quiet 自己实现了端到端加密，申报为 `true`（标准算法，5D992.c），结论和每次上传怎么回答见 [cloud-e2ee.md「出口合规」](../design/cloud-e2ee.md)。任何 build 都不报 `false`，Info.plist 不写 `ITSAppUsesNonExemptEncryption=false`；由发版会话在 App Store Connect 上按实情填。TestFlight 1996、1998 曾被误报为 `false`（API 不让改已填的值），2026-12-15 已设为过期。2026-12-15 起旧 GPUI 手机版（Quiet.md）冻结，手机端由 Quiet Next 接替；2051、2055、2105 如实填了问卷（标准算法、不上法区，Apple 判为豁免，记为 `false`），不加测试组；更早的 1965、1992、1994 不填。 2026-12-18 复查（端到端加密已取消，ec4d65d7）：答案不变，仍是「用了加密、只用标准算法、可豁免」，不能报「不含加密」。理由有二：一是为了迁移，已加密的云端文件夹要靠恢复码解成明文（`fdl_core::remote::cloud::e2ee`、`src/cloud/e2ee.rs`），所以 XChaCha20-Poly1305、X25519、Ed25519、HKDF 这些库都还编进了 iOS 包；二是实时推送的 TLS 用的是自带的 rustls/ring，不走系统，iOS 上也是这样（`crates/core/Cargo.toml`）。迁移代码删掉以后，第二条仍然在，答案还是一样。每次上传都照 2051 那次填问卷。
- 2026-12-04 不需要任何权限说明文案：App 不用相机、相册（插图走系统文件选择器，不需要授权）、定位、通讯录、麦克风；剪贴板用 UIPasteboard 读写不需要声明。以后加了再补。
- 2026-12-04 启动画面用 `UILaunchScreen` + 资源目录里的页面底色（浅色白、深色近黑），不放 Logo：GPUI 首帧很快，Logo 一闪而过反而像卡顿；视觉明天用户可以改。
- 2026-12-04 Google 登录改用 iOS 类型的 OAuth 客户端：PKCE + state + nonce，Google 把结果回调到客户端 ID 反过来的 URL scheme，ASWebAuthenticationSession 直接接住，用 code 换 id token 不带密钥（`signin::Mobile`）。客户端 ID 写在 `packaging/ios/Config/Base.xcconfig` 的 `GOOGLE_IOS_CLIENT_ID`，经 Info.plist 的 `QuietGoogleIOSClientID` 运行时读取；它不是密钥，可以进仓库。
- 2026-12-04 桌面客户端密钥那条路只给开发 build 留着：Xcode 的构建阶段（App Store 包）一律 `unset QUIET_GOOGLE_DESKTOP_SECRET`，正式包里不可能有；device.sh 在 `GOOGLE_IOS_CLIENT_ID` 为空时才从钥匙串注入（iOS 客户端建好前真机还能登录测试），填上后自动不再注入。没删，因为删了今晚真机就没法登录了。
- 2026-12-04 Sign in with Apple 用系统的 ASAuthorizationController（AuthenticationServices），请求姓名和邮箱，nonce 原文随机 32 字节，请求里放它的 SHA-256 十六进制，原文连同 identity token、authorization code、首次授权才有的姓名发给 `POST /v1/auth/apple`。按钮排在 Google 前面，浅色模式黑底白字、深色模式白底黑字（Apple 的规范），文案「通过 Apple 登录」。
- 2026-12-04 Apple 登录的 entitlement 只放在 Xcode 工程里（`Quiet.entitlements`）；device.sh 用的是团队通配开发描述文件，带不了这个能力，加了会装不上，所以开发包里的 Apple 按钮点了会报「没能登录」，要在 TestFlight 包上测。
- 2026-12-04 注销账号沿用现有接口（设置 › 同步 › 注销账号，确认框写清后果），服务端顺带撤销 Apple 授权；手机上的确认文案改成「这台设备上的文件仍在『文件』App 里」，不删本机文件。
- 2026-12-04 没在同步的文件夹（手机上只该有云端文件夹）：不静默删除任何用户文件。① 别的设备从云端删掉的文件夹：标「已在别的设备上从云端删除」，给「重新上传」（主按钮）、「找回」、「移除」；② 只在本机的文件夹（老开发版留下的本地库）：侧栏名字旁出琥珀点，点开给「上传到云端」（主按钮）和「移除」。「移除」只是从列表去掉（同时断开云端链接），文件留在「文件」App 里，确认框写明。正式版是第一个 iOS 版本，不会有老版本本地库，所以不做启动时的弹窗，只在侧栏提示，不打断。
- 2026-12-04 Apple 登录的线上验证写成 staging 的忽略测试（`cloud_live_staging::signing_in_with_apple_and_deleting_the_account`：测试令牌当 identity token，登录后立即注销这个临时账号），不在手机上弹登录页。今晚跑到了 `/v1/auth/apple`，被 staging 的封闭测试白名单拒绝，接口本身是通的；白名单开放后再跑一遍即可。
- 2026-12-04 节奏（用户定）：先上 TestFlight 给内部测试员，不急着送审上架。内部测试不需要 Beta 审核，外部测试和正式送审才用得上下面这条白名单。
- 2026-12-04 送审期间 prod 白名单放行 `@privaterelay.appleid.com`（2026-12-04 已加），审核员用自己的 Apple ID 走 Sign in with Apple 即可登录，不需要另建演示账号。审核通过后必须用 `cloud/scripts/allowlist.sh prod remove @privaterelay.appleid.com` 撤掉，否则所有隐藏邮箱的 Apple 用户都能注册。
- 2026-12-04 审核备注（App Review Information › Notes）写：用 Sign in with Apple 登录即可，不需要测试账号；账号可在 App 内 设置 › 同步 › 注销账号 删除。
