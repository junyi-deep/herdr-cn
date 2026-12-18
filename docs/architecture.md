# 代码导航与生命周期

Herdr CN 的产品版本独立于内置的 App 源码基线和 Core 版本。来源记录在 [upstream.json](../upstream.json)，发行组合由 [打包脚本](../packaging/package.py) 写入组件表和签名清单。保持 Core 二进制不变，复用其 PTY、终端协议、状态探测和布局文档。Runner 仅作为协作业务参考。

| 入口 | 职责 |
| --- | --- |
| [main.rs](../src/main.rs)、[setup.rs](../src/setup.rs)、[core_bin.rs](../src/core_bin.rs) | 定位并核对同目录 Core，按数据目录的摘要选择本机会话和独立端点。错误进入修复窗口，禁止降级到系统安装 |
| [hc.rs](../src/hc.rs)、[window.rs](../src/window.rs) | Core RPC、终端显示与原生布局，重连后替换共享连接。原始 TUI 和用户键入直接走 Herdr 终端 |
| [cn.rs](../src/cn.rs) | 进程共享的 Rust 实例、语言及 Agent 偏好、快照读取、事件版本、操作路由和退出屏障 |
| [herdr-cn-runtime](../crates/herdr-cn-runtime/README.md) | SQLite 事务、文件锁、任务依赖与并发、状态机、持久消息和独立回报程序 |
| [adapter.rs](../src/cn/adapter.rs) | 验证 Git 目录、CLI 和会话归属，根据结构化 Core 状态和消息回报连接、启动、投递或恢复 |
| [内置面板](../defaults/mods/herdr-cn)、[设置](../defaults/frame/settings/pages/cn.js) | 原生 GPUI 视图、用户操作与分页。控件不保管任务状态 |
| [update.rs](../src/update.rs)、[herdr-cn-update](../crates/herdr-cn-update) | 更新流程、请求策略、系统凭据、签名验证、文件替换与健康确认 |

## 生命周期与权限

Windows 的 [hc 启动器](../src/bin/hc.rs) 与宿主共用[数据目录和端点算法](../src/cn_paths.rs)，只转交给同目录固定 Core。创建本地终端时显式传入随包优先的 PATH 和应用数据目录。编队的 [npm 入口解析器](../src/cn/windows_cli.rs) 将选中的全局入口映射到对应包的原生程序或 Node 与脚本路径，启动和恢复直接传递参数数组。核对 Node 终端时同时校验脚本与解释器。

应用进入主窗口前初始化运行时。一个进程最多持有一个调度器，操作系统锁阻止其他进程在相同数据目录并发调度。每次操作有唯一编号，状态、投递意图、审计记录一起提交。外部 Core 操作在事务之外执行，回执再单独入库。SQLite 和终端之间没有分布式事务，因此崩溃留下的投递会进入核对流程。

最小化、换页、关闭面板、改布局、热重载仅改变视图。关闭最后一个窗口是否退出由平台生命周期决定。完全退出时先冻结派发，持久化布局并有界等待工作线程，Core 的终端可能继续存活。应用停机期间助手可写入离线队列。下次启动检查数据库、重建快照、导入去重回报、核对路由和会话，继续可证明安全的工作。主动暂停保持不变。详见 [完整状态转换和恢复矩阵](../crates/herdr-cn-runtime/README.md)。

每次派发有独立路由标签，校验 Core 身份、任务、成员、Agent、目录、终端和会话。终端地址可被复用，手动绑定仅首次允许写标签。无法确认归属时需要人工处理。Claude 使用预分配 UUID，Codex 从回报进程获取有效的 `CODEX_THREAD_ID`。恢复命令不附带旧任务提示。Core 只负责报告终端状态，外部程序不按约定回报时，界面保留待确认、超时或中断状态。用户仍需检查产物与证据。

## 扩展

通过 `import { cn } from "herdr"` 使用独立的产品入口。读取 `cn({op:"snapshot"})` 与 `cn({op:"revision"})`，宿主对状态变更通知视图。按需请求任务或 Feed，用户操作回调提交带 `operation_id` 的请求。契约见 [声明](../api/herdr.d.ts) 和 [内置调用方](../defaults/mods/herdr-cn/main.js)。增加适配器时实现初始参数、会话恢复、程序识别与测试。自定义交互程序使用指定的可执行文件，最后一个参数接收提示，无可验证会话 ID 时拒绝自动恢复。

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
