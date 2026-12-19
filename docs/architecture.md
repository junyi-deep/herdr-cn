# 代码导航与生命周期

Herdr CN 的产品版本独立于内置的 App 源码基线和 Core 版本。来源记录在 [upstream.json](../upstream.json)，发行组合由 [打包脚本](../packaging/package.py) 写入组件表和签名清单。保持 Core 二进制不变，复用其 PTY、终端协议、状态探测和布局文档。Runner 仅作为协作业务参考。

| 入口 | 职责 |
| --- | --- |
| [main.rs](../src/main.rs)、[setup.rs](../src/setup.rs)、[core_bin.rs](../src/core_bin.rs) | 定位并核对同目录 Core，按数据目录的摘要选择本机会话和独立端点。错误进入修复窗口，禁止降级到系统安装 |
| [hc.rs](../src/hc.rs)、[window.rs](../src/window.rs) | Core RPC、终端显示与原生布局，重连后替换共享连接。原始 TUI 和用户键入直接走 Herdr 终端 |
| [cn.rs](../src/cn.rs) | 进程共享的 Rust 实例、语言及 Agent 偏好、快照读取、事件版本、操作路由和退出屏障 |
| [herdr-cn-runtime](../crates/herdr-cn-runtime/README.md) | SQLite 事务、文件锁、角色初始化、路由核对、持久消息和独立回报程序 |
| [adapter.rs](../src/cn/adapter.rs) | 验证 Git 目录、CLI 和会话归属，按结构化 Core 状态核对启动、投递和重新接入 |
| [内置面板](../defaults/mods/herdr-cn)、[设置](../defaults/frame/settings/pages/cn.js) | 原生 GPUI 创建页、动态、角色列表与模板编辑器。控件只保留当前视图状态 |
| [update.rs](../src/update.rs)、[herdr-cn-update](../crates/herdr-cn-update) | 更新流程、请求策略、系统凭据、签名验证、文件替换与健康确认 |

Windows 安装器把 [安装前检查程序](../src/bin/herdr-cn-setup.rs) 解压到临时目录，按可执行文件的完整路径识别被占用的安装。用户确认后先向匹配的桌面窗口发送关闭请求，再核对数据目录、服务 PID、所在安装和 Core 版本。无法证明归属时只等待，超时交由用户处理。安装器不会替换应用内更新的签名校验和恢复流程。

[应用网络策略](../crates/herdr-cn-update/src/network.rs) 在每次请求或本机启动时解析已有的 `update-network.json`。[系统模式](../crates/herdr-cn-update/src/network/system.rs) 读取当前 Windows 用户分协议的静态代理。更新和可选反馈用系统 curl，只有这些受控请求会按需从凭据库读取手动代理密码，经标准输入发送。仅设置页面可调用代理配置接口。更新清单与归档分别执行 HTTPS 下载、签名与摘要验证，重定向继续使用同一请求的策略。

[本地终端](../src/hc.rs) 与[角色启动](../src/cn/adapter.rs) 通过每次 `terminal.run` 的环境传递无凭据代理变量，包括覆盖旧代理的空值。宿主向 Shell 注册只读回调，扩展 `fetch` 和 Git HTTP(S) 依赖每次读取无凭据策略，保留每跳授权检查。Core 本地 IPC、原始 TCP、WebSocket、远程主机与已运行会话不由此设置改写。

## 工作区、小队和原生终端

[工作区侧栏](../defaults/mods/sheet-side/spaces.js) 按本机工作区标识和项目目录列出小队。终端执行 `cd` 只会改变其当前目录。没有默认目录的工作区可先选择项目目录，此时侧栏按工作区列出小队，进入时再核对保存的项目目录。

- 通过 `tab.new` 打开创建页，选择模板或空白小队并填写队名。创建成功后，[窗口层](../src/window/teams.rs) 复用原标签页。重新打开已展示的小队时按工作区和小队标识聚焦。队名只用于显示。
- 每个小队使用一个普通 mod 窗格。二级标签在动态和各角色的原生终端间切换。`terminal.show` 先检查作用域、成员、当前路由、Core 身份与本机终端地址，再显示对应终端。切回动态、隐藏角色标签或关闭小队页只切换视图。角色终端归运行时管理，其他项目的普通终端继续使用原有逻辑。
- [宿主视图快照](../src/mods.rs) 提供 `team_views`，右侧栏从活动小队窗格读取项目与小队标识。当前没有小队时不显示其他项目的角色。只有用户明确创建小队、加入角色、重新初始化或发送消息时，界面才提交对应的写入请求。

## 生命周期与权限

Windows 的 [hc 启动器](../src/bin/hc.rs) 与宿主共用[数据目录和端点算法](../src/cn_paths.rs)，只转交给同目录固定 Core。创建本地终端时显式传入随包优先的 PATH 和应用数据目录。编队的 [npm 入口解析器](../src/cn/windows_cli.rs) 将选中的全局入口映射到对应包的原生程序或 Node 与脚本路径，启动和恢复直接传递参数数组。核对 Node 终端时同时校验脚本与解释器。

桌面程序通过 `Runtime::start_teams` 启动独立工作线程，同一数据目录由操作系统文件锁保护。[小队运行时](../crates/herdr-cn-runtime/src/teams.rs) 复用现有 SQLite 表，非空 `space` 区分工作区小队与旧记录。桌面入口拒绝旧任务命令，跳过旧依赖图的调度、投递与恢复。旧数据库和模板保留，兼容测试单独使用 `Runtime::start`。

创建小队会复制模板快照。每位角色有独立的归属标识和初始化记录，启动时只打开交互式 Claude Code 或 Codex CLI，不发送工作指令。新的角色也单独初始化。明确启动失败或确认进程退出后，用户可以仅为该角色创建新会话。旧路由随之失效，既有输入不会复制到新会话。

动态中的消息按收件人分别落库。运行时投递时附上角色信息、成员列表和回报命令。原生终端的输入输出直接走 Herdr，动态只展示显式回报、用户消息及相关事件。角色可通过同目录的 `herdr-cn-report` 向成员或用户发送消息，并可向用户提问。回报在本地排队，导入时核对成员、会话与当前路由。

每次操作有唯一编号，投递意图先落库，调用 Core 后再记录结果。退出时冻结新操作并有界等待工作线程。Core 终端可能继续存活。重启后先核对原会话，结果未知的启动和投递不会自动重放。详见[持久化、回报与恢复规则](../crates/herdr-cn-runtime/README.md)。

## 扩展

通过 `import { cn } from "herdr"` 使用独立产品入口。读取 `revision`、`templates`、`teams` 和分页的 `team_snapshot`，由宿主在版本变化时通知视图。用户操作回调提交带 `operation_id` 的请求。契约见[声明](../api/herdr.d.ts)和[内置调用方](../defaults/mods/herdr-cn/main.js)。增加适配器时需覆盖无输入启动、程序识别、路由校验、消息投递与进程退出测试。

从可信本地目录导入 mod 前，先运行 `herdr-app check <目录>` 检查代码。随后运行 `herdr-app import-mod <目录> [名称]`。导入器检查入口、名称、可选元数据、依赖、深度和特殊文件，在用户 mods 目录外暂存，完成后整体移入。安装命令本身不保证脚本能正常执行。已有扩展无需新增字段，可在 `mod.json` 里声明下列可选条件。

```json
{
  "herdr_cn": {
    "api": "0.1.21",
    "platforms": ["macos-arm64", "windows-amd64"],
    "requires": ["git"]
  }
}
```

升级时宿主保留个人文件，修改过的内置 mod 先另存副本。布局可放在数据目录的 `layouts` 下，保留个人名称。已有上游接口参考 [mods](mods.md)、[命令](commands.md) 和 [标签](labels.md)。上游远程主机、WSL 和单独升级 Core 的入口不适用于本产品。
