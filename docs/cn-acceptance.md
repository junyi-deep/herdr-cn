# herdr-cn 验收索引

每次验收记录 tag、提交、系统版本、CLI 版本、通过项和失败日志。测试用独立配置目录，保留真实安装，禁用自动提交权限。未取得目标系统上的运行结果时保留未验证标识。

| 需求章节 | 实现位置 | 验收操作与通过条件 |
|---|---|---|
| 1、2、4 宿主与边界 | src/main.rs、cn、hc、mods、vendor/ghostty | 原生 GPUI 与 PTY，Core 握手与前端模块不共享调度所有权，无需浏览器 |
| 3、7 生命周期 | herdr-cn-runtime、src/window.rs | 切页、最小化、销毁面板、热重载和多窗口仍由一个调度器推进。正常退出、强杀、重复启动、Core 重启后核对所有权和日志，手动暂停保持 |
| 5 会话 | src/cn、programs、terminal、layout、model | 多项目同时开启 Claude 与 Codex，分屏缩放、滚动、搜索、聚焦、复制粘贴、中文输入和宽字符，重启核对布局与终端地址 |
| 6.1 模板 | defaults/mods/herdr-cn、herdr-cn-runtime | 创建混合编队、编辑复制、删除、独立 worktree、项目目录、职责和提示词。运行中的编队不受模板编辑影响 |
| 6.2 任务 | herdr-cn-runtime | 两个并行任务和一个依赖项，验证并发上限、交接、产物及复审退回。缺少证据不能完成。暂停、超时、跳过、取消、重试、转派均保留原因 |
| 6.3、7.3 消息 | report、spool、数据库、Feed | 定向、广播、提问，离线回答后重启导入。意图入库后断电、写入后未确认、重复回报、重试耗尽均核对记录，不自动重放不确定的修改 |
| 7.1、7.2、7.4、7.5 数据与恢复 | herdr-cn-runtime、src/cn | 迁移前备份、损坏或只读诊断、拒绝新 schema，恢复存活的受管终端。按 session 恢复不重复发原任务。丢失目录、无 CLI、失联、权限阻塞显式处置 |
| 8 语言与布局 | defaults、src/setup.rs、macos、mods、herdr-shell | 切换中英文、明暗主题，动态按钮悬停和键盘提示不遮挡。个人 mod 重名、版本或平台不符和导入失败有诊断，升级后保留副本 |
| 9 安装 | packaging、src/core_bin.rs | 两个目标在未装 Core 的环境断网首启，检查 App、Core、ConPTY、report、声明齐全。删改随包 Core 只给修复诊断。并存上游会话不受影响 |
| 10 更新 | herdr-cn-update、src/update.rs | 直连、代理、认证、企业 CA、吊销错误、超时和 GitHub 重定向，测试断点、篡改、文件锁与替换失败，重启核对个人数据、任务和 schema |
| 11 发布 | .github/workflows、packaging | 两平台锁定构建与测试，安装包及归档自检，签名清单指向 tag，先资产后清单，失败不发布。上游变更审查和兼容检查 |
| 12 真实验收 | 测试、发布工作流、手工清单 | 大量 Feed 分页、多终端持续输出、长时 CPU 和内存、清理与历史审计，真机交互记录与自动化分列 |
| 13、14 交付 | README、docs、许可证、GitHub Releases | 发布记录可追溯，列示外部凭据、签名和未验证项 |
