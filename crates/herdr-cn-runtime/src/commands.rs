use crate::{model::*, store::*};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

pub(crate) fn crew(db: &Connection, id: &str) -> Result<Crew> {
    let row: String = db.query_row("SELECT doc FROM crews WHERE id=?", [id], |r| r.get(0))?;
    Ok(serde_json::from_str(&row)?)
}

fn selected_crew(db: &Connection, v: &Value) -> Result<Crew> {
    let agent = field(v, "agent");
    if agent.is_empty() {
        let c = crew(db, required(v, "crew")?)?;
        if let Some(expected) = v.get("template") {
            ensure!(
                serde_json::to_value(&c)? == *expected,
                "编队已变更，请重新选择 / Template changed"
            );
        }
        return Ok(c);
    }
    ensure!(
        field(v, "crew").is_empty() && matches!(agent, "claude" | "codex"),
        "请选择一种智能体 / Choose one agent"
    );
    let name = if agent == "claude" {
        "Claude Code"
    } else {
        "Codex CLI"
    };
    Ok(serde_json::from_value(json!({"id":agent,"name":name,
        "members":[{"id":agent,"agent":agent,"role":name}]}))?)
}

pub(crate) fn check_members(m: &Mission, v: &Value) -> Result<()> {
    ensure!(
        serde_json::to_value(&m.crew)? == v["expected_crew"],
        "会话成员已变更，请重新打开 / Session team changed"
    );
    Ok(())
}

pub fn apply(db: &Connection, v: &Value) -> Result<Value> {
    let op = required(v, "op")?;
    match op {
        "workspace_permission_reset" => return crate::workspace_permission::reset(db, v),
        "team_create" | "team_delete" | "team_add" | "team_layout" | "team_edit"
        | "team_launch_args" | "team_permission" | "team_retry" | "team_chat" | "team_ack" | "team_answer"
        | "team_online" | "team_offline" | "team_close" | "team_remove" | "team_rename" => {
            return crate::teams::mutate(db, v);
        }
        "save_crew" | "copy_crew" => {
            let mut c: Crew = if op == "copy_crew" {
                let mut c = crew(db, required(v, "crew")?)?;
                c.id = id();
                c.name.push_str(" · 副本");
                c
            } else {
                serde_json::from_value(v["crew"].clone())?
            };
            if c.id.is_empty() {
                c.id = id();
            }
            c.validate()?;
            db.execute(
                "INSERT INTO crews VALUES(?,?) ON CONFLICT(id) DO UPDATE SET doc=excluded.doc",
                params![c.id, serde_json::to_string(&c)?],
            )?;
            if op == "save_crew" && v.get("mission").is_some() {
                // Template creation and draft binding must commit together.
                apply(
                    db,
                    &json!({"op":"attach_crew","crew":c.id,"mission":v["mission"],
                    "expected_crew":v["expected_crew"]}),
                )?;
            }
            return Ok(json!({"id":c.id}));
        }
        "delete_crew" => {
            ensure!(
                db.execute("DELETE FROM crews WHERE id=?", [required(v, "crew")?])? == 1,
                "编队不存在 / Crew missing"
            );
            return Ok(json!({}));
        }
        "new_session" => {
            let c = if field(v, "crew").is_empty() && field(v, "agent").is_empty() {
                Crew {
                    id: String::new(),
                    name: String::new(),
                    members: Vec::new(),
                    layout: Vec::new(),
                    tab_names: Vec::new(),
                }
            } else {
                selected_crew(db, v)?
            };
            let m = Mission::draft(v, c)?;
            save(db, &m)?;
            event(db, &m.id, "", "", "已创建会话 / Session created", false)?;
            return Ok(json!({"id":m.id}));
        }
        "attach_crew" | "dispatch" => {
            let mut draft = load(db, required(v, "mission")?)?;
            ensure!(
                draft.space.is_empty(),
                "请使用工作区小队 / Use workspace teams"
            );
            ensure!(
                !draft.cancelled && draft.tasks.is_empty() && draft.paused.is_some(),
                "仅可修改未派发的会话 / Session already started or closed"
            );
            check_members(&draft, v)?;
            let chatting = has_chat(db, &draft.id)?;
            if op == "attach_crew" {
                ensure!(
                    !chatting,
                    "已发消息，请追加角色 / Add members instead of replacing a live team"
                );
                draft.crew = selected_crew(db, v)?;
                save(db, &draft)?;
                event(
                    db,
                    &draft.id,
                    "",
                    "",
                    "已设置会话编队 / Session team selected",
                    false,
                )?;
                return Ok(json!({"id":draft.id}));
            }
            let c = if draft.crew.members.is_empty() {
                selected_crew(db, v)?
            } else {
                ensure!(
                    field(v, "crew").is_empty() && field(v, "agent").is_empty(),
                    "请使用会话成员 / Use the session team"
                );
                draft.crew
            };
            ensure!(
                !chatting || field(v, "project") == draft.project,
                "请沿用会话的项目目录 / Keep the existing session project"
            );
            let mut m = Mission::new(v, c)?;
            m.id = draft.id;
            m.created = draft.created;
            return queue(db, m);
        }
        "create" => return queue(db, Mission::new(v, selected_crew(db, v)?)?),
        "answer" | "retry_message" | "dismiss_message" => {
            return resolve(db, v, op);
        }
        _ => {}
    }
    let key = required(v, "mission")?;
    let mut m = load(db, key)?;
    ensure!(m.space.is_empty(), "请使用工作区小队 / Use workspace teams");
    ensure!(
        !m.tasks.is_empty() || matches!(op, "cancel" | "add_member" | "team_send"),
        "请先派发任务 / Dispatch tasks first"
    );
    ensure!(
        !matches!(m.state(), "completed" | "cancelled"),
        "任务组已结束 / Mission closed"
    );
    let task = field(v, "task");
    match op {
        "add_member" => {
            check_members(&m, v)?;
            let mut member: crate::transport::Member = serde_json::from_value(v["member"].clone())?;
            ensure!(
                matches!(member.agent.as_str(), "claude" | "codex")
                    && !member.role.trim().is_empty(),
                "请选择角色与智能体 / Choose a role and agent"
            );
            if m.crew.members.is_empty() {
                m.crew.id = id();
                m.crew.name = m.goal.clone();
            }
            if member.cwd.is_empty() && !m.tasks.is_empty() {
                member.cwd = m.project.clone();
                ensure!(
                    !member.cwd.is_empty(),
                    "请指定工作目录 / Choose a working directory"
                );
            }
            let who = member.id.clone();
            m.crew.members.push(member);
            m.crew.validate()?;
            save(db, &m)?;
            event(
                db,
                key,
                "",
                "",
                &format!("已加入会话 / Joined · @{who}"),
                false,
            )?;
            return Ok(json!({}));
        }
        "team_send" => {
            check_members(&m, v)?;
            let body = required(v, "body")?;
            if m.tasks.is_empty() && m.project.is_empty() {
                let dir = required(v, "project")?;
                ensure!(
                    std::path::Path::new(dir).is_absolute(),
                    "请指定项目目录 / Choose project folder"
                );
                m.project = dir.into();
                save(db, &m)?;
            }
            ensure!(
                m.project == field(v, "project"),
                "项目目录已变更 / Project changed"
            );
            let recipients: Vec<String> = serde_json::from_value(v["recipients"].clone())?;
            ensure!(
                !recipients.is_empty() && recipients.len() <= 64,
                "请选择收件人 / Choose recipients"
            );
            let mut seen = std::collections::HashSet::new();
            for to in &recipients {
                ensure!(
                    seen.insert(to) && (to != "*" || recipients.len() == 1),
                    "收件人重复或混用 / Invalid recipients"
                );
                route(db, &m, TEAM_NOTE, "user", to, body, "")?;
            }
            return Ok(json!({}));
        }
        "pause" if m.paused.is_none() => m.paused = Some(now()),
        "resume" if m.paused.is_some() => {
            let pause = m.paused.take().unwrap();
            for t in &mut m.tasks {
                if t.started > 0 {
                    t.started += now().saturating_sub(t.started.max(pause));
                }
            }
        }
        "cancel" => {
            m.cancelled = true;
            for t in &mut m.tasks {
                if !t.state.is_done() {
                    t.state = State::Cancelled;
                }
            }
            cancel(db, key, None)?;
        }
        "send" => {
            m.task(task)?;
            route(
                db,
                &m,
                task,
                "user",
                required(v, "recipient")?,
                required(v, "body")?,
                field(v, "reply_to"),
            )?;
            return Ok(json!({}));
        }
        "retry" | "skip" | "reassign" | "bind" | "reconnect" => {
            let t = m.task(task)?;
            ensure!(!t.state.is_done(), "任务已结束 / Task closed");
            let active = t.active.clone();
            let next = if op == "reassign" {
                required(v, "member")?
            } else {
                &active
            };
            let stage = t.stage.clone();
            ensure!(
                op != "bind" || !t.state.running(),
                "仅可关联未运行的任务 / Bind only inactive tasks"
            );
            ensure!(
                op != "retry" || matches!(t.state, State::Failed | State::Interrupted),
                "请先核对原投递 / Resolve original delivery before retry"
            );
            let delivering:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE mission=? AND task=? AND state='delivering')",[key,task],|r|r.get(0))?;
            ensure!(!delivering, "正在投递，请稍候 / Delivery in progress");
            m.crew.member(next)?;
            if op == "reconnect" {
                let t = m.task(task)?;
                ensure!(
                    !t.owner.is_empty() && t.state != State::Queued,
                    "当前没有会话，需重试 / No session. Retry instead"
                );
                db.execute(
                    "UPDATE sessions SET checked=0,reconnect=1 WHERE owner=?",
                    [&t.owner],
                )?;
            } else if op == "bind" {
                let terminal = required(v, "terminal")?;
                ensure!(
                    crate::is_local_terminal(terminal),
                    "仅支持本地终端 / Local terminals only"
                );
                let session = field(v, "session");
                ensure!(
                    session.is_empty() || uuid::Uuid::parse_str(session).is_ok(),
                    "会话 ID 必须是 UUID / Session ID must be a UUID"
                );
                let route = new_route(db, &m, task, next, terminal, session)?;
                cancel(db, key, Some(task))?;
                let t = m.task(task)?;
                t.next_stage(&stage);
                t.owner = route;
            } else {
                cancel(db, key, Some(task))?;
                let t = m.task(task)?;
                if op == "skip" {
                    t.block(State::Skipped, "人工跳过 / Skipped by user");
                } else {
                    if stage == "review" {
                        t.reviewer = next.to_string();
                    } else {
                        t.member = next.to_string();
                    }
                    ensure!(t.member != t.reviewer, "不能自审 / Self-review forbidden");
                    t.next_stage(&stage);
                }
            }
        }
        _ => bail!(
            "不支持此操作或当前状态不允许 / Unsupported operation or invalid transition ({op})"
        ),
    }
    save(db, &m)?;
    event(
        db,
        key,
        task,
        "",
        &format!("{op} {}", field(v, "member")),
        false,
    )?;
    Ok(json!({}))
}

fn queue(db: &Connection, m: Mission) -> Result<Value> {
    save(db, &m)?;
    let created = if m.paused.is_some() {
        "已创建并暂停 / Mission created paused"
    } else {
        "已创建并排队 / Mission queued"
    };
    event(db, &m.id, "", "", created, false)?;
    Ok(json!({"id":m.id}))
}

fn cancel(db: &Connection, mission: &str, task: Option<&str>) -> Result<()> {
    db.execute("UPDATE messages SET state='cancelled' WHERE mission=?1 AND (?2 IS NULL OR task=?2) AND state IN ('pending','delivering','written','received','uncertain','failed','open')",params![mission,task])?;
    Ok(())
}

pub fn route(
    db: &Connection,
    m: &Mission,
    task: &str,
    from: &str,
    to: &str,
    body: &str,
    reply: &str,
) -> Result<()> {
    ensure!(
        to == "*" || m.crew.member(to).is_ok(),
        "收件人不存在 / Unknown recipient"
    );
    let mut sent = 0;
    for member in &m.crew.members {
        if (to == "*" && member.id == from) || (to != "*" && member.id != to) {
            continue;
        }
        let owner = if !m.space.is_empty() {
            ensure!(task == TEAM_NOTE, "小队路由不匹配 / Invalid team route");
            if to == "*" && crate::team_lifecycle::unavailable(db, m, &member.id)? {
                continue;
            }
            crate::teams::recipient(db, m, &member.id)?
        } else if let Some(t) = m
            .tasks
            .iter()
            .filter(|t| t.active == member.id && !t.owner.is_empty() && t.state.running())
            .min_by_key(|t| t.id != task)
        {
            t.owner.clone()
        } else if task == TEAM_NOTE {
            // A team note has no authority over a task. Reuse only this member's
            // own conversation. The transport probes the route before delivery.
            let prior: Option<String> = db.query_row(
                "SELECT owner FROM sessions WHERE mission=? AND task=? AND member=? ORDER BY rowid DESC LIMIT 1",
                params![m.id,TEAM_NOTE,member.id],|row| row.get(0)).optional()?;
            if let Some(owner) = prior {
                let t = target(db, &owner)?;
                ensure!(
                    t.ownership == owner
                        && t.mission == m.id
                        && t.task == TEAM_NOTE
                        && t.member.id == member.id,
                    "会话路由不匹配 / Conversation route mismatch"
                );
                let uncertain: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND state='uncertain')",
                    [&owner],
                    |r| r.get(0),
                )?;
                ensure!(
                    !uncertain,
                    "请先核对不确定的投递 / Resolve previous delivery first"
                );
                owner
            } else {
                new_route(db, m, task, &member.id, "", "")?
            }
        } else {
            new_route(db, m, task, &member.id, "", "")?
        };
        post(
            db,
            Post {
                mission: &m.id,
                task,
                owner: &owner,
                kind: "message",
                sender: from,
                recipient: &member.id,
                body,
                reply,
                state: "pending",
            },
        )?;
        sent += 1;
    }
    ensure!(sent > 0, "没有可用收件人 / No recipients");
    Ok(())
}

fn resolve(db: &Connection, v: &Value, op: &str) -> Result<Value> {
    let key = required(v, "message")?;
    let msg = message(db, key)?;
    let mission = field(&msg, "mission");
    let task = field(&msg, "task");
    let owner = field(&msg, "owner");
    let mut m = load(db, mission)?;
    ensure!(m.space.is_empty(), "请使用工作区小队 / Use workspace teams");
    let state = field(&msg, "state");
    let kind = field(&msg, "kind");
    let mut response = json!({});
    if op == "answer" {
        let t = m.task(task)?;
        ensure!(
            state == "open" && t.owner == owner && t.state == State::WaitingUser,
            "提问已处理或成员已更换 / Question closed or assignment changed"
        );
        let body = required(v, "body")?;
        let answer = post(
            db,
            Post {
                mission,
                task,
                owner,
                kind: "answer",
                sender: "user",
                recipient: &t.active,
                body,
                reply: key,
                state: "pending",
            },
        )?;
        db.execute("UPDATE messages SET state='answered' WHERE id=?", [key])?;
        t.block(t.waiting(), "");
        t.started = now();
        response = json!({"id":answer});
    } else {
        ensure!(
            matches!(state, "failed" | "uncertain"),
            "仅可处理失败或投递不明的消息 / Resolve only failed or uncertain deliveries"
        );
        if kind == "message" {
            let target = target(db, owner)?;
            ensure!(
                target.mission == mission
                    && target.ownership == owner
                    && target.member.id == field(&msg, "recipient")
                    && !m.cancelled
                    && m.crew.member(&target.member.id).is_ok(),
                "消息路由不匹配 / Invalid note route"
            );
            db.execute(
                "UPDATE messages SET state=?,error='',tries=0,due=0 WHERE id=?",
                params![
                    if op == "retry_message" {
                        "pending"
                    } else {
                        "cancelled"
                    },
                    key
                ],
            )?;
            event(db, mission, task, key, op, false)?;
            return Ok(response);
        }
        let t = m.task(task)?;
        let controls = owner == t.owner;
        if op == "retry_message" {
            ensure!(!controls || !t.state.is_done(), "任务已结束 / Task closed");
            db.execute(
                "UPDATE messages SET state='pending',error='',tries=0,due=0 WHERE id=?",
                [key],
            )?;
            if controls {
                t.block(t.waiting(), "");
                t.started = now();
            }
        } else {
            db.execute("UPDATE messages SET state='cancelled' WHERE id=?", [key])?;
            if controls && !t.state.is_done() {
                t.block(State::Interrupted,"已停止投递，请检查后重试或跳过 / Delivery dismissed. Inspect before retrying or skipping");
            }
        }
        event(db, mission, task, key, op, false)?;
    }
    save(db, &m)?;
    Ok(response)
}
