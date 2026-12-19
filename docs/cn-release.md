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

更新网络提供互斥的连接方式。选择“不使用代理”会直接连接。手动 HTTP 代理地址如 `http://127.0.0.1:7890`，用户名、密码单独填写。切换到其他模式时保留上次保存的手动地址和凭据，但不会使用它们。点击“保存并测试”会验证真实签名清单，跟随 HTTPS 重定向，下载当前平台的完整更新归档并校验 SHA-256。测试会消耗与升级文件大小相当的流量，结束后删除测试文件，不安装。

Windows 的“使用系统代理”在每次下载清单和归档前读取当前用户的静态设置。优先采用 HTTPS 目标对应的代理，其次使用通用 HTTP 代理。没有适用的静态代理时直连。仅配置 PAC 或 WPAD 时也会直连。无法读取系统配置或选中的代理协议不受支持时会报错。不会执行自动配置脚本、自动登录或取用其他程序的密码。

系统绕过列表按 curl 的主机和域后缀规则处理，包括 IPv4、普通域名、`*.example.org` 和全局 `*`，重定向时同样适用。域后缀包括根域和子域，与 Windows 的精确主机匹配有差异。`<local>`、端口、IPv6 绕过项和复杂通配符不转换。需依赖这些规则时请先确认网络策略。

- 所有更新下载统一走系统 curl，忽略用户 curl 配置、代理环境变量、NO_PROXY 和环境 CA 覆盖。直连禁用代理，手动模式指定代理并清空绕过列表，重定向只允许 HTTPS。此策略不改变终端和 Agent 的环境。
- 配置保存在数据目录的 `update-network.json`。密码只存 macOS 钥匙串或 Windows 凭据管理器，按代理地址、用户名和随机引用绑定，通过匿名管道传给 curl。地址和用户名未变时留空密码会保留旧凭据。账户更换或点击清除将撤销旧关联。请只使用可信代理，HTTP 代理的认证链路本身没有 TLS。
- 固定使用操作系统 curl 的正常证书和主机名验证，保留吊销检查。旧设置中的 CA 文件和校验开关字段将被忽略，再次保存时移除。应用不导入证书。

| 提示 | 处置 |
|---|---|
| 代理不可达或 DNS 失败 | 检查本机监听端口、代理主机解析、防火墙和网络 |
| 407 | 确认用户名和密码，重新保存凭据。当前使用 HTTP 代理基本认证 |
| 连接超时或下载中断 | 检查代理和带宽，重试会重新下载，未完成文件不能进入交换阶段 |
| HTTPS 不受信任或证书链错误 | 确认主机名、系统时间、系统可信根和中间证书，联系企业管理员核对系统信任配置 |
| `CRYPT_E_NO_REVOCATION_CHECK (0x80092012)` | 检查证书的 CRL、OCSP 地址和 Windows 系统对吊销服务的访问权限。应用不会通过禁用吊销检查重试 |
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

每周或手动运行 Upstream compatibility，在两个无发布凭据的临时 checkout 比较 `upstream.json` 与上游实际 HEAD。下载 `upstream-*` 工作流产物查看 diff、Core OpenRPC 变化和冲突。脚本检查所需 RPC 方法，尝试三方应用 App 代码差异，并在合并成功后运行原生构建与兼容性检查。Core 仅做契约检查，二进制保持锁定，待人工审核后同步。

在一次性干净克隆运行 `python3 packaging/upstream.py` 可重现。脚本会修改该克隆的暂存区，不向远程写入。检查冲突、协议生成号、Core 组件归属和版本、默认布局、中文文案、按键及社区 API 后，更新锁定提交和 `packaging/targets.json`，在维护分支走常规 CI。不要直接将试合并产物发布。
