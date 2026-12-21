// Translate application labels only. Content from a terminal, user or reporter is never translated.
const zh = {
  "Team templates": "小队模板", "New template": "新建模板", "Edit template": "编辑模板",
  "Delete template": "删除模板", "Template name": "模板名称", "Save template": "保存模板",
  "Enter a template name.": "请填写模板名称。", "No template yet.": "还没有小队模板。",
  "Join team": "加入小队", "Members": "成员", "Add member": "添加成员", "Remove member": "移除成员",
  "Team permissions": "小队权限", "Inherit from agent": "继承智能体", "Collaboration": "协作授权", "Full access": "完全授权",
  "Use each CLI’s own permission settings.": "沿用各智能体 CLI 的权限设置。",
  "Preapprove only this team’s MCP messaging tools. Each CLI still controls files, commands and folder trust.": "仅自动允许队内消息与回复。文件、命令和目录信任沿用各 CLI 设置。",
  "New roles may run commands without approval. Codex also runs outside its sandbox. Organization policies still apply.": "新启动的角色可能无需审批即可执行命令，Codex 还会在沙盒外运行。仍受组织策略限制。",
  "New roles use this default. Retries keep the role’s permissions.": "新增角色使用此权限，重试沿用角色当前权限。",
  "Create team": "创建小队", "Save as template": "另存为模板", "Edit role": "编辑角色", "Display name": "显示名称",
  "The @mention ID stays the same.": "修改名称不影响 @成员标识。",
  "Use at most 64 characters for the display name.": "显示名称不能超过 64 个字符。",
  "Add a role before saving a template.": "请先添加角色，再另存为模板。",
  "Role changed. Reopen the editor.": "角色已变更，请重新打开编辑器。",
  "Wait for the role to become idle before changing permissions.": "请等待角色空闲后再修改权限。",
  "Start new session": "确认开启新会话",
  "Resume original Claude sessions": "继续原 Claude 会话",
  "Claude Code will restart with the same conversation ID. Save any unsent input first.": "Claude Code 会重启并沿用原会话 ID。请先保存未发送的输入。",
  "Save without starting": "仅保存权限，不启动角色",
  "Save full access": "保存完全授权",
  "Save permissions": "保存权限",
  "Grant full access and resume": "完全授权并继续原会话",
  "Resume original session": "继续原会话",
  "Verified idle, start session": "已核对空闲，开启新会话",
  "Verified idle, grant full access": "已核对空闲，授予完全权限",
  "Core has no activity information. Check the terminal first. Continue only if the role is idle.": "Core 未上报忙闲状态。请先查看角色终端，确认空闲后再继续。",
  "Grant full access and start a new session": "完全授权并开启新会话",
  "Changes apply to a new session. The previous terminal and history stay available, but the old session leaves the team.": "新权限将在新会话生效。原终端和历史记录保留，原会话不再参与小队协作。",
  "↑ ↓ to choose · Enter to insert": "↑ ↓ 选择 · Enter 插入",
  "Grant full access and create": "确认完全授权并创建", "Grant full access and add": "确认完全授权并加入",
  "Grant full access and restart": "确认完全授权并重新初始化",
  "Details changed. Review permissions again.": "设置已变更，请重新确认权限。",
  "Mixed": "分别设置", "Apply to all roles": "应用到全部角色", "Grant full access to all": "全部授予完全权限",
  "Verified idle": "已核对空闲", "New sessions": "将新建会话", "Check these terminals are idle first.": "请先确认以下终端空闲。",
  "Sets the default for new roles and replaces individual overrides.": "同时更新小队默认权限和所有角色的权限。",
  "Previous terminals keep their permissions and history outside the team.": "旧终端退出小队，仍保留原权限和历史记录。",
  "Member ID": "成员标识", "Role": "角色", "Choose role": "选择角色", "Add role": "添加角色",
  "Use a unique member ID (1–64 letters, digits, dots, underscores or hyphens).": "成员标识必须唯一，限 1 到 64 个字母、数字、点、下划线或短横线。",
  "Each member needs a role.": "请为每位成员填写角色。",
  "Developer": "开发者", "Reviewer": "审阅者", "Coordinator": "协调者", "Agent": "智能体",
  "Prompt": "默认提示词",
  "Advanced settings": "高级配置", "Overrides": "已覆盖", "Expand": "展开", "Collapse": "收起",
  "Working directory": "工作目录", "Use the project folder": "留空使用项目目录",
  "Choose worktree": "选择工作树", "Git worktree (optional)": "独立 Git 工作树（可选）",
  "Search workspaces": "搜索已打开的工作区", "Filter folders": "搜索目录", "Loading…": "正在读取…",
  "Choose a working directory first.": "请先选择工作目录。",
  "Cannot list worktrees.": "无法读取此目录的 Git 工作树。", "No matching folders": "未找到匹配的目录",
  "CLI executable": "CLI 可执行文件", "CLI arguments": "启动参数", "No extra arguments": "无额外参数",
  "One argument per line. Never enter credentials.": "每行一个参数。请勿输入凭据。",
  "Choose folder": "选择目录", "Choose file": "选择文件", "Project folder": "项目目录", "Project": "项目",

  "Create": "创建", "Edit": "编辑", "Save": "保存", "Back": "返回", "Duplicate": "复制", "Delete": "删除",
  "Close": "关闭", "Hide panel": "收起协作面板", "Dismiss": "知道了", "Refresh": "刷新", "Copy": "复制", "Copied": "已复制",
  "Cancel": "取消", "Retry": "重试", "Reconnect": "重连", "Open terminal": "定位终端", "Terminal": "终端",
  "Backup": "备份", "Database backup": "数据库备份", "Details": "详情", "Hide": "收起", "Settings": "设置",
  "Agents and language": "智能体与语言", "Agent settings": "智能体设置", "Check agent configuration": "检查智能体配置",
  "Runtime unavailable. Retry or check the database and Core diagnostics.": "运行时不可用。请重试或查看数据库及 Core 诊断。",

  "Feed": "动态", "All activity": "全部动态", "Copy session ID": "复制会话标识", "Session": "会话",
  "Check the @member name.": "请核对 @成员标识，未发送。", "Message everyone or @mention a member…": "向所有人发送消息，输入 @ 指定成员…",
  "Everyone": "全体成员", "Send": "发送", "Message": "消息正文", "Enter a message.": "请填写消息内容。",
  "Reply": "回复", "Answer": "回答", "Write a reply": "填写答复", "New message": "发送消息", "Recipient": "接收人",
  "Earlier": "更早", "Later": "更新", "No matches": "无匹配结果", "Done": "完成",
};

const rolePrompts = {
  Coordinator: [
    "Coordinate the team. Clarify the goal, agree on responsibilities and dependencies, then summarize progress and blockers.",
    "你是协调者。明确目标，与成员确认分工和依赖，汇总进展和阻塞问题。",
  ],
  Developer: [
    "Develop the requested changes. Check the existing code first, implement the changes, then report what you tested and any remaining risks.",
    "你是开发者。先了解现有代码，再按需求实现并测试，说明改动、验证结果和剩余风险。",
  ],
  Reviewer: [
    "Review the changes for correctness, regressions and missing tests. Report findings by severity, with locations and suggested fixes.",
    "你是审阅者。检查改动是否正确、有无回归和测试遗漏，按严重程度列出问题、位置和修复建议。",
  ],
};
export const presetRoles = Object.keys(rolePrompts);
export function rolePrompt(t,name) {
  const key = presetRoles.find(k => name === k || name === zh[k]);
  return key ? rolePrompts[key][t.en ? 0 : 1] : "";
}

const states = {
  offline:["Offline","离线"],stopping:["Stopping","下线中"],closing:["Closing","关闭中"],
  new: ["Created", "已创建"], starting: ["Starting", "启动中"], initializing: ["Initializing", "初始化中"],
  init_failed: ["Initialization failed", "初始化失败"],
  ready: ["Ready", "已就绪"], idle: ["Idle", "空闲"], working: ["Working", "工作中"], running: ["Running", "运行中"],
  done: ["Done", "已完成"], blocked: ["Needs input", "等待输入"], exited: ["Exited", "已退出"], stopped: ["Stopped", "已停止"],
  disconnected: ["Disconnected", "连接断开"], waiting_permission: ["Needs approval", "等待授权"],
  auth: ["Sign-in required", "需要登录"],
  unreported: ["Activity unknown", "忙闲未知"],
  waiting_auth: ["Sign in required", "等待登录"],
  waiting_startup: ["Connecting team tools", "等待小队工具连接"],
  waiting_input: ["Waiting for input", "等待输入"], permission: ["Needs approval", "等待授权"],
  recovering: ["Recovering", "恢复中"], interrupted: ["Interrupted", "已中断"], failed: ["Failed", "失败"],
  error: ["Error", "异常"], event: ["Event", "事件"], user: ["You", "你"], system: ["System", "系统"],
  pending: ["Pending", "待投递"], delivering: ["Sending", "投递中"], written: ["Written to terminal", "已写入终端"],
  received: ["Received", "已接收"], processed: ["Delivered", "已投递"], uncertain: ["Uncertain", "结果不确定"],
  open: ["Open", "待回答"], answered: ["Answered", "已回答"], recorded: ["Recorded", "已记录"], cancelled: ["Cancelled", "已取消"],
  question: ["Question", "提问"], answer: ["Answer", "回答"], message: ["Message", "消息"],
};

export const language = locale => ({
  l: key => locale === "en" || !Object.hasOwn(zh, key) ? key : zh[key],
  state: key => Object.hasOwn(states, key) ? states[key][locale === "en" ? 0 : 1] : String(key ?? ""),
});
