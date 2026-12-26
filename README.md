# herdr-cn

在本地工作区中分屏运行 Claude Code 和 Codex CLI。把不同角色组成小队，在“动态”里一起交流，或切到任一角色的原生终端直接操作。保留 Herdr 的 GPUI 窗口、Ghostty 终端渲染、真实 PTY 和可编辑的 JavaScript mods。默认使用简体中文，可切换英文。只连接本机。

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

1. 新建工作区并选择本地项目目录。工作区名称旁的加号打开普通终端，双人图标打开“创建智能小队”标签页。
2. 搜索并选择小队模板，输入队伍名称后按回车。首次使用可选择“空白小队”，也可在侧栏底部的“小队模板”中保存常用角色组合。
3. 小队创建后，每个角色会独立启动 CLI 并等待输入。在右侧“角色会话”点加号即可加入新角色。若某个角色初始化失败，修正原因后只需对它点“重新初始化”。
4. 在“动态”中发送消息给全员，或输入 `@成员标识` 指定收件人。切到角色标签页可直接操作 CLI，处理登录或权限请求。

关闭小队标签页会保留运行中的角色会话。在左侧工作区下点击队名即可重新打开。消息投递结果不确定时，先检查相应终端，再决定是否另发。详见[小队和会话操作说明](docs/cn-ui.md)。

按 **Ctrl+Shift+P** 可[搜索工作区、小队、角色和会话](docs/cn-ui.md#增强搜索)。例如输入项目名和角色名，用方向键选择同名结果，按回车直接跳转。

**给 Claude Code 粘贴截图**　将截图复制到剪贴板，点进本机 Claude Code 的普通分屏或角色终端。Windows 按 **Ctrl+V**、**Shift+Insert** 或 **Ctrl+Shift+V**，macOS 按 **⌘V** 或 **Ctrl+V**。等输入框出现 `[Image #1]` 后可继续粘贴或输入文字，按回车才发送。图片处理期间切换分屏或按回车会取消待贴图片。详见[图片副本说明](docs/security.md#剪贴板图片)。

## 配置与更新

- “设置 → 更新 → 应用网络设置”可选直连、手动 HTTP 或 Windows 系统代理。更新用系统 TLS 后端验证证书链和主机名，吊销检查遵循客户端默认策略，并验证更新签名和 SHA-256。新开的本地终端和小队 CLI 只继承无凭据代理变量。详见[更新与代理](docs/cn-release.md#更新与代理)。
- 默认数据目录是 `~/.config/herdr-cn`，也可通过 `XDG_CONFIG_HOME` 选择配置根或 `HERDR_CN_HOME` 直接指定。程序、用户扩展和小队数据分开存放。升级前请处理仍在执行或待核对的操作。卸载会保留本地数据。
- [安装、升级、证书诊断与回退](docs/cn-release.md) · [安全边界与数据位置](docs/security.md) · [角色通信和故障恢复](crates/herdr-cn-runtime/README.md)

有问题或建议？可以直接[新建 Issue](https://github.com/junyi-deep/herdr-cn/issues/new)，自由描述，无需填写固定表格。请先移除敏感信息。

## 扩展与开发

使用与 Herdr App 0.1.21 兼容的本地 mod 和布局。先审查来源和权限，再用本安装目录中的可执行文件运行 `herdr-app import-mod <目录> [名称]`。macOS 可执行文件位于 `Herdr CN.app/Contents/MacOS/Herdr`，Windows 位于 `%LOCALAPPDATA%\Programs\herdr-cn\herdr-app.exe`。运行 check 会执行扩展代码，重名时请换名，勿覆盖个人副本。

- [用户界面与交互](docs/cn-ui.md) · [架构和扩展契约](docs/architecture.md) · [需求验收清单](docs/cn-acceptance.md)
- [构建工具与命令](docs/cn-release.md#锁定构建) · [贡献指南](CONTRIBUTING.md) · [实际 CLI 验证路径](crates/herdr-cn-runtime/README.md#真实-agent-验收路径)
- 基于 [Herdr App](https://github.com/herdrdev/herdr-app) 和未修改的 [Herdr Core](https://github.com/herdrdev/herdr-core)。本项目独立维护，与上游使用不同的产品版本、配置目录和发布渠道。详见[版本锁定](upstream.json)和[上游同步规则](docs/cn-release.md#同步上游)。
- [Apache-2.0](LICENSE) · [第三方声明](THIRD-PARTY-NOTICES) · [上游变更记录](docs/upstream-CHANGELOG.md)
