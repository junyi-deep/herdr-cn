use crate::transport::{Member, Permission};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::SystemTime,
};

pub fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

pub fn required<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    let s = field(v, key).trim();
    ensure!(!s.is_empty(), "请填写 / Missing {key}");
    Ok(s)
}

fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.chars().count())
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

// Only symbolic preset IDs and short text are persisted. No paths or URLs.
fn valid_avatar(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if let Some(slug) = value.strip_prefix("preset:") {
        return (1..=32).contains(&slug.len())
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    }
    let Some(text) = value.strip_prefix("text:") else {
        return false;
    };
    // Allow emoji joiners and variation selectors, but not on their own.
    text.chars().count() <= 8
        && text
            .chars()
            .any(|c| !matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe0e}' | '\u{fe0f}'))
        && !text.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '/' | '\\' | ':' | '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
                    | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Crew {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub members: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_names: Vec<String>,
}

impl Crew {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_id(&self.id) && !self.name.trim().is_empty(),
            "请检查编队名称和标识 / Check crew name and ID"
        );
        ensure!(
            (1..=64).contains(&self.members.len()),
            "编队成员数量 / Crew size 1–64"
        );
        crate::team_layout::validate_template(self)?;
        let mut ids = HashSet::new();
        for m in &self.members {
            ensure!(
                valid_id(&m.id) && !matches!(m.id.as_str(), "system" | "user") && ids.insert(&m.id),
                "成员标识无效或重复 / Invalid or duplicate member ID {}",
                m.id
            );
            ensure!(valid_id(&m.agent), "请检查 Agent 类型 / Check agent type");
            ensure!(
                m.display_name.chars().count() <= 64
                    && !m.display_name.chars().any(char::is_control),
                "显示名称最多 64 个字符且不能包含控制字符 / Invalid display name"
            );
            ensure!(
                valid_avatar(&m.avatar),
                "角色头像无效 / Invalid role avatar"
            );
            for p in [&m.cwd, &m.worktree, &m.cli] {
                ensure!(
                    p.is_empty() || Path::new(p).is_absolute(),
                    "请使用绝对路径 / Use an absolute path ({})",
                    m.id
                );
            }
            ensure!(
                !m.args.iter().any(|a| {
                    let a = a.to_ascii_lowercase();
                    [
                        "api_key",
                        "api-key",
                        "api_token",
                        "password",
                        "access_token",
                        "access-token",
                        "--token",
                        "authorization:",
                    ]
                    .iter()
                    .any(|key| a.contains(key))
                }),
                "请在 CLI 中登录，勿在启动参数中存储凭据 / Sign in using the CLI and keep credentials out of arguments"
            );
        }
        Ok(())
    }

    pub fn member(&self, id: &str) -> Result<&Member> {
        self.members
            .iter()
            .find(|m| m.id == id)
            .with_context(|| format!("找不到编队成员 / Unknown member {id}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    WaitingAgent,
    WaitingReview,
    Running,
    WaitingUser,
    Recovering,
    Interrupted,
    Failed,
    Completed,
    Skipped,
    Cancelled,
}

impl State {
    pub fn is_done(self) -> bool {
        matches!(self, Self::Completed | Self::Skipped | Self::Cancelled)
    }
    pub fn running(self) -> bool {
        matches!(
            self,
            Self::WaitingAgent
                | Self::WaitingReview
                | Self::Running
                | Self::WaitingUser
                | Self::Recovering
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub member: String,
    pub reviewer: String,
    pub depends: Vec<String>,
    pub timeout: i64,
    pub state: State,
    pub reason: String,
    pub result: String,
    pub artifacts: String,
    pub verification: String,
    pub attempt: u32,
    pub stage: String,
    pub active: String,
    pub feedback: String,
    pub owner: String,
    /// ID of the only dispatch allowed to modify this task.
    pub dispatch: String,
    pub started: i64,
}

impl Task {
    pub fn next_stage(&mut self, stage: &str) {
        self.stage = stage.into();
        self.active = if stage == "review" {
            self.reviewer.clone()
        } else {
            self.member.clone()
        };
        self.owner.clear();
        self.dispatch.clear();
        self.reason.clear();
        self.state = State::Queued;
    }

    pub fn block(&mut self, state: State, reason: impl Into<String>) {
        self.state = state;
        self.reason = reason.into();
    }

    pub fn waiting(&self) -> State {
        if self.stage == "review" {
            State::WaitingReview
        } else {
            State::WaitingAgent
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Mission {
    pub id: String,
    /// Non-empty only for workspace teams. Older records remain separate.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub space: String,
    #[serde(default)]
    pub permission: Permission,
    /// Role overrides belong to this team only, never to a reusable template.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub role_permissions: BTreeMap<String, Permission>,
    pub goal: String,
    pub context: String,
    pub criteria: String,
    pub project: String,
    pub layout: String,
    /// Role tab trees. The legacy `layout` string names a mission preset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub team_layout: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_names: Vec<String>,
    pub limit: usize,
    pub created: i64,
    pub crew: Crew,
    pub paused: Option<i64>,
    pub cancelled: bool,
    pub tasks: Vec<Task>,
}

impl Mission {
    pub fn role_permission(&self, member: &str) -> Permission {
        self.role_permissions
            .get(member)
            .copied()
            .unwrap_or(self.permission)
    }

    /// Persist zero-task sessions as paused for compatibility with schema v1.
    pub fn draft(v: &Value, crew: Crew) -> Result<Self> {
        let project = field(v, "project");
        ensure!(
            project.is_empty() || Path::new(project).is_absolute(),
            "请选择绝对路径 / Choose an absolute project path"
        );
        Ok(Self {
            id: id(),
            space: String::new(),
            permission: Permission::Inherit,
            role_permissions: BTreeMap::new(),
            goal: required(v, "goal")?.into(),
            project: project.into(),
            context: String::new(),
            criteria: String::new(),
            layout: field(v, "layout").into(),
            team_layout: Vec::new(),
            tab_names: Vec::new(),
            limit: 2,
            created: now(),
            crew,
            paused: Some(now()),
            cancelled: false,
            tasks: Vec::new(),
        })
    }

    pub fn new(v: &Value, mut crew: Crew) -> Result<Self> {
        let project = field(v, "project");
        for m in &mut crew.members {
            if m.cwd.is_empty() {
                m.cwd = project.into();
            }
            ensure!(
                Path::new(&m.cwd).is_absolute(),
                "请为成员指定绝对工作目录 / Set an absolute working directory for {}",
                m.id
            );
        }
        let limit = v["limit"].as_u64().unwrap_or(2) as usize;
        ensure!((1..=32).contains(&limit), "并发范围 / Concurrency 1–32");
        let input = v["tasks"].as_array().context("请添加任务 / Add tasks")?;
        ensure!(
            (1..=256).contains(&input.len()),
            "任务数量 / Task count 1–256"
        );
        let mut tasks = Vec::new();
        let mut ids = HashSet::new();
        for spec in input {
            let id = required(spec, "id")?;
            ensure!(
                valid_id(id) && ids.insert(id),
                "任务标识无效或重复 / Invalid or duplicate task ID {id}"
            );
            let member = required(spec, "member")?;
            crew.member(member)?;
            let reviewer = field(spec, "reviewer");
            if !reviewer.is_empty() {
                crew.member(reviewer)?;
                ensure!(
                    reviewer != member,
                    "不能自审 / Self-review forbidden ({id})"
                );
            }
            let timeout = spec["timeout"].as_i64().unwrap_or(3600);
            ensure!(
                (10..=604800).contains(&timeout),
                "任务超时秒数 / Timeout 10–604800 ({id})"
            );
            let depends = if spec["depends"].is_null() {
                Vec::new()
            } else {
                serde_json::from_value(spec["depends"].clone())?
            };
            tasks.push(Task {
                id: id.into(),
                title: required(spec, "title")?.into(),
                member: member.into(),
                reviewer: reviewer.into(),
                depends,
                timeout,
                state: State::Queued,
                reason: String::new(),
                result: String::new(),
                artifacts: String::new(),
                verification: String::new(),
                attempt: 0,
                stage: "work".into(),
                active: member.into(),
                feedback: String::new(),
                owner: String::new(),
                dispatch: String::new(),
                started: 0,
            });
        }
        let mut seen = HashSet::new();
        while seen.len() < tasks.len() {
            let n = seen.len();
            for t in &tasks {
                if t.depends.iter().all(|d| seen.contains(d)) {
                    seen.insert(&t.id);
                }
            }
            ensure!(
                seen.len() > n,
                "依赖环或任务不存在 / Cycle or missing dependency"
            );
        }
        Ok(Self {
            id: id(),
            space: String::new(),
            permission: Permission::Inherit,
            role_permissions: BTreeMap::new(),
            goal: required(v, "goal")?.into(),
            context: field(v, "context").into(),
            criteria: required(v, "criteria")?.into(),
            project: project.into(),
            layout: field(v, "layout").into(),
            team_layout: Vec::new(),
            tab_names: Vec::new(),
            limit,
            created: now(),
            crew,
            paused: (v["paused"] == true).then(now),
            cancelled: false,
            tasks,
        })
    }
    pub fn task(&mut self, id: &str) -> Result<&mut Task> {
        self.tasks
            .iter_mut()
            .find(|t| t.id == id)
            .context("任务不存在 / Task not found")
    }
    pub fn state(&self) -> &'static str {
        use State::*;
        if self.cancelled {
            return "cancelled";
        }
        if self.tasks.is_empty() {
            return "paused";
        }
        if self.tasks.iter().all(|t| t.state.is_done()) {
            return "completed";
        }
        if self.paused.is_some() {
            return "paused";
        }
        for (state, name) in [
            (WaitingUser, "waiting_user"),
            (Interrupted, "interrupted"),
            (Failed, "failed"),
            (WaitingReview, "waiting_review"),
        ] {
            if self.tasks.iter().any(|t| t.state == state) {
                return name;
            }
        }
        if self.tasks.iter().any(|t| t.state.running()) {
            "running"
        } else {
            "queued"
        }
    }
}
