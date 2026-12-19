// Translate application labels only. Content from a terminal, user or reporter is never translated.
const zh = {
  "Team templates": "小队模板", "New template": "新建模板", "Edit template": "编辑模板",
  "Delete template": "删除模板", "Template name": "模板名称", "Save template": "保存模板",
  "Enter a template name.": "请填写模板名称。", "No template yet.": "还没有小队模板。",
  "Join team": "加入小队", "Members": "成员", "Add member": "添加成员", "Remove member": "移除成员",
  "Member ID": "成员标识", "Role": "角色", "Choose role": "选择角色", "Add role": "添加角色",
  "Use a unique member ID (1–64 letters, digits, dots, underscores or hyphens).": "成员标识必须唯一，限 1 到 64 个字母、数字、点、下划线或短横线。",
  "Each member needs a role.": "请为每位成员填写角色。",
  "Developer": "开发者", "Reviewer": "审阅者", "Coordinator": "协调者", "Agent": "智能体",
  "Duties": "职责", "Prompt": "默认提示词", "You are ": "你是",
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

const states = {
  new: ["Created", "已创建"], starting: ["Starting", "启动中"], initializing: ["Initializing", "初始化中"],
  init_failed: ["Initialization failed", "初始化失败"],
  ready: ["Ready", "已就绪"], idle: ["Idle", "空闲"], working: ["Working", "工作中"], running: ["Running", "运行中"],
  done: ["Done", "已完成"], blocked: ["Needs input", "等待输入"], exited: ["Exited", "已退出"], stopped: ["Stopped", "已停止"],
  disconnected: ["Disconnected", "连接断开"], waiting_permission: ["Needs approval", "等待授权"],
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
