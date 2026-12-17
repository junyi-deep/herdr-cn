# herdr-cn

如果仓库根存在 `.codegraph/`，定位代码先用 `codegraph_explore` 或 `codegraph explore`。否则不使用或创建索引。

所有图标按钮（包括带文字、菜单、折叠箭头、弹窗和动态生成的按钮）都要保留可访问名称，悬停和键盘聚焦时及时显示不会被裁切的说明气泡。触屏可直接操作。不能只依赖 title 或 aria-label。

## 维护边界

- 先读 [架构说明](docs/architecture.md)、[运行时状态机](crates/herdr-cn-runtime/README.md) 和 [发布手册](docs/cn-release.md)。变更同步更新 [验收清单](docs/cn-acceptance.md) 与真实验证记录。
- 终端保持原生。内置 mod 负责展示，Rust runtime 独立于窗口和 VM。不要在 render、退出回调或 JS 定时器中实现持久派发。
- 不自动重放外部结果未知的操作。所有回报、回答、审阅和恢复都要校验成员与路由。保留故障测试。
- 发布目标只含 macOS Apple Silicon 和 Windows x64。只使用同目录的固定 Core，拒绝回退到其他安装。测试用单独的 HERDR_CN_HOME 和 Core 会话，不能影响实际工作区。
- 保持 Herdr API 和布局格式。修改声明后 `just api-update`，检查差异和兼容性，通过后 `just api-bless`。锁定依赖变化时 `just notices`。
- 使用 `just test` 做常规验证。切勿把凭据、真实任务数据、个人路径、未脱敏的截图或运行日志放入版本库。
