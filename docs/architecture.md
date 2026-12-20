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

清单首跳在 Windows 上遇到特定吊销状态错误时，[WinHTTP 复核](../crates/herdr-cn-update/src/network/revocation.rs) 只对固定地址执行同路、无凭据、开启吊销检查的 HEAD。复核成功才允许原 curl 参数重试一次。所有发布数据仍由 curl 获取并独立验签。

[本地终端](../src/hc.rs) 与[角色启动](../src/cn/adapter.rs) 通过每次 `terminal.run` 的环境传递无凭据代理变量，包括覆盖旧代理的空值。宿主向 Shell 注册只读回调，扩展 `fetch` 和 Git HTTP(S) 依赖每次读取无凭据策略，保留每跳授权检查。Core 本地 IPC、原始 TCP、WebSocket、远程主机与已运行会话不由此设置改写。

## 扩展接入点

[CN 桥接](../src/mods/cn_bridge.rs) 将原生的视图订阅、实例身份和请求作用域集中在一起。`src/mods.rs` 注册处理函数并沿用官方的普通窗格读取路径。小队标题栏按席位读取投影。设置、问答和角色写入的权限跟随加载实例，原生会话来源在每次查询和提交时重新核对当前项目。改名和删除还须核对弹窗绑定的目标。

[窗口事件](../src/window/team_events.rs) 负责小队导航、重连、终端结束、焦点、刷新与状态发布。临时路由、观察列表、分屏缩放和分隔线尺寸集中在 [WindowState](../src/window/teams.rs)，不写入官方布局。普通终端继续使用原有渲染和分屏机制。

[工作区树](../defaults/mods/sheet-side/workspace-tree.js)、[智能体分组](../defaults/mods/sheet-side/team-agents.js)、[侧栏操作](../defaults/mods/sheet-side/team-actions.js) 在侧栏 Mod 内组合。标签栏的 [临时角色面板](../defaults/mods/sheet-tabs/team-panel.js) 只在进入小队时自动打开，离开后恢复原生工作区面板选择。调整前请阅读[定制边界与撤销条件](cn-patches.md)。

## 工作区、小队和原生终端

[工作区侧栏](../defaults/mods/sheet-side/spaces.js) 按本机工作区标识和项目目录列出小队。终端执行 `cd` 只会改变其当前目录。没有默认目录的工作区可先选择项目目录，此时侧栏按工作区列出小队，进入时再核对保存的项目目录。

- 通过 `tab.new` 打开创建页，选择模板或空白小队并填写队名。创建成功后，[窗口层](../src/window/teams.rs) 复用原标签页。重新打开已展示的小队时按工作区和小队标识聚焦。队名只用于显示。
- 工作区图标固定在行首，小队折叠按钮位于右侧新增操作旁。[删除确认框](../defaults/mods/sheet-side/delete-team.js) 绑定点击时的小队、工作区和项目。确认成功后，宿主在刷新和恢复本地布局时只移除有已提交删除记录的匹配窗格。最后一个窗格原位切回创建页。删除小队不调用关闭终端或工作区的命令，原生终端仍由 Core 管理。
- 每个小队使用一个普通 mod 窗格。二级标签在动态和角色分组间切换。[预览](../defaults/mods/herdr-cn/team-layout.js) 只编辑草稿，创建、调整和加人时显式提交。`team_layout` 单独保存在运行时，将每页表示为成员标识或左右、上下分屏的二叉树。分支可用 `ratio` 指定左侧或上侧的百分比，旧分支缺省按 50% 显示。Mod 和原生投影都在扣除分隔线后按该层比例分配剩余空间。变更仅涉及 CN 小队数据，保持 Herdr 工作区布局格式和现有终端。
- [原生分屏](../src/window/team_layout.rs) 依据 `terminal.show` 所选成员将同页布局投影为窗口内的 `Node` 树，逐席核对作用域、成员、路由、Core 和本机地址。沿用 `render_node`、`frame_pane`、当前布局的标题栏 Mod 和分隔线。只有投影标题栏读取对应的窗格数据。对其他 Mod 和持久布局，小队仍是单个页面，避免被当作普通终端重复恢复。
- 标题栏和右键菜单的目标绑定到窗格、地址及角色归属。切换和放大核对当前显示与实时标签，分屏和关闭还须核对运行时快照。放大期间同页其他终端保持附着，未就绪角色保留位置。实际终端的拖动和键盘调整复用原生尺寸计算，[临时比例](../src/window/team_dividers.rs) 按窗口、页面树和分支区分。切回动态或隐藏标签只切换视图。
- 窗口需要知道用户何时重新应用了相同布局，单靠快照差异无法识别这一动作。内置面板提交 `team_layout` 成功后，宿主通过内部 `TeamLayoutApplied` 通知清除该工作区、项目和小队的临时尺寸。失败或取消时原样保留。上游提供可绑定自定义页的分屏和显式恢复接口后，可移除这一转发及本地比例缓存。
- [宿主视图快照](../src/mods.rs) 提供 `team_views`，右侧栏从活动小队窗格读取项目与小队标识。当前没有小队时不显示其他项目的角色。只有用户明确创建或删除小队、加入角色、重新初始化或发送消息时，界面才提交对应的写入请求。

侧栏的“工作区”和“智能体”共用 [小队导航](../defaults/mods/sheet-side/teams.js)。内置 `agents()` 只列有独立终端窗格的智能体，小队则在一个 mod 窗格切换不同终端。用只读的 `teams` 请求携带 `roles:true` 获取[角色摘要](../crates/herdr-cn-runtime/src/sidebar.rs)，按工作区、项目和运行时修订号缓存。只传递导航和显示字段，不向侧栏复制提示词、审批正文和 CLI 会话密钥。两个 mod 的相对导入受各自目录限制，头像渲染文件由一致性测试核对。

`run("tab.new")` 不向 mod 返回所开窗格，无法从侧栏可靠地把后续操作绑定到首次打开的小队。宿主从内置小队的 `props` 取出一次性 `team_target`，在当前操作中核对目标窗格、团队归属、成员路由、终端和 Core 身份，再聚焦该角色或动态。目标不会进入布局。若上游提供可定位到新窗格且可验证路由的原子导航能力，可移除这段窗口接入。验收覆盖首次打开、复用、同名标签和失效路由。

[来源选择](../defaults/mods/herdr-cn/session-sources.js) 按需调用[本机只读索引](../crates/herdr-cn-runtime/src/native.rs)。创建和加人提交一次性来源，继续会话时在数据库中保留唯一归属，并在启动前复核项目、Core 和 CLI 活动记录。分支只将新 ID 作为可恢复目标。外部结果未知时保留待核对状态。

[小队窗格](../src/window/team_panes.rs) 沿用原生分屏命令和终端视图，团队内的分组与页名由运行时存储。额外命令行只带位置和 Core 归属标签。下线保留位置，关闭隐藏位置，移除成员收拢分屏。宿主只对已展示且确认退出的路由尝试一次命令行接替。失联、身份不符和超时均不能据此杀进程。上游支持带路由校验的嵌套窗格和分组生命周期后，可移除窗口层接入并复用对应接口。

[小队状态显示](../src/mods/team_attention.rs) 复用原生 `Model::status` 对完成轮次和已读轮次的判断。公开的 `agents()` 会遗漏没有独立窗格的角色，`terminals()` 只提供原始上报。因此窗口发布模型时，按当前 Core 和本机终端建立一份只读状态表。内置 `cn` 读取列表和会话快照时核对小队、成员、智能体、路由及地址，只为 `idle` 和 `done` 补充 `display_status`。角色缓存同时监听该表与运行时修订。控制动作继续使用原始 `status`，数据库与消息回执不写入展示状态。

小队同页分屏保留全部原生终端视图。只有前台选中的角色计入已查看范围，动态不包含角色终端。普通分屏和独立命令行仍沿用原生规则。上游若开放按路由读取无独立窗格的原生状态和选择已读范围的接口，即可移除此处的宿主接入。回归覆盖同页分屏、仅已读变化、重启和过期路由。

原生角色窗格的关闭命令在宿主中拦截，公开的 Mod 接口无法接管这一入口。`team_panes.rs` 只在原有路由检查后请求与角色卡相同的无边框、自适应高度确认框。绘制、提示和二次校验在内置 Mod 中完成。若上游允许将原生关闭请求转交给小队 Mod，可移除此处的弹窗参数。回归时应从原生窗格和角色卡分别打开、取消并核对终端绑定。

## 生命周期与权限

Windows 的 [hc 启动器](../src/bin/hc.rs) 与宿主共用[数据目录和端点算法](../src/cn_paths.rs)，只转交给同目录固定 Core。创建本地终端时显式传入随包优先的 PATH 和应用数据目录。编队的 [npm 入口解析器](../src/cn/windows_cli.rs) 将选中的全局入口映射到对应包的原生程序或 Node 与脚本路径，启动和恢复直接传递参数数组。核对 Node 终端时同时校验脚本与解释器。

桌面程序通过 `Runtime::start_teams` 启动独立工作线程，同一数据目录由操作系统文件锁保护。[小队运行时](../crates/herdr-cn-runtime/src/teams.rs) 复用现有 SQLite 表，非空 `space` 区分工作区小队与旧记录。桌面入口拒绝旧任务命令，跳过旧依赖图的调度、投递与恢复。旧数据库和模板保留，兼容测试单独使用 `Runtime::start`。

创建小队会复制模板快照。每位角色有独立的归属标识和初始化记录，启动时只打开交互式 Claude Code 或 Codex CLI，不发送工作指令。新的角色也单独初始化。明确启动失败或确认进程退出后，用户可以仅为该角色创建新会话。旧路由随之失效，既有输入不会复制到新会话。

动态中的消息按收件人分别落库。运行时投递时附上角色信息、成员列表和回报方式。新小队默认协作授权，缺少权限的旧记录继承 CLI 行为。每个角色有自己的权限和稳定成员标识。修改资料保留原会话，更改权限经确认后创建新路由，原有 Core 终端继续运行。完全授权在每次启动操作前单独确认。

协作授权和完全授权通过会话参数注册同目录的 `herdr-cn-report --mcp`。每个角色有独立的 [stdio 服务](../crates/herdr-cn-runtime/src/mcp.rs)，只提供 `send_message` 和 `ask_user`。身份和本地队列由宿主绑定。运行时在导入时复核消息、小队、权限、当前角色路由和收件人。[小队问答](../crates/herdr-cn-runtime/src/questions.rs)通过 SQLite 事务确保只有首个有效回答入队。

CLI 原生交互由[钩子](../crates/herdr-cn-runtime/src/hooks.rs)处理。它通过[当前运行时的本机连接](../crates/herdr-cn-runtime/src/bridge.rs)提交临时请求。只有内置小队面板能读取并回答这些请求。请求随等待连接消失，决策不写入操作表。运行时不抓取终端文字，不模拟按键。未覆盖的交互仍由原终端处理。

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
