# herdr-cn

在同一个原生桌面里打开项目、分屏运行 Claude Code 和 Codex，安排实现与审阅，追踪提问、证据和交付记录。保留 Herdr 的 GPUI 窗口、Ghostty 终端渲染、真实 PTY 和可编辑的 JavaScript mods。默认使用简体中文，可切换英文。只连接本机。

[下载最新版本](https://github.com/junyi-deep/herdr-cn/releases/latest) · [更新记录](CHANGELOG.md) · [构建与发行](docs/cn-release.md) · [验收与限制](docs/verification.md)

![Herdr CN 中文欢迎页](docs/cn/welcome.png)

## 安装

| 系统 | 从 Release 下载 | 使用方式 |
| --- | --- | --- |
| macOS，Apple Silicon | `herdr-cn-版本-macos-arm64.dmg` | 将 Herdr CN.app 拖入有写权限的应用程序目录，推出映像后启动 |
| Windows，x64 | `herdr-cn-版本-windows-amd64.exe` | 运行当前用户安装程序，从开始菜单启动 |

安装前请核对 [签名和 SHA-256](docs/cn-release.md#首次安装前核验)。请查看发布页的系统签名和公证状态。系统可能阻止运行，请遵循本机安全策略。两个 `.tar.gz` 是整包更新归档。

安装文件内含匹配的 Core 和回报程序，第一次打开无需联网安装 Core。可直接用普通终端。使用 Agent 前需单独安装并登录对应 CLI，在设置里确认 Claude Code 和 Codex 的绝对路径。Git worktree 需要可运行的 Git 和已有提交的仓库。模型调用由各自账户授权，可能计费。

Windows 支持原生 `.exe` 和官方 npm 全局入口（`.cmd`、`.ps1`、无扩展名）。清空路径并保存即可重新检测。安装时可以将 `hc` 加入当前用户 PATH，在新开的 PowerShell 运行 `hc ls` 查看同一数据目录的终端。使用应用内更新或已有其他 `hc` 时，参见 [Windows 命令行说明](docs/cn-release.md#windows-命令行)。

## 从一个项目开始

1. 创建工作区并选择本地项目。用命令面板搜索分屏、缩放、查找或键盘快捷键。在终端里照常操作 shell 和 Agent。
2. 打开编队面板，保存一个 Crew 模板。给执行者和审阅者分别填写名称、职责、提示词、Agent 和工作目录。并行修改时可以给成员设置独立 worktree 的绝对路径，首次使用时从 HEAD 创建分离工作树。
3. 新建 Mission，填写目标、上下文和验收条件。为每个任务指定负责人，按需指定审阅者和前置任务，设置并发数。创建计划时会保留一份独立的编队配置。
4. 打开成员终端处理登录、授权或沙箱请求。Agent 使用提示词提供的 `herdr-cn-report` 命令回报进度、提问、提交产物和验证证据。可在动态记录中回复和核对投递状态。审阅者可以要求修改，重新提交后再次审阅。
5. 退出前先暂停不希望继续派发的计划。暂停和取消不会撤销已发生的文件改动，也不会强杀外部进程。重启时先核对已有会话。遇到“结果不确定”，请查看原终端、文件和 Git 提交，再决定如何处置。

任务调度独立于显示面板。应用退出时停止调度，存活的 Agent 可继续把回报写入本地队列。终端已写入、Agent 接收、处理和任务通过验收是不同事件。进程消失后，只有持有可用会话 ID 的支持型 CLI 才能恢复会话。任意外部命令的副作用无法保证只发生一次。

## 配置与更新

- 设置里选择语言和更新方式。网络可选直连或手动 HTTP 代理，地址如 `http://127.0.0.1:7890`。填写账号、密码和可选的可信企业 CA 后，可保存并测试实际归档下载。密码进入系统凭据存储。更新代理仅供应用升级使用。
- 默认数据目录是 `~/.config/herdr-cn`，也可通过 `XDG_CONFIG_HOME` 选择配置根或 `HERDR_CN_HOME` 直接指定。程序、用户扩展和任务数据分开存放。升级前请处理仍在执行或待核对的操作。卸载不会删除任务记录。
- [安装、升级、证书诊断与回退](docs/cn-release.md) · [安全边界与数据位置](docs/security.md) · [消息、审阅和故障恢复](crates/herdr-cn-runtime/README.md)

## 扩展与开发

使用与 Herdr App 0.1.21 兼容的本地 mod 和布局。先审查来源和权限，再用本安装目录中的可执行文件运行 `herdr-app import-mod <目录> [名称]`。macOS 可执行文件位于 `Herdr CN.app/Contents/MacOS/Herdr`，Windows 位于 `%LOCALAPPDATA%\Programs\herdr-cn\herdr-app.exe`。运行 check 会执行扩展代码，重名时请换名，勿覆盖个人副本。

- [用户界面与交互](docs/cn-ui.md) · [架构和扩展契约](docs/architecture.md) · [需求验收清单](docs/cn-acceptance.md)
- [构建工具与命令](docs/cn-release.md#锁定构建) · [贡献指南](CONTRIBUTING.md) · [实际 CLI 验证路径](crates/herdr-cn-runtime/README.md#真实-agent-验收路径)
- 基于 [Herdr App](https://github.com/herdrdev/herdr-app) 和未修改的 [Herdr Core](https://github.com/herdrdev/herdr-core)。本项目独立维护，与上游使用不同的产品版本、配置目录和发布渠道。上游版本锁定见 [upstream.json](upstream.json)。
- [Apache-2.0](LICENSE) · [第三方声明](THIRD-PARTY-NOTICES) · [上游变更记录](docs/upstream-CHANGELOG.md)
