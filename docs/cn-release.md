# 安装、更新和发行维护

## 选择安装包

到 [GitHub Releases](https://github.com/junyi-deep/herdr-cn/releases/latest) 查看签名状态并下载当前平台的安装文件。

| 支持目标 | Rust target | 首次安装 | 内置 Core 来源 |
|---|---|---|---|
| `macos-arm64` | `aarch64-apple-darwin` | 打开 DMG，将 Herdr CN.app 拖入有写入权限的应用程序目录，然后推出映像 | `herdr-core-macos-aarch64.tar.gz` |
| `windows-amd64` | `x86_64-pc-windows-msvc` | 运行 EXE，安装到当前账户的 `%LOCALAPPDATA%\Programs\herdr-cn` | `herdr-core-windows-x86_64.zip`，含 ConPTY |

第一次启动不需要下载 Core。程序目录里有 `herdr-core`、`hc`、`herdr-cn-report`、许可证、第三方声明和 `components.json`。macOS 的程序在 `Contents/MacOS`，声明和版本表在 `Contents/Resources`。内置布局、mod 和语言资源编译进应用。App 校验固定版本，Core 缺失或损坏请从同一仓库重装完整包。Claude Code、Codex CLI 和 Git 需另行安装，两个 Agent 各自登录。

应用数据与安装分离。默认目录为 `~/.config/herdr-cn`，可用 `HERDR_CN_HOME` 指定独立目录。迁移或重装前先停止派发、妥善处理正在运行的终端，退出应用并备份整个数据目录。macOS 删除应用包、Windows 卸载当前用户程序都保留配置、个人 mods 和任务历史。Windows 如有旧 Core 的进程仍占用文件，请先保存工作、关掉相关会话，必要时重启后重试。卸载前可从更新网络设置清除保存的凭据。

发布页中 `ad-hoc` 表示本地临时签名，未取得 Apple Developer ID 或公证。`unsigned` 表示没有 Windows Authenticode 签名。系统或企业策略可能阻止运行。遇到阻止，请先校验来源，并遵循本机安全策略。清单的 Ed25519 签名与系统的发行证书用途不同。

## Windows 安装时的进程占用

安装前请先保存终端中的工作。交互安装会核对安装目录中的应用和 Core。只有同意关闭后才会向匹配的窗口发送正常关闭请求，再核对当前数据目录对应的 Core 进程路径、版本和 PID，调用其 `server stop`。这会中断该 Core 托管的终端及正在执行的任务。拒绝时不替换文件，已经同意并关闭的程序不会因稍后取消而自动恢复。另一个数据目录或后台窗口仍占用时，请手动退出相关实例后重试。静默安装不主动关进程，检测到占用时返回准备失败（退出码 7）。

## Windows 命令行

安装器默认勾选将应用目录追加到当前用户的 PATH。可取消勾选，卸载时只移除安装器记录的条目。打开新终端后运行 `Get-Command hc -All` 确认优先级，已有同名命令时用 `& "$env:LOCALAPPDATA\Programs\herdr-cn\hc.exe" ls`。应用内更新不更改用户 PATH，可重新运行同版安装器启用此选项。内置终端始终优先使用随包目录。外部命令行和桌面端应使用相同的 `HERDR_CN_HOME` 或 `XDG_CONFIG_HOME`，否则看到的会话会不同。不要单独替换 Core。

编队会搜索用户主目录的 `.local/bin`、进程及系统和用户 PATH、`NPM_CONFIG_PREFIX` 和 `%APPDATA%\npm`。如果用 npm 配置文件更改了全局目录，运行 `npm.cmd prefix -g` 定位目录并在设置或成员配置中选择其中的 `claude.cmd` 或 `codex.cmd`。同名 PowerShell 和无扩展名入口也可用。仅支持对应官方包的 npm 目录布局。清空设置中的路径并保存可重新检测，成员自定义路径优先，已创建任务保留原成员快照。

应用从本地包声明解析原生程序或 Node 入口，不执行启动脚本。看到缺少 Node 的提示时先检查 `Get-Command node.exe`。正确识别路径不保证登录或供应商可用，请在相应 CLI 中检查授权与连接。不要把密钥填入编队参数。

## 首次安装前核验

从可信的源码副本取出 [update-ed25519.pub](../packaging/update-ed25519.pub)。单独信任与下载文件同站提供的公钥无法防范整个发布站被替换。使用 OpenSSL 3 或更新版本验证同一 Release 的 `SHA256SUMS` 与 `SHA256SUMS.sig`，再对比目标文件的哈希。当前信任根的 DER SHA-256 指纹为 `431444d83a6bf5ff43aa2d530ceca8ceaae66feb82fb536fac1009c90a6c2d77`。

```sh
openssl pkey -pubin -in update-ed25519.pub -outform DER | openssl dgst -sha256
openssl pkeyutl -verify -rawin -pubin -inkey update-ed25519.pub -in SHA256SUMS -sigfile SHA256SUMS.sig
shasum -a 256 herdr-cn-*-macos-arm64.dmg
```

Windows 使用 `Get-FileHash -Algorithm SHA256 .\herdr-cn-*-windows-amd64.exe`。只有文件名对应的哈希完全一致才可继续。

## 更新与代理

打开设置的更新页面。自动模式每小时检查、下载并在正常退出或主动重启时应用。仅通知模式由用户发起下载和应用。关闭模式仍可手动检查。启动时设置 `HERDR_APP_NO_UPDATE=1` 可禁用自动和手动升级。源码构建默认不自更新。

打开“设置 → 更新 → 应用网络设置”。“不使用代理”“使用系统代理”（Windows）和“手动 HTTP”互斥。手动地址例如 `http://127.0.0.1:7890`，用户名和密码单独填写。切换模式保留上次保存的手动设置，在其他模式不使用这些凭据。只想改变路由时点“保存”。“保存并测试”会跟随 HTTPS 重定向、下载真实更新清单及当前平台完整归档，校验签名和 SHA-256 后删除临时文件。它不执行安装，也不验证模型供应商或其他工具的认证。

| 入口 | 生效方式 |
|---|---|
| 更新检查、更新归档、更新说明媒体和下载测试 | 使用系统 curl。每个请求固定代理和绕过规则，重定向仅允许 HTTPS。初始 URL 和重定向后的错误分开显示。安装器 EXE、DMG 由浏览器下载时遵循浏览器设置。 |
| 可选的应用内反馈 | 配置反馈服务后，用户主动发送的 JSON 与图片表单采用同一策略。未配置时不会启用新服务。遥测在 CN 版本中保持关闭。 |
| 扩展 `fetch` 和 Git HTTP(S) 依赖镜像 | 新请求或拉取重新读取地址和绕过规则，扩展仍须通过目标及重定向权限检查。Git 自身的配置可能覆盖环境变量。 |
| 新开的本地终端、分屏、小队 CLI 与实际重启的角色 | 每次启动通过 Core 的 `terminal.run` 注入大小写两种 `HTTP_PROXY`、`HTTPS_PROXY`、`NO_PROXY`，清空 `ALL_PROXY`。直连清空代理值并设置 `NO_PROXY=*`。只影响支持标准环境变量的工具。已运行的会话和仅重新接入的终端不变。 |

应用不修改 Windows 代理、全局 Shell 配置、CC Switch 或模型设置。Shell 启动脚本和子工具可自行覆盖配置。远程终端、外部 `hc`、任意扩展运行的命令、外部浏览器、SSH、原始 TCP 与 WebSocket 不由该设置接管。本地 Core 的管道或套接字不走 HTTP。回环主机、IPv4 回环段和 IPv6 环回地址列入绕过规则，具体支持取决于客户端的 `NO_PROXY` 解析能力。

系统模式通过 `WinHttpGetIEProxyConfigForCurrentUser` 只读获取当前用户静态设置。按目标协议优先选用 `http=` 或 `https=` 配置，其次取通用代理。仅支持 HTTP 代理服务器。没有对应代理或只有 PAC/WPAD 时直连，不执行脚本、不做自动登录。读取失败或不支持的代理协议会报错。绕过列表支持 IPv4、普通域名、`*.example.org` 和全局 `*`。更新器按同一份设置逐跳匹配目标，`example.org` 只匹配该主机，`*.example.org` 只匹配子域。子进程仍接收可移植的 `NO_PROXY` 后缀，其匹配范围取决于客户端。不转换 `<local>`、带端口、IPv6 系统例外和复杂通配符。

沿用数据目录中的 `update-network.json`。密码只由系统凭据库存储，绑定代理地址、用户名及随机引用。只对受控的手动代理 curl 请求通过匿名管道传递，命令行中没有凭据。用户名及地址未变时留空密码会保留原凭据。扩展、Git、终端和角色 CLI 只接收无凭据路由，需要认证的工具应使用其自身支持的安全方式。HTTP 代理基本认证应只用于可信的代理链路。

### Windows 企业证书与吊销排障

旧版提示“WinHTTP 首跳通过，curl 复核失败”表示 HEAD 探测拿到了 HTTP 响应，但随后 curl 仍未能下载清单。看到 `CONNECT 200` 和 `HTTP 000` 同时出现，说明已建立代理隧道，目标 HTTPS 请求没有返回有效 HTTP 状态。按[微软错误码表](https://learn.microsoft.com/en-us/windows/win32/com/com-error-codes-4)，`0x80092012` 只能确定吊销状态无法核验，不能据此断言吊销服务离线或证书已吊销。

清单、更新归档及其已知 GitHub 分发主机的 HTTPS 请求出现 Schannel 吊销状态未知或离线错误，且未收到 HTTP 响应时，更新器在确认同一路由后可发起一次 [WinHTTP GET](https://learn.microsoft.com/en-us/windows/win32/winhttp/option-flags)。此请求启用吊销检查，禁用自动重定向、认证和 Cookie。使用实际连接的对端证书执行[完整链吊销检查](https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/nf-wincrypt-certgetcertificatechain)和 [SSL 主机名策略检查](https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/nf-wincrypt-certverifycertificatechainpolicy)。两项均成功才可使用响应。需要代理凭据、代理隧道无法确认、已吊销、主机名或信任链错误均不会触发此请求。此流程无法补齐企业证书缺少的吊销信息。

在受影响账户下，将 [diagnose-update.ps1](../scripts/diagnose-update.ps1) 保存到本地并按组织策略运行。无需管理员权限。也可以用 `-ProfileDir` 指定独立的 Herdr 数据目录。

```powershell
powershell.exe -NoProfile -File .\diagnose-update.ps1
powershell.exe -NoProfile -File .\diagnose-update.ps1 -AssetHost
```

第一条命令按已保存配置检查 GitHub 清单首跳，第二条仅检查 `release-assets.githubusercontent.com` 的 TLS 握手。两次探测都不跟随重定向，不取凭据，不输出证书主体、代理地址或路径。遇到 407 时未检查到远端证书。首跳返回 302 只代表此时清单入口可访问。系统 TLS 校验通过后，`EntireChain online` 单独报告同一对端的全链在线吊销复核结果。链中第 0 层是服务器证书，CRL 和 OCSP 标记仅表示存在相关信息，不能据此确定可达性或缓存命中情况。若状态是 `RevocationStatusUnknown` 或 `OfflineRevocation`，请管理员结合失败时间和链层级核对 Windows 实际的吊销访问路径。

在 Windows x64 上可用以下联网测试强制覆盖 WinHTTP 路径。测试只模拟 curl 返回的错误，实际连接公开主机，逐跳验证 TLS，下载并核对清单签名和完整归档哈希，不执行安装。

```powershell
cargo test --locked --manifest-path crates/herdr-cn-update/Cargo.toml strict_public_update_get -- --ignored
```

开发回归使用 Python 3.11+ 和 OpenSSL 3+。在仓库根目录构建探针，随后运行隔离检查。默认仅连接临时本机代理和不受信任的测试端点。追加 `--live` 会联网直连和经代理分别下载完整的公开版本，再对清单和归档逐跳注入无效证书。脚本只允许预期的两个公开主机，GitHub 调整重定向顺序或跳数时须先复核测试期望。

```sh
cargo build --locked --manifest-path crates/herdr-cn-update/Cargo.toml --example probe
python3 scripts/check-update-tls.py crates/herdr-cn-update/target/debug/examples/probe
```

更新程序默认使用 `System32\curl.exe`，忽略用户 curl 配置、进程代理和环境 CA 覆盖。使用 [Schannel 的系统信任策略](https://curl.se/docs/sslcerts.html)，保留主机名、证书链、吊销和独立的更新签名检查。旧版自定义 CA 和关闭校验字段会被忽略。程序不把失败连接提供的证书加入信任库，也不导入新的根。

`curl 35` 表示 TLS 握手失败，`HTTP 000` 表示该次请求没有收到有效 HTTP 状态码。先看错误中的清单或归档、初始连接或重定向阶段和具体 Windows 错误。[微软的证书链状态说明](https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/ns-wincrypt-cert_chain_policy_status)可用于区分以下情况。

1. 请管理员核对失败主机和时间。如果有企业 HTTPS 检查设备，按企业可信渠道核验根 CA、签发链和 SHA-256 指纹，确保代理返回完整中间链。通过[受管证书分发](https://learn.microsoft.com/en-us/windows-server/identity/ad-cs/distribute-certificates-group-policy)将批准的根部署到“受信任的根证书颁发机构”，中间 CA 部署到“中间证书颁发机构”。在受影响用户或计算机实际生效的证书存储中核对，禁止把服务器叶证书当根。
2. 在受影响用户上下文中，管理员可在获准的网络中对已核验来源的公开证书文件运行 `certutil -verify -urlfetch .\server.cer`。该命令会访问证书列出的地址。结合 Windows CAPI2 操作日志核对具体失败的链节点、AIA、中间证书、CRL 分发点、OCSP 响应以及有效期。不要在工单中粘贴带签名查询参数的链接或认证信息。
3. 让管理员从实际验证上下文检查相关域名的 DNS、代理、身份验证和防火墙规则。Windows 取回吊销信息的路径可能不同于 curl 使用的手动代理。检查签发服务有没有发布可用的吊销信息，必要时修复分发服务或重签检查设备证书。部署根 CA 无法替代 CRL/OCSP。恢复后分别重试“立即检查”和“保存并测试”。

| 提示 | 处置 |
|---|---|
| 代理不可达或 DNS 失败 | 检查本机监听端口、代理主机解析、防火墙和网络 |
| 407 | 确认用户名和密码，重新保存凭据。当前使用 HTTP 代理基本认证 |
| 连接超时或下载中断 | 检查代理和带宽，重试会重新下载，未完成文件不能进入交换阶段 |
| HTTPS 不受信任或证书链错误 | 确认主机名、系统时间、系统可信根和中间证书，联系企业管理员核对系统信任配置 |
| `CRYPT_E_NO_REVOCATION_CHECK (0x80092012)` | 无法确认吊销状态，核对链上各证书是否有可用吊销信息及 Windows 的访问路径。单凭此码不能判定缺根、断网或已吊销 |
| `CRYPT_E_REVOCATION_OFFLINE (0x80092013)` | 吊销服务不可用，核查 CRL/OCSP 服务和网络路径 |
| `CRYPT_E_REVOKED (0x80092010)` / `CERT_E_REVOKED (0x800B010C)` | 已吊销，停止使用并联系管理员核查和更换相关证书 |
| GitHub 资产重定向失败 | 核对代理能否访问 GitHub 返回的实际资产主机。日志不输出带令牌的重定向地址 |
| 写入或交换失败 | 检查空间、安装路径写权限和被占用的文件。暂停态及签名暂存包可供核对重试 |

发布后可从源码运行独立探针。第一条使用直连和临时目录，第二条读取已有配置并从平台凭据库取得授权。探针会下载完整归档并验证签名与哈希，不写安装目录。

```sh
cargo run --locked --manifest-path crates/herdr-cn-update/Cargo.toml --example probe
cargo run --locked --manifest-path crates/herdr-cn-update/Cargo.toml --example probe -- --profile "$HOME/.config/herdr-cn"
```

## 更新事务和恢复

1. 客户端只从 [固定清单地址](https://github.com/junyi-deep/herdr-cn/releases/latest/download/latest.json) 发现版本。用编译进程序的公钥验证 `signature` 对 `signed` 的原始 UTF-8 字节的签名，将签名内容与外层公开字段逐项比对。清单内含更新说明、版本、源码和 mods 提交、schema、两个目标、安装包和归档哈希。升级 URL 必须精确指向本仓库对应版本 tag。拒绝降级。
2. 临时下载到安装目录同级，校验归档 SHA-256 后解压，再验证所有文件的相对路径与内容摘要、产品版本、Core 版本、必需组件和 macOS 签名。已验证的目录以 `.new` 保存，签名清单保存在 `.new.json`。macOS 还会追加 `.noindex`。恢复和交换前均重新验证目录摘要，篡改暂存程序不能触发执行。
3. 升级仅在确认运行时可用且已安全暂停后交换。macOS 使用 `renamex_np(RENAME_SWAP)` 原子交换，保留上一目录为 `.old`。Windows 先移动旧目录，再放入新目录，短暂共享冲突有界重试，失败尝试还原旧目录。Windows 两次移动之间断电可能导致快捷方式失效。此时退出所有实例，从同级 `.old` 还原程序目录，或重新安装同一目标版本。不要删除数据目录。
4. 重启时核对记录的产品 Core ID 及隔离端点，需要切换 Core 时用 `server restart` 让原 holder 维持终端。程序从原数据目录执行 schema 检查、迁移、恢复和会话核对。已确认数据库、主窗口和 Core 健康后才清理旧程序。仍有句柄占用时旧目录可能保留。下载中崩溃将重新下载，完整暂存包在下次正常退出或显式重启时重试。手动暂停和不确定投递仍按运行时策略处置。
5. 不自动倒退数据库。新版本已经完成不可逆迁移时，不能用旧版覆盖运行。优先修复或重装同一版本，只有在完整备份、停止所有写入并核对未确认操作后，才可成对恢复旧程序与升级前数据副本。不能用升级前快照覆写升级后新增记录。

## 本地构建与发布入口

从仓库根运行 `just -f cn.just <命令>`。CN 脚本独立于上游的 `justfile`、`ci.yml` 和 `release.yml`。原来的 `just test` 继续可用。准备下节的工具、子模块、Git、OpenSSL 3 和 just。Windows 用 `py -3`，macOS 用 `python3`。发布还需登录 GitHub CLI，维护者须有仓库写权限。

| 命令 | 工作范围 |
|---|---|
| `build` | 锁定依赖构建应用与回报工具。共用 `CARGO_TARGET_DIR`，默认使用仓库的 `target`。 |
| `dev-check` | 构建后将 Cargo 实际选中的文件复制到独立开发目录，校验固定 Core 归档、启动版本和回报工具，不打开窗口。 |
| `dev` | 走同一检查并启动隔离桌面。可通过 `HERDR_CN_CORE_ARCHIVE` 指定下载好的官方归档，摘要不符即停止。 |
| `test-fast` | 本地入口、CN 界面、runtime 和更新器快速回归。不能作为合并、发布或上游兼容性依据。 |
| `test` | 保留原有 Python、Bun、UI、Rust、集成和文档测试，加跑所有 CN 流水线测试。安装冻结依赖后并行执行脚本与 Rust 两组。任何一组失败均返回失败。 |
| `test-serial` | 相同的全量测试串行运行。内存紧张时使用。两核及以下自动串行。 |
| `release-check` | 核对版本递增、标签、提交来源、API 基线、子模块和更新说明，在一次性克隆中验证上游并跑本地全量。不会提交、推送或创建标签。 |
| `release` | **真实发布**。仅在 main 使用。重复全部预检，提交显式暂存的修改，推送精确提交，等待两端 CI 成功，再创建并推送新标签，等待发布并从公开地址回验。 |
| `verify-release` | 在对应的版本提交读取最新正式版，下载八个公开文件，核对固定公钥指纹、两份签名、摘要、版本、提交、目标和内置 mods。 |

开发目录按工作副本及 Core 版本隔离，位于 Windows 本地应用数据或 macOS 用户缓存下的 `herdr-cn-dev`。测试使用独立的临时目录、会话和套接字。相同构建目录的 CN 命令发生冲突时会明确报错。请等待前一条命令结束，避免同时运行其他 Cargo 写操作。

发布前先完成[人工验收](cn-acceptance.md)，审阅待发布文件并逐一暂存，或先提交。未暂存改动、未跟踪文件、远端前进、重复标签或检查失败都会阻止后续步骤。CI 等待超时后先检查实际运行和远端引用。已推送标签的失败按下文处理，不能重打标签。流水线不会替你改版本或重写历史。

### 同一提交的原生产物复用

如需推送后直接离开，先在 main 的版本提交上执行 `just -f cn.just release-check`，核对提交并创建对应的注释标签。用 `git push --atomic --no-follow-tags origin HEAD:refs/heads/main refs/tags/vX.Y.Z` 同时推送两者，替换示例标签为实际版本。远端发布流程会先等待同一提交的 main 推送 CI 成功，再分配原生打包运行器。查询超时、结果失败或来源不匹配都会停止发布。该方式不执行本地发布后回验，可另行执行 `verify-release`。

- 主分支推送经过完整构建、测试、打包和安装验证。两个平台各自保留签名前的必要二进制和清单，并向 GitHub Actions 上传包含清单摘要的回执。回执保留 7 天。发布私钥仅进入正式发布的对应步骤。
- 标签流程先检查上游。只有同仓库、同一提交、主分支最新成功的推送 CI、同一次运行和尝试、两端回执齐全时才选择缓存。通过 [GitHub Actions 产物元数据](https://docs.github.com/en/rest/actions/artifacts) 取得预期摘要，单独校验缓存键、清单、目标架构、配置、文件集合、大小和 SHA-256。缺少回执或未命中时完整重建，命中但内容不符则停止。须保护 main、发布标签和能写入其缓存的工作流。上游试合并通过 [cache-mode](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#cache-mode) 禁用缓存访问。
- 命中后仍下载并核验官方 Core，重新执行平台签名或明确记录未签名状态、打包、安装和解压比对。macOS 使用同一构建的测试程序对解压出的组件重跑隔离 PTY。最终发布仍校验两端元数据并签署更新清单与校验表。
- `codex/cn-pipeline-benchmark` 分支仅在指定流水线文件发生变更时演练。先执行两端完整检查，再核对上游，要求两端都命中该次演练的独立回执，最后使用一次性密钥验证签名。演练不继承发布凭据，不生成标签或公开版本，其回执不参与正式发布。

## 锁定构建

CI 使用 Rust 1.99.0、Zig 0.16.0、Bun 1.4.5、Python 3.12 和仓库锁文件。macOS 需 Xcode 及命令行工具。Windows 需 VS 2022 C++、Windows SDK、LLVM/libclang、Git Bash、PowerShell 7、Inno Setup 6.7.1。在对应架构的原生系统从仓库根运行。构建时会下载锁定 SHA-256 的 Core 官方发布归档，安装和运行不依赖此下载站。

```sh
git submodule update --init --depth 1
bun install --frozen-lockfile
bun test scripts/cn-ui.test.ts
bun test scripts/api-lock.test.ts
python3 packaging/zig.py
target=aarch64-apple-darwin
product=macos-arm64
# Windows Git Bash 将上述两项改为 x86_64-pc-windows-msvc、windows-amd64，python3 可替换成 python
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"
export HERDR_APP_RELEASE=1
cargo test --locked --manifest-path crates/herdr-cn-update/Cargo.toml
cargo test --locked --manifest-path crates/herdr-cn-runtime/Cargo.toml
cargo build --release --target "$target" --locked --target-dir target --manifest-path crates/herdr-cn-runtime/Cargo.toml --bin herdr-cn-report
cargo build --release --target "$target" --locked -p herdr-app
python3 packaging/package.py "$product"
python3 packaging/test_release.py
```

打包输出在 `dist`。CI 还校验 API 与 notices 指纹、运行原生宿主升级和组件测试、挂载验证 DMG 或执行 Windows 静默安装、解压更新归档并与安装树逐文件比对。静默安装仅在 Windows GitHub 托管环境执行。macOS 还会使用解压出的 Core 与回报工具在隔离会话启动真实 PTY，交互脚本验证中文输入、运行时重建和原终端接续。安装测试无法替代在没有开发工具或外部 CLI 的干净桌面上断网首启、输入、升级重启及长时间运行验收。

Windows 安装程序采用 Inno Setup。[简体中文语言文件](../packaging/inno/ChineseSimplified.isl) 来自 [Inno Setup 6.7.1](https://github.com/jrsoftware/issrc/tree/cfdf48923178df4b4f040e038b423aa555a61ffc/Files/Languages/Unofficial)，仅统一了换行和行末空白，保留作者信息和[许可证](../packaging/inno/LICENSE)。

## 发行凭据和标签

- 必需的仓库 Actions Secret `UPDATE_SIGNING_KEY` 保存与公钥相匹配的 Ed25519 PKCS#8 PEM 私钥全文。私钥只用于发布任务，不放进源代码、构建产物、命令参数或日志。备份在受限制的密钥保管系统。丢失时必须经可信的完整安装包重新建立客户端信任。更换公钥前需设计由旧密钥认证的过渡版本。
- Apple 发行签名可配置 `APPLE_CERTIFICATE_P12`（Base64）、`APPLE_CERTIFICATE_PASSWORD`、`APPLE_API_KEY`（原始 p8）、`APPLE_API_KEY_ID`、`APPLE_API_ISSUER`。配置后执行 Developer ID、notarytool、stapler、codesign 验证，任一步失败会阻止发布。未提供时明确标为 ad hoc。
- Windows 可配置 `WINDOWS_CERTIFICATE_PFX`（Base64）和 `WINDOWS_CERTIFICATE_PASSWORD`。对应用、回报工具和安装程序进行 Authenticode 签名并校验。未提供时标记 unsigned。Core 保留上游二进制，两个平台均由哈希和签名清单覆盖。
- 仅发布作业有 `contents: write`，使用自动提供的 `GITHUB_TOKEN`。建议限制推送 `v*` 的权限并保护工作流文件。仓库迁移时需同时调整 `packaging/release.py` 和 `crates/herdr-cn-update/src/lib.rs` 的仓库地址以及修复链接。

在主分支更新根 Cargo.toml 的独立产品版本、Cargo.lock 和 CHANGELOG.md 的 `## [x.y.z]` 条目，核对 `upstream.json`、Core 版本及哈希、schema 迁移、API 快照和 notices 后提交。推送与产品版本精确匹配的新标签即可触发双平台测试和打包。签名任务检查两个平台提交、内置 mods 树、schema 及版本一致，创建 Release 草稿，先传主文件和校验签名，最后上传清单，再转为正式最新版。重新运行可继续同标签的草稿，已公开的版本拒绝覆盖。

在完成上述版本提交后，从仓库根目录执行以下命令。标签取自已提交的产品版本，同名标签已存在时命令会停止。若托管运行器不可用，可在 Actions 中重跑失败的作业。先核对同名 Release 状态，保留已经发布的版本。

```sh
version=$(git show HEAD:Cargo.toml | python3 -c 'import sys,tomllib; print(tomllib.loads(sys.stdin.read())["package"]["version"])') &&
  git tag -a "v$version" -m "Herdr CN v$version" &&
  git push origin "refs/tags/v$version"
```

## 同步上游

官方行为优先，CN 功能通过独立扩展保留。首个提交 `afdcb17` 是 App 源码快照。以 [upstream.json](../upstream.json) 为基线，按上次官方提交、官方最新提交、CN 当前提交三方合并。保留 CN 提交历史和用户数据，禁止整树覆盖、静默跳过路径或批量选择冲突的一侧。

### 每次同步的目标

- **Herdr App** 跟随 `herdrdev/herdr-app` 默认分支 HEAD。记录完整提交和该提交 `Cargo.toml` 中的 App 版本，CN 产品版本独立。新增、修改、删除、重命名、二进制、依赖、文档、工作流和子模块都要核对。变更涉及 CN 定制时，优先恢复官方实现，再以扩展承接定制，分别验证。
- **Herdr Core** 跟踪 `herdrdev/herdr-core` 默认分支和 [官方最新发布清单](https://releases.herdr.dev/core/latest.json)。`core.commit` 是跟踪的源码 HEAD，`core.version` 和 `core.release_commit` 对应实际引用的官方成品版本和标签提交。未发布的源码只读检查 OpenRPC。禁止将 Core 源码引入仓库、修改、打补丁或自行编译。
- 最新 Core 必须同时提供 macOS Apple Silicon 和 Windows x64 的官方原始归档。检查协议代际、所需 RPC、精确下载地址及 SHA-256。升级候选同时更新 [版本锁](../upstream.json)、[宿主 PIN](../src/cn_paths.rs) 和[归档哈希](../packaging/targets.json)。原生打包时再校验下载内容。缺少资产、标签移动、同版摘要变化、降级或契约不兼容时停止，查明原因后重新同步。运行时只使用同目录的固定 Core。
- **Ghostty** 来源或指针变化单独核对 `.gitmodules`、版本锁、Zig 依赖与许可证。Runner 仅供参考。

### 定制优先使用 Mods

新增功能和已有功能调整先用自定义 Mods、布局、配置与公开 API。自有界面放在独立目录，例如 `defaults/mods/herdr-cn/`。持久派发、权限和恢复由独立 Rust runtime 管理。官方缺少必要扩展点时，才可增加最小宿主接入代码。在 PR 说明缺口、不能用 Mods 实现的原因、变更文件、测试和撤销条件。每次同步复查，官方能力足够后移除补丁。

试合并成功后，[上游差异检查](cn-patches.md)会对完整候选工作区和新的 App 基线运行。检查使用独立临时索引，不改变试合并的暂存内容。查看 `target/upstream/cn-patches.txt`，逐项处理新增改动、超出上限及已可撤销的补丁。检查失败时不生成候选补丁或推进基线。发布前的 `--check-current` 执行相同检查。

### 定时检查与候选补丁

[Upstream compatibility](../.github/workflows/sync.yml) 每天北京时间 11:18（UTC 03:18）或手动运行。只读任务生成一份候选补丁，有变更即在两个原生平台使用同一 CN 提交和补丁试构建。试构建不继承签名凭据、不上传安装包、不写远端。无变化时跳过构建。

下载保留 14 天的 `upstream` 产物。也可在全新的一次性克隆执行 `python3 packaging/upstream.py`。脚本修改该克隆的工作树和暂存区，报告在 `target/upstream/`。不要在日常工作区运行。

| 报告 | 维护操作 |
| --- | --- |
| `cn-base.txt`、`app.txt`、`core.txt` | 核对 CN 起点、上游起止提交、版本标签和改动范围。浅历史无法证明祖先关系时，先核对完整历史，防止上游改写历史后误删定制。 |
| `host.patch`、`review.txt` | 保留完整 App 增量。涉及仓库规则、工作流、发布、已发布 API 基线、子模块等敏感路径时，列出待审文件并暂停。逐项移植官方变化，保留本仓库的安全和发布边界。严禁引入 Core 源码。 |
| `merge.log`、`conflicts.txt` | 核对三方合并结果。有冲突时在维护分支处理并补回归测试。未完成整段审查和适配前，不得推进基线。 |
| `core-schema.diff`、`core-release-schema.diff`、`core-upgrade-schema.diff` | 前两份从已跟踪提交和当前随包版本标签分别对比 HEAD。升级时第三份比较新旧正式版。方法名校验之外，复核参数、返回值、原生终端和会话恢复。 |
| `candidate.patch` | 只有检查通过并且有实际变化时生成。从 `cn-base.txt` 对应提交创建维护分支，执行 `git apply --check candidate.patch` 和 `git apply --index candidate.patch`，复核版本锁、代码与归档摘要。 |

### 合入和发布

1. PR 列出起止提交、全部变更的处理方式、定制迁移、保留补丁及测试证据。只有逐项处理完毕才合入基线。能自动验证的规则写进[脚本](../packaging/upstream.py)和[离线测试](../packaging/test_upstream.py)。
2. 锁定依赖变化运行 `just notices`。声明变化先 `just api-update`，审查差异并通过兼容性验证后再 `just api-bless`。执行 `just test`、双平台 CI 和[验收清单](cn-acceptance.md)，将实际结果写入[验证记录](verification.md)。
3. 发布前在新的干净克隆运行 `python3 packaging/upstream.py --check-current`。有待同步改动或上游无法核实时停止。按[发行凭据和标签](#发行凭据和标签)更新 CN 版本并推送标签。[发布工作流](../.github/workflows/release.yml)在原生构建和签名前重复检查。检查失败时先同步，再从已验收的提交发布新标签，不移动已推送的标签。
