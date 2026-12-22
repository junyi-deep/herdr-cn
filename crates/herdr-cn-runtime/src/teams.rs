//! Workspace teams share schema v1's message log and ownership tokens. They
//! have no task graph. An initialize intent starts a terminal with no input.
use crate::{
    DeliveryError, Member, Permission, Probe, Receipt, SessionSource, SourceMode, Target,
    commands::{check_members, crew, route},
    model::*,
    scheduler::{Action, update_route, verify_receipt},
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

#[path = "launch_args.rs"]
mod launch_args;

// Core can report an idle Windows Codex TUI while its provider is still
// returning a tool call. Allow a full turn to report before manual review.
// This never retries a write or assumes the turn started.
const START_GRACE: i64 = 60;

pub(crate) fn scoped(db: &Connection, req: &Value) -> Result<Mission> {
    let id = required(req, "id")?;
    crate::team_mode::active(db, id)?;
    let mut m = load(db, id)?;
    ensure!(
        m.id == id
            && m.space == required(req, "space")?
            && !m.project.is_empty()
            && m.project == field(req, "project")
            && !m.cancelled
            && m.tasks.is_empty(),
        "小队不属于当前工作区 / Team does not belong to this workspace"
    );
    crate::team_layout::restore(&mut m);
    Ok(m)
}

fn permission(req: &Value, default: Permission) -> Result<Permission> {
    Ok(match req.get("permission") {
        None => default,
        Some(value) => match value.as_str() {
            Some("inherit") => Permission::Inherit,
            Some("collaboration") => Permission::Collaboration,
            Some("full") => Permission::Full,
            _ => bail!("小队权限无效 / Invalid team permission"),
        },
    })
}

pub(crate) fn confirm_launch(req: &Value, permission: Permission) -> Result<()> {
    ensure!(
        permission != Permission::Full || req["confirm_full"] == true,
        "请确认授予完全访问权限 / Confirm full access"
    );
    Ok(())
}

fn set_permission(m: &mut Mission, member: &str, mode: Permission) {
    if mode == m.permission {
        m.role_permissions.remove(member);
    } else {
        m.role_permissions.insert(member.into(), mode);
    }
}

pub fn deleted_team(db: &Connection, id: &str) -> Result<Option<(String, String)>> {
    let mut query = db.prepare_cached(
        "SELECT json_extract(request,'$.space'),json_extract(request,'$.project')
         FROM operations WHERE id=?1
           AND json_extract(request,'$.op')='team_delete'
           AND json_extract(request,'$.operation_id')=?1
           AND json_extract(request,'$.id')=?2 AND json_extract(result,'$.id')=?2",
    )?;
    Ok(query
        .query_row(params![format!("team-delete-{id}"), id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?)
}

pub(crate) fn deletion_request(m: &Mission) -> Value {
    json!({"op":"team_delete","operation_id":format!("team-delete-{}",m.id),
        "id":m.id,"project":m.project,"space":m.space})
}

// MCP and hooks are launch arguments. Losing a status report or a readiness
// signal doesn't unload them. Use the route's saved permission, not the team's
// current default. A pending, never claimed launch has no process to stop.
pub(crate) fn tool_owners(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare_cached(
        "SELECT s.owner FROM sessions s WHERE s.mission=? AND s.task=?
         AND s.status NOT IN ('retired','failed','exited','offline','closed')
         AND COALESCE(json_extract(s.target,'$.permission'),'inherit')!='inherit'
         AND NOT (s.status='initializing' AND json_extract(s.target,'$.terminal')=''
            AND EXISTS (SELECT 1 FROM messages q WHERE q.owner=s.owner AND q.mission=s.mission
             AND q.kind='initialize' AND q.state='pending' AND q.attempt=0))
         ORDER BY s.owner",
    )?;
    Ok(stmt
        .query_map(params![id, TEAM_NOTE], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn delete(db: &Connection, m: &Mission, req: &Value) -> Result<()> {
    crate::team_lifecycle::no_stops(db, Some(&m.id))?;
    ensure!(
        req == &deletion_request(m),
        "删除请求不匹配 / Invalid team deletion request"
    );
    // Applies to direct calls, reviewed stops and workspace cascades alike.
    // Recheck inside the transaction that revokes every role credential.
    ensure!(
        tool_owners(db, &m.id)?.is_empty(),
        "请先确认退出加载小队 MCP 和 Hook 的角色 / Stop roles with team MCP and hooks before deleting"
    );
    // Remove imported payloads before the message keys, then follow foreign
    // keys. No Core operation, terminal or shared crew is part of this change.
    db.execute(
        "DELETE FROM reports WHERE message IN (SELECT id FROM messages WHERE mission=?)",
        [&m.id],
    )?;
    db.execute("DELETE FROM messages WHERE mission=?", [&m.id])?;
    db.execute("DELETE FROM sessions WHERE mission=?", [&m.id])?;
    ensure!(
        db.execute("DELETE FROM missions WHERE id=?", [&m.id])? == 1,
        "Team not found"
    );
    // Reserve committed operation IDs so a delayed duplicate team_create
    // cannot recreate this team. Remove the snapshots and message bodies.
    db.execute(
        "UPDATE operations SET request='{}',result='{}'
         WHERE json_extract(result,'$.id')=?
           AND json_extract(request,'$.op') IN ('team_create','team_add','team_layout','team_edit','team_permission','team_retry','team_chat','team_ack','team_answer',
            'team_offline','team_close','team_online','team_remove','team_rename','team_launch_args')",
        [&m.id],
    )?;
    Ok(())
}

pub fn read(db: &Connection, req: &Value, diagnostic: &str) -> Result<Value> {
    let mut out = json!({"crews":templates(db)?,"diagnostic":diagnostic});
    match required(req, "op")? {
        "templates" => return Ok(out),
        "teams" => {
            out["teams"] = json!(list(
                db,
                "SELECT id,json_extract(doc,'$.goal'),json_extract(doc,'$.project'),created
                   FROM missions WHERE json_extract(doc,'$.space')=?1 AND state='paused'
                   AND id NOT IN (SELECT mission FROM suspended_teams)
                   AND (?2='' OR json_extract(doc,'$.project')=?2) ORDER BY rowid DESC",
                params![required(req, "space")?, field(req, "project")],
                |r| Ok(
                    json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,
                    "space":req["space"],"project":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?})
                )
            )?);
            return Ok(out);
        }
        _ => {}
    }
    let m = scoped(db, req)?;
    out["team"] = json!({"id":m.id,"name":m.goal,"space":m.space,"project":m.project,
        "permission":m.permission,"crew":m.crew,"layout":m.team_layout,"tab_names":m.tab_names,"created":m.created});
    out["conversations"] = json!(list(db,
        "SELECT s.member,s.status,s.owner,json_extract(s.target,'$.terminal'),json_extract(s.target,'$.session'),q.error,s.checked,
                COALESCE(json_extract(s.target,'$.permission'),'inherit'),
                COALESCE(json_extract(s.target,'$.source.mode'),'')
           FROM sessions s JOIN messages q ON s.owner=q.owner AND q.kind='initialize'
          WHERE s.mission=? AND s.task=? AND s.status!='retired' ORDER BY s.rowid",
        params![m.id,TEAM_NOTE], |r| {
            let status:String = r.get(1)?;
            let ready = crate::team_lifecycle::ready(&status);
            // Never mount a saved terminal number until the route has been checked
            // against the current Core, including after an application restart.
            let checked = r.get::<_,i64>(6)? > 0;
            let needs_new=crate::team_lifecycle::stopped(&status)
                && !r.get::<_,String>(3)?.is_empty()
                && r.get::<_,String>(4)?.is_empty() && r.get::<_,String>(8)?!="resume";
            Ok(json!({"member":r.get::<_,String>(0)?,"owner":r.get::<_,String>(2)?,
                "permission":r.get::<_,String>(7)?,
                "terminal":if ready && checked {r.get::<_,String>(3)?} else {String::new()},
                "session":r.get::<_,String>(4)?,"error":r.get::<_,String>(5)?,
                "status":if ready && !checked {"initializing"} else {crate::team_lifecycle::display(&status)},
                "closed": status=="closed","needs_new":needs_new,
                "retryable":crate::team_lifecycle::stopped(&status)}))
        })?);
    let limit = req["size"].as_i64().unwrap_or(50).clamp(1, 200);
    let offset = req["page"]
        .as_i64()
        .unwrap_or(0)
        .max(0)
        .saturating_mul(limit);
    let mut feed = list(db,"SELECT * FROM messages WHERE mission=? AND kind NOT IN ('initialize','received','processed')
        ORDER BY seq DESC LIMIT ? OFFSET ?",params![m.id,limit+1,offset],message_row)?;
    out["more"] = json!(feed.len() as i64 > limit);
    feed.truncate(limit as usize);
    for entry in &mut feed {
        if entry["state"] == "written" {
            // Keep the diagnostic for a later manual check, not a live turn.
            entry["error"] = json!("");
        }
        // An actual report reply is always a UUID. A group key only joins the
        // outgoing copies for display, never their delivery or acknowledgement.
        if entry["sender"] == "user"
            && matches!(field(entry, "kind"), "message" | "native")
            && let Some((kind, key)) = field(entry, "reply_to").split_once(':')
            && matches!(kind, "broadcast" | "multi")
        {
            let (key, broadcast) = (json!(key), kind == "broadcast");
            entry["group"] = key;
            entry["broadcast"] = json!(broadcast);
        }
    }
    out["feed"] = Value::Array(feed);
    crate::questions::snapshot(db, &m, &mut out)?;
    Ok(out)
}

fn sources(req: &Value, members: &[Member]) -> Result<HashMap<String, SessionSource>> {
    let Some(value) = req.get("sources") else {
        return Ok(HashMap::new());
    };
    let mut map: HashMap<String, SessionSource> =
        serde_json::from_value(value.clone()).context("无效来源 / Invalid session sources")?;
    for (id, source) in &mut map {
        ensure!(
            members.iter().any(|m| &m.id == id),
            "未知来源角色 / Unknown source role"
        );
        let uuid =
            uuid::Uuid::parse_str(&source.id).context("会话标识无效 / Invalid session ID")?;
        ensure!(!uuid.is_nil(), "会话标识无效 / Invalid session ID");
        source.id = uuid.to_string();
    }
    Ok(map)
}

// A Claude permission change can replace its process and team route, never
// the conversation. In particular a fork's source ID belongs to its parent.
fn permission_source(t: &Target, req: &Value) -> Result<Option<SessionSource>> {
    if t.member.agent != "claude" {
        return Ok(None);
    }
    ensure!(
        req["confirm_resume"] == true,
        "请确认重启 Claude 并恢复原会话 / Confirm restarting Claude with its original session"
    );
    ensure!(
        !t.session.is_empty(),
        "未确认 Claude 原会话 ID，权限未更改 / Original Claude session ID unavailable. Permissions unchanged"
    );
    crate::team_lifecycle::relaunch_source(t, req)
}

fn initialize_with_source(
    db: &Connection,
    m: &Mission,
    member: &Member,
    source: Option<SessionSource>,
) -> Result<()> {
    ensure!(
        matches!(member.agent.as_str(), "claude" | "codex") && !member.role.trim().is_empty(),
        "请选择角色与智能体 / Choose a role and agent"
    );
    // Creation, additions, permission changes and retries all pass here in
    // the same transaction as the team snapshot and any route retirement.
    crate::check_permission_args(member, m.role_permission(&member.id))
        .map_err(anyhow::Error::msg)?;
    if let Some(s) = &source {
        let cwd = if !member.worktree.is_empty() {
            &member.worktree
        } else if !member.cwd.is_empty() {
            &member.cwd
        } else {
            &m.project
        };
        ensure!(
            cwd == &m.project
                || Path::new(cwd)
                    .canonicalize()
                    .is_ok_and(|path| Path::new(&m.project)
                        .canonicalize()
                        .is_ok_and(|project| path.starts_with(project))),
            "会话目录不在当前项目内 / Session folder outside the current project"
        );
        // Reserve before launching, including pending/uncertain routes. This
        // check and all role inserts occur in the same SQLite transaction.
        if s.mode == SourceMode::Resume {
            ensure!(
                !crate::native::reserved(db, &member.agent)?.contains(&s.id),
                "会话正在使用，请选择分支 / Session in use. Choose a fork"
            );
        }
    }
    let owner = new_route(db, m, TEAM_NOTE, &member.id, "", "")?;
    if source.is_some() {
        let mut t = target(db, &owner)?;
        t.source = source;
        db.execute(
            "UPDATE sessions SET target=? WHERE owner=?",
            params![serde_json::to_string(&t)?, owner],
        )?;
    }
    db.execute(
        "UPDATE sessions SET status='initializing' WHERE owner=?",
        [&owner],
    )?;
    post(
        db,
        Post {
            mission: &m.id,
            task: TEAM_NOTE,
            owner: &owner,
            kind: "initialize",
            sender: "system",
            recipient: &member.id,
            body: "",
            reply: "",
            state: "pending",
        },
    )?;
    Ok(())
}

// The user may attest to idleness only when Core reports no activity
// signal. This must never override an actual busy or blocked status.
pub fn expected_status(req: &Value) -> &'static str {
    if req["confirm_idle"] == true {
        "unreported"
    } else if req["expected_status"] == "done" {
        // The CLI finished its turn but remains live. A subsequent change
        // to idle (even just marking it seen) requires a fresh confirmation.
        "done"
    } else {
        "idle"
    }
}

/// Retire the route only. Never stop a terminal or transfer its outstanding
/// inputs to the replacement. The surrounding transaction also creates the
/// new route, so any failed precondition keeps the original binding intact.
fn retire(db: &Connection, t: &Target, edit: Option<&Value>) -> Result<()> {
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND
              (state IN ('pending','delivering','written','received','uncertain')
               OR (? AND kind='team_question' AND state='open')))",
            params![t.ownership, edit.is_some()],
            |r| r.get::<_, bool>(0),
        )?,
        "请先处理该角色未完成的消息 / Resolve outstanding messages before replacing this role"
    );
    // Match the reviewed status even if the role stopped during the Core
    // probe. Never use arbitrary client-supplied states to allow replacement.
    let reviewed = edit
        .filter(|req| req.get("expected_status").is_some())
        .map(|req| field(req, "expected_status"));
    let changed = db.execute(
        "UPDATE sessions SET status='retired' WHERE owner=?1 AND
         (status IN ('failed','exited') OR (?5 AND status IN ('offline','closed')) OR (?2 AND status=?3 AND checked>0))
         AND (?4 IS NULL OR status=?4)",
        params![
            t.ownership,
            crate::is_local_terminal(&t.terminal),
            edit.map(expected_status),
            reviewed,
            edit.is_none()
        ],
    )?;
    ensure!(
        changed == 1,
        "请等待角色空闲或确认会话已结束 / Wait for an idle or stopped role session"
    );
    if edit.is_none() {
        // An exited role cannot accept an answer. Keep the original question
        // in history, without transferring it to the user's new session.
        db.execute(
            "UPDATE messages SET state='cancelled'
             WHERE owner=? AND kind='team_question' AND state='open'",
            [&t.ownership],
        )?;
    }
    Ok(())
}

/// Only these fields can change while a terminal or a status probe is live.
fn copy_profile(to: &mut Member, from: &Member) {
    to.display_name.clone_from(&from.display_name);
    to.avatar.clone_from(&from.avatar);
    to.role.clone_from(&from.role);
    to.duty.clone_from(&from.duty);
    to.prompt.clone_from(&from.prompt);
}

fn edit(db: &Connection, m: &mut Mission, req: &Value) -> Result<Value> {
    check_members(m, req)?;
    let id = required(req, "member")?;
    let mut t = current(db, m, id)?;
    ensure!(req["owner"] == t.ownership, "会话已变更 / Session changed");
    let mode = permission(req, t.permission)?;
    let mut replaced = mode != t.permission;
    let mut source = None;
    if replaced {
        ensure!(
            req["confirm_replace"] == true,
            "请确认更改角色权限 / Confirm the role permission change"
        );
        confirm_launch(req, mode)?;
        // A known launch conflict must not disconnect a working team member.
        crate::check_permission_args(&t.member, mode).map_err(anyhow::Error::msg)?;
        if crate::team_lifecycle::set_offline_permission(db, &mut t, req, mode)? {
            replaced = false;
        } else {
            source = permission_source(&t, req)?;
            retire(db, &t, Some(req))?;
        }
        set_permission(m, id, mode);
    }
    let member = m
        .crew
        .members
        .iter_mut()
        .find(|m| m.id == id)
        .context("Unknown role")?;
    for (field, dest) in [
        ("display_name", &mut member.display_name),
        ("avatar", &mut member.avatar),
        ("role", &mut member.role),
        ("duty", &mut member.duty),
        ("prompt", &mut member.prompt),
    ] {
        if let Some(value) = req.get(field) {
            *dest = value
                .as_str()
                .context("角色资料无效 / Invalid role profile")?
                .to_owned();
        }
    }
    if req.get("display_name").is_some() {
        member.display_name = member.display_name.trim().to_owned();
    }
    ensure!(!member.role.trim().is_empty(), "请填写角色 / Missing role");
    m.crew.validate()?;
    save(db, m)?;
    let member = m.crew.member(id)?;
    if replaced {
        initialize_with_source(db, m, member, source)?;
        event(
            db,
            &m.id,
            TEAM_NOTE,
            "",
            &format!("@{id} · 权限已变更，正在重启角色 / Restarting role with updated permissions"),
            false,
        )?;
    } else {
        copy_profile(&mut t.member, member);
        db.execute(
            "UPDATE sessions SET target=? WHERE owner=?",
            params![serde_json::to_string(&t)?, t.ownership],
        )?;
    }
    Ok(json!({"id":m.id,"replaced":replaced}))
}

/// A team-wide confirmation covers exactly the reviewed roster. Validate
/// against the old default and overrides before changing either. Retiring,
/// saving and queuing launches share the operation's SQL transaction.
fn team_permission(db: &Connection, m: &mut Mission, req: &Value) -> Result<Value> {
    check_members(m, req)?;
    ensure!(
        req["confirm_replace"] == true,
        "请确认更新全部角色权限 / Confirm permission changes for all roles"
    );
    required(req, "permission")?;
    let mode = permission(req, m.permission)?;
    confirm_launch(req, mode)?;
    let roles = req["roles"]
        .as_array()
        .context("请核对角色 / Missing roles")?;
    ensure!(
        roles.len() == m.crew.members.len() && req["expected_permission"] == json!(m.permission),
        "小队权限或成员已变更 / Team permission or members changed"
    );
    let mut replacements = Vec::new();
    for (member, role) in m.crew.members.iter().zip(roles) {
        let id = &member.id;
        let mut t = current(db, m, id)?;
        ensure!(
            role["member"] == *id
                && role["owner"] == t.ownership
                && role["permission"] == json!(t.permission),
            "@{id} 的会话已变更 / Role session changed"
        );
        if t.permission != mode {
            required(role, "expected_status")?;
            if crate::team_lifecycle::set_offline_permission(db, &mut t, role, mode)? {
                continue;
            }
            let source = permission_source(&t, req).with_context(|| format!("@{id}"))?;
            retire(db, &t, Some(role)).with_context(|| format!("@{id}"))?;
            replacements.push((id, source));
        }
    }
    m.permission = mode;
    m.role_permissions.clear();
    save(db, m)?;
    let mut replaced = Vec::new();
    for (id, source) in replacements {
        initialize_with_source(db, m, m.crew.member(id)?, source)
            .with_context(|| format!("@{id}"))?;
        replaced.push(id);
    }
    event(
        db,
        &m.id,
        TEAM_NOTE,
        "",
        "小队和全部角色权限已更新 / Team and role permissions updated",
        false,
    )?;
    Ok(json!({"id":m.id,"permission":mode,"replaced":replaced}))
}

pub fn mutate(db: &Connection, v: &Value) -> Result<Value> {
    let op = required(v, "op")?;
    if op == "team_create" {
        let name = required(v, "name")?;
        let space = required(v, "space")?;
        // A path can end in spaces. Keep the exact value checked by the host.
        let project = field(v, "project");
        ensure!(
            !project.trim().is_empty(),
            "请选择项目目录 / Choose a project directory"
        );
        let mut crew = if v["template"].is_null() {
            Crew {
                id: id(),
                name: name.into(),
                members: Vec::new(),
                layout: Vec::new(),
                tab_names: Vec::new(),
            }
        } else {
            let c = crew(db, required(&v["template"], "id")?)?;
            ensure!(
                serde_json::to_value(&c)? == v["template"],
                "模板已变更，请重新选择 / Template changed"
            );
            c.validate()?;
            c
        };
        if let Some(overrides) = v.get("launch_args") {
            launch_args::override_template(&mut crew, overrides)?;
        }
        // An origin identifies a workspace creation form verified by the
        // host. Only rebind its snapshot, never the reusable template or
        // roles from older API calls with explicitly configured directories.
        if let Some(origin) = v.get("origin") {
            ensure!(
                origin.as_str().is_some_and(|s| !s.trim().is_empty()),
                "Invalid creation origin"
            );
            for member in &mut crew.members {
                ensure!(
                    !member.args.iter().any(|arg| {
                        matches!(arg.split('=').next(), Some("--cd" | "--cwd" | "--worktree"))
                            || (member.agent == "codex" && arg.starts_with("-C"))
                            || (member.agent == "claude" && arg.starts_with("-w"))
                    }),
                    "请移除覆盖工作区目录的角色启动参数 / Remove directory overrides from role arguments"
                );
                member.cwd.clear();
                member.worktree.clear();
            }
        }
        let mut m = Mission::draft(&json!({"goal":name,"project":project}), crew)?;
        m.space = space.into();
        crate::team_layout::create(&mut m, v)?;
        m.permission = permission(v, Permission::Collaboration)?;
        crate::workspace_permission::authorize(db, v, m.permission)?;
        save(db, &m)?;
        event(db, &m.id, TEAM_NOTE, "", "已创建小队 / Team created", false)?;
        let mut selected = sources(v, &m.crew.members)?;
        // A new/forked Codex TUI may not have reported its ID yet. Start all
        // known resumptions first, without changing the roster or layout.
        let mut order: Vec<_> = m.crew.members.iter().collect();
        order.sort_by_key(|member| {
            !selected
                .get(&member.id)
                .is_some_and(|s| s.mode == SourceMode::Resume)
        });
        for member in order {
            initialize_with_source(db, &m, member, selected.remove(&member.id))?;
        }
        return Ok(json!({"id":m.id}));
    }
    let mut m = scoped(db, v)?;
    match op {
        "team_offline" | "team_close" | "team_remove" | "team_rename" => {
            return crate::team_lifecycle::mutate(db, &mut m, v);
        }
        "team_delete" => delete(db, &m, v)?,
        "team_answer" => return crate::questions::answer(db, &m, v),
        "team_edit" => return edit(db, &mut m, v),
        "team_permission" => return team_permission(db, &mut m, v),
        "team_launch_args" => return launch_args::update(db, &mut m, v),
        "team_layout" => {
            check_members(&m, v)?;
            crate::team_layout::update(&mut m, v, None)?;
            save(db, &m)?;
        }
        "team_add" => {
            check_members(&m, v)?;
            let member: Member = serde_json::from_value(v["member"].clone())?;
            let mode = permission(v, m.permission)?;
            crate::workspace_permission::authorize(db, v, mode)?;
            set_permission(&mut m, &member.id, mode);
            m.crew.members.push(member.clone());
            m.crew.validate()?;
            crate::team_layout::update(&mut m, v, Some(&member.id))?;
            save(db, &m)?;
            let mut selected = sources(v, std::slice::from_ref(&member))?;
            initialize_with_source(db, &m, &member, selected.remove(&member.id))?;
            event(
                db,
                &m.id,
                TEAM_NOTE,
                "",
                &format!("@{0} 已加入小队 / @{0} joined the team", member.id),
                false,
            )?;
        }
        "team_retry" | "team_online" => {
            let member = m.crew.member(required(v, "member")?)?;
            let t = current(db, &m, &member.id)?;
            if op == "team_online" {
                crate::team_lifecycle::check_online(db, &t, v)?;
            } else {
                ensure!(
                    db.query_row(
                        "SELECT status IN ('failed','exited') FROM sessions WHERE owner=?",
                        [&t.ownership],
                        |row| row.get::<_, bool>(0)
                    )?,
                    "请先核对角色状态 / Verify the role status"
                );
            }
            ensure!(
                permission(v, t.permission)? == t.permission,
                "角色权限不匹配 / Role permission mismatch"
            );
            confirm_launch(v, t.permission)?;
            ensure!(
                v.get("owner").is_none() || v["owner"] == t.ownership,
                "会话已变更 / Session changed"
            );
            let source = crate::team_lifecycle::relaunch_source(&t, v)?;
            retire(db, &t, None)?;
            initialize_with_source(db, &m, member, source)?;
            event(
                db,
                &m.id,
                TEAM_NOTE,
                "",
                &format!("重新初始化 @{0} / Initializing @{0}", member.id),
                false,
            )?;
        }
        "team_ack" => {
            let key = required(v, "message")?;
            let msg = message(db, key)?;
            ensure!(
                field(&msg, "mission") == m.id
                    && field(&msg, "task") == TEAM_NOTE
                    && matches!(field(&msg, "kind"), "message" | "native"),
                "消息不属于当前小队 / Message outside team"
            );
            let t = target(db, required(&msg, "owner")?)?;
            ensure!(
                m.crew.member(&t.member.id)?.id == field(&msg, "recipient")
                    && t.mission == m.id
                    && t.task == TEAM_NOTE
                    && t.permission == m.role_permission(&t.member.id)
                    && t.ownership == field(&msg, "owner"),
                "消息路由已变更 / Message route mismatch"
            );
            ensure!(
                db.execute(
                    "UPDATE messages SET state='cancelled' WHERE id=? AND state='uncertain'",
                    [key]
                )? == 1,
                "消息状态已变更 / Delivery changed"
            );
        }
        "team_chat" => {
            check_members(&m, v)?;
            let recipients: Vec<String> = serde_json::from_value(v["recipients"].clone())?;
            ensure!(
                (1..=64).contains(&recipients.len()),
                "请选择收件人 / Choose recipients"
            );
            let group = if recipients[0] == "*" {
                format!("broadcast:{}", id())
            } else if recipients.len() > 1 {
                format!("multi:{}", id())
            } else {
                String::new()
            };
            if v.get("native_command").is_some() || v.get("attachments").is_some() {
                crate::team_composer::submit(db, &m, v, &group, &recipients)?;
                return Ok(json!({"id":m.id}));
            }
            let body = required(v, "body")?;
            let mut seen = HashSet::new();
            for to in &recipients {
                ensure!(
                    seen.insert(to) && (to != "*" || recipients.len() == 1),
                    "收件人重复或混用 / Invalid recipients"
                );
                route(db, &m, TEAM_NOTE, "user", to, body, &group)?;
            }
        }
        _ => bail!("未知操作 / Unknown team operation"),
    }
    Ok(json!({"id":m.id}))
}

pub fn validate_route(db: &Connection, m: &Mission, t: &Target) -> Result<()> {
    let mut expected = m.crew.member(&t.member.id)?.clone();
    if expected.cwd.is_empty() {
        expected.cwd = m.project.clone();
    }
    ensure!(!m.space.is_empty() && !m.cancelled && m.tasks.is_empty()
        && t.mission==m.id && t.member==expected && t.task==TEAM_NOTE && !t.bound
        && t.permission==m.role_permission(&t.member.id)
        && db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE owner=? AND mission=? AND task=? AND member=? AND status NOT IN ('retired','closing','stopping'))",
            params![t.ownership,m.id,TEAM_NOTE,t.member.id],|r|r.get::<_,bool>(0))?,
            "角色会话归属不符 / Invalid or stale team route");
    Ok(())
}

pub(crate) fn current(db: &Connection, m: &Mission, member: &str) -> Result<Target> {
    let owner: String = db.query_row(
        "SELECT owner FROM sessions WHERE mission=? AND member=? AND task=? AND status!='retired'",
        params![m.id, member, TEAM_NOTE],
        |r| r.get(0),
    )?;
    let t = target(db, &owner)?;
    ensure!(
        t.member.id == member && t.ownership == owner,
        "角色会话已变更 / Role session changed"
    );
    validate_route(db, m, &t)?;
    Ok(t)
}

pub fn recipient(db: &Connection, m: &Mission, member: &str) -> Result<String> {
    ensure!(
        !crate::team_lifecycle::unavailable(db, m, member)?,
        "该角色已离线 / Role is offline"
    );
    let t = current(db, m, member)?;
    // A written turn holds later messages in claim(), including replies
    // from teammates. It does not prevent accepting them into the queue.
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND state='uncertain')",
            [&t.ownership],
            |r| r.get::<_, bool>(0)
        )?,
        "请先核对 @{member} 的投递 / Check the uncertain delivery first"
    );
    Ok(t.ownership)
}

/// Run after importing reports. Only a fresh post-deadline probe can open
/// manual review. A role waiting on permission may legitimately take hours.
pub fn expire_written(db: &Connection) -> Result<()> {
    let expired = list(
        db,
        "SELECT q.id FROM messages q JOIN sessions s ON s.owner=q.owner
         JOIN missions m ON m.id=q.mission
         WHERE q.state='written' AND q.due<=? AND q.task=? AND q.kind='message'
           AND m.id NOT IN (SELECT mission FROM suspended_teams)
           AND json_extract(m.doc,'$.space') IS NOT NULL
           AND (s.status IN ('failed','retired','exited') OR
                (s.checked>0 AND s.checked>=q.due AND
                 s.status NOT IN ('working','waiting_permission','waiting_input','waiting_auth','blocked')))",
        params![now(), TEAM_NOTE],
        |r| r.get::<_, String>(0),
    )?;
    for key in expired {
        db.execute(
            "UPDATE messages SET state='uncertain' WHERE id=? AND state='written'",
            [key],
        )?;
    }
    Ok(())
}

// Reconcile an interrupted initialization with a label-based probe. A lost
// launch receipt never puts the initialize request back in the queue.
pub fn recover(db: &Connection) -> Result<()> {
    // Never execute a queued interactive slash command after a restart.
    db.execute("UPDATE messages SET state='cancelled' WHERE kind='native' AND state='pending'", [])?;
    // Reconcile interrupted external stops with Core. Never repeat them.
    db.execute("UPDATE sessions SET status='disconnected',checked=0 WHERE task=? AND status IN ('closing','stopping')",[TEAM_NOTE])?;
    db.execute(
        "UPDATE sessions SET checked=0 WHERE status!='retired' AND checked<>0
        AND mission IN (SELECT id FROM missions WHERE json_extract(doc,'$.space') IS NOT NULL)",
        [],
    )?;
    let interrupted = list(
        db,
        "SELECT q.id FROM messages q JOIN missions m ON q.mission=m.id
        WHERE q.state='delivering' AND json_extract(m.doc,'$.space') IS NOT NULL",
        [],
        |r| r.get::<_, String>(0),
    )?;
    for key in interrupted {
        complete(
            db,
            &key,
            &Err(DeliveryError::Uncertain(
                "上次未收到回执，请核对终端 / Check terminal after interrupted operation".into(),
            )),
        )?;
    }
    Ok(())
}

/// Only the store owns the strong reference, shared by a team's claims.
/// Deletion cancels queued work and discards any result that returns after
/// commit. A transport call already in progress cannot be withdrawn.
#[derive(Default)]
pub struct Claim(Option<Weak<()>>);

impl Claim {
    pub fn revoked(&self) -> bool {
        self.0.as_ref().is_some_and(|team| team.strong_count() == 0)
    }
}

// Poll the live owners once per round without updating the database merely
// to advance a timer. Reset on app restart so the first round rechecks all
// saved addresses. User messages still take precedence between two probes.
#[derive(Default)]
pub struct RolePoll {
    queue: VecDeque<(String, String)>,
    next: Option<Instant>,
    active: HashMap<String, Arc<()>>,
    // A stop may be requested while the worker is outside the DB lock.
    // Discard the earlier probe even when the stop returned an error.
    probe: Option<(String, String, Arc<()>)>,
}

impl RolePoll {
    fn guard(&mut self, team: &str) -> Claim {
        Claim(Some(Arc::downgrade(
            self.active.entry(team.to_owned()).or_default(),
        )))
    }

    pub fn forget(&mut self, team: &str) {
        self.active.remove(team);
        if self.probe.as_ref().is_some_and(|p| p.0 == team) {
            self.probe = None;
        }
        self.queue.retain(|(id, _)| id != team);
    }

    pub fn retire(&mut self, owner: &str) {
        if self.probe.as_ref().is_some_and(|p| p.1 == owner) {
            self.probe = None;
        }
        self.queue.retain(|(_, id)| id != owner);
    }

    fn claim(&mut self, db: &Connection) -> Result<Option<Action>> {
        if self.queue.is_empty() {
            if self.next.is_some_and(|due| due > Instant::now()) {
                return Ok(None);
            }
            self.queue = list(
                db,
                "SELECT s.mission,s.owner FROM sessions s JOIN missions m ON s.mission=m.id
                WHERE s.task=? AND s.status NOT IN ('initializing','failed','exited','retired','offline','closed','stopping','closing')
                AND m.id NOT IN (SELECT mission FROM suspended_teams)
                AND json_extract(m.doc,'$.space') IS NOT NULL ORDER BY s.rowid",
                [TEAM_NOTE],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .into();
        }
        let owner = self.queue.pop_front();
        if self.queue.is_empty() {
            self.next = Some(Instant::now() + Duration::from_secs(5));
        }
        if let Some((mission, owner)) = owner {
            let t = target(db, &owner)?;
            validate_route(db, &load(db, &t.mission)?, &t)?;
            ensure!(
                owner == t.ownership && mission == t.mission,
                "会话归属不符 / Route mismatch"
            );
            let token = Arc::new(());
            let claim = Claim(Some(Arc::downgrade(&token)));
            self.probe = Some((mission, owner, token));
            return Ok(Some(Action::RoleProbe(t, claim)));
        }
        Ok(None)
    }
}

pub fn claim(
    db: &Connection,
    root: &Path,
    poll: &mut RolePoll,
    waiting: &[crate::bridge::Pending],
) -> Result<Option<Action>> {
    // Hooks can be waiting before the next Core status probe. Do not consume
    // a delivery attempt or write ordinary chat to that interactive prompt.
    let blocked = serde_json::to_string(&waiting.iter().map(|p| p.owner()).collect::<Vec<_>>())?;
    // Drain unavailable recipients in one batch so a group that includes a
    // failed role still reaches the rest without an idle timer per recipient.
    for _ in 0..64 {
        let row = db
            .query_row(
                "SELECT q.id,q.owner,q.kind,s.status FROM messages q
        JOIN missions m ON m.id=q.mission JOIN sessions s ON s.owner=q.owner
        WHERE q.state='pending' AND q.due<=? AND json_extract(m.doc,'$.space') IS NOT NULL
        AND m.id NOT IN (SELECT mission FROM suspended_teams)
        AND s.status!='waiting_startup'
        AND q.owner NOT IN (SELECT value FROM json_each(?))
        AND NOT EXISTS (SELECT 1 FROM messages prev WHERE prev.owner=q.owner AND prev.seq<q.seq
            AND prev.state IN ('pending','delivering','written','uncertain'))
        ORDER BY q.seq LIMIT 1",
                params![now(), blocked],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((key, owner, kind, status)) = row else {
            break;
        };
        let msg = message(db, &key)?;
        let m = load(db, required(&msg, "mission")?)?;
        let t = target(db, &owner)?;
        validate_route(db, &m, &t)?;
        ensure!(
            owner == t.ownership
                && t.member.id == field(&msg, "recipient")
                && field(&msg, "task") == TEAM_NOTE,
            "消息路由不匹配 / Note route mismatch"
        );
        let changed = db.execute(
            "UPDATE messages SET state='delivering',attempt=attempt+1,tries=tries+1
            WHERE id=? AND state='pending'",
            [&key],
        )?;
        ensure!(changed == 1, "投递状态已更改 / Delivery claim lost");
        if kind == "initialize" {
            ensure!(
                status == "initializing" && t.terminal.is_empty() && t.session.is_empty(),
                "会话已存在 / Role already initialized"
            );
            // An earlier build may have committed a launch before shutdown.
            // Never run a now-disallowed command or retry it in the worker.
            if let Err(reason) = crate::check_permission_args(&t.member, t.permission) {
                complete(db, &key, &Err(DeliveryError::Failed(reason)))?;
                continue;
            }
            return Ok(Some(Action::Initialize {
                claim: poll.guard(&m.id),
                target: t,
                key,
                spool: root.join("spool"),
            }));
        }
        let native = kind == "native";
        ensure!(native || kind == "message", "未知消息 / Unknown team message");
        if t.terminal.is_empty()
            || matches!(
                status.as_str(),
                "failed" | "exited" | "retired" | "uncertain"
            )
        {
            complete(
                db,
                &key,
                &Err(DeliveryError::Failed(
                    "角色会话不可用 / Role session unavailable".into(),
                )),
            )?;
            continue;
        }
        if native {
            let prompt = field(&msg, "body");
            if field(&msg,"sender") != "user" || !crate::team_composer::native(prompt)
                || !matches!(status.as_str(), "idle" | "done") {
                complete(db, &key, &Err(DeliveryError::Failed("命令失效或角色忙碌 / Command unavailable or role busy".into())))?;
                continue;
            }
            return Ok(Some(Action::Send {
                claim: poll.guard(&m.id), target:t, key, prompt:prompt.to_owned(), native:true,
            }));
        }
        let roster = m
            .crew
            .members
            .iter()
            .map(|p| {
                if p.display_name.is_empty() {
                    format!("@{} ({})", p.id, p.role)
                } else {
                    format!("@{} ({} · {})", p.id, p.display_name, p.role)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let prompt = crate::scheduler::team_prompt(
            root,
            &key,
            &t,
            &roster,
            required(&msg, "sender")?,
            required(&msg, "body")?,
        )?;
        return Ok(Some(Action::Send {
            claim: poll.guard(&m.id),
            target: t,
            key,
            prompt,
            native: false,
        }));
    }

    poll.claim(db)
}

// A CLI status label cannot attest that the underlying process has exited.
fn update_live(db: &Connection, t: Target, receipt: &Receipt) -> Result<()> {
    if crate::team_lifecycle::stopped(&receipt.status)
        || matches!(
            receipt.status.as_str(),
            "stopping" | "closing" | "retired" | "initializing"
        )
    {
        let mut live = receipt.clone();
        live.status = "running".into();
        return update_route(db, t, &live);
    }
    update_route(db, t, receipt)
}

/// A positive probe can reconcile a missing launch receipt. An unreachable
/// Core or a route mismatch must never be treated as proof of process exit.
pub fn probed(db: &Connection, t: &Target, result: &Result<Probe, String>) -> Result<()> {
    // Refresh an unchanged status once after a write's grace period. Ordinary
    // idle polls and long authorization waits still cause no periodic writes.
    let (previous, checked): (String, bool) = db.query_row(
        "SELECT status,checked>0 AND NOT EXISTS (
            SELECT 1 FROM messages q WHERE q.owner=s.owner AND q.state='written'
                AND q.due>s.checked AND q.due<=?)
         FROM sessions s WHERE s.owner=?",
        params![now(), t.ownership],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if matches!(
        previous.as_str(),
        "failed" | "retired" | "exited" | "offline" | "closed" | "closing" | "stopping"
    ) {
        return Ok(());
    }
    // A profile can change while Core answers this probe. Use the latest
    // descriptive fields without relaxing checks on the launch identity.
    let m = load(db, &t.mission)?;
    let mut latest = t.clone();
    copy_profile(&mut latest.member, m.crew.member(&t.member.id)?);
    let t = &latest;
    validate_route(db, &m, t)?;
    let (status, why) = match result {
        Ok(Probe::Live(receipt)) => match verify_receipt(t, receipt) {
            Ok(()) => {
                if checked
                    && previous == receipt.status
                    && t.terminal == receipt.terminal
                    && (receipt.session.is_empty() || t.session == receipt.session)
                {
                    return Ok(());
                }
                update_live(db, t.clone(), receipt)?;
                if previous == "uncertain" {
                    // Record this once, in the same transaction that resolves
                    // the missing launch receipt. Keep the earlier error event.
                    let resolved = db.execute(
                        "UPDATE messages SET state='processed',error=''
                         WHERE owner=? AND kind='initialize' AND state='uncertain'",
                        [&t.ownership],
                    )?;
                    if resolved == 1 {
                        event(
                            db,
                            &t.mission,
                            TEAM_NOTE,
                            "",
                            &format!(
                                "@{} · 已找回原角色终端 / Original role terminal recovered",
                                t.member.id
                            ),
                            false,
                        )?;
                    }
                } else if previous == "disconnected" {
                    db.execute("UPDATE messages SET error='' WHERE owner=? AND kind='initialize' AND error<>''",[&t.ownership])?;
                }
                return Ok(());
            }
            Err(e) => ("disconnected", e),
        },
        Ok(Probe::Resumable(r))
            if r.status == "exited"
                && verify_receipt(t, r).is_ok()
                && (t.terminal.is_empty() || t.terminal == r.terminal)
                && (t.session.is_empty() || t.session == r.session) =>
        {
            // The adapter found a finished terminal with this exact route.
            // Resolve the launch only. A new CLI still needs a manual retry.
            update_route(db, t.clone(), r)?;
            let why = "角色已停止，可重新初始化 / Role stopped. Initialize again";
            db.execute(
                "UPDATE messages SET state='processed',error=? WHERE owner=? AND kind='initialize'",
                [why, &t.ownership],
            )?;
            event(
                db,
                &t.mission,
                TEAM_NOTE,
                "",
                &format!("@{} · {why}", t.member.id),
                true,
            )?;
            return Ok(());
        }
        Ok(Probe::Resumable(_)) => ("disconnected", "请核对会话 / Check role session".into()),
        Ok(Probe::Missing(e)) | Err(e) => ("disconnected", e.clone()),
    };
    let status = if previous == "uncertain" {
        "uncertain"
    } else {
        status
    };
    if checked && previous == status {
        return Ok(());
    }
    db.execute(
        "UPDATE sessions SET status=?,checked=? WHERE owner=?",
        params![status, now(), t.ownership],
    )?;
    if previous != status {
        db.execute(
            "UPDATE messages SET error=? WHERE owner=? AND kind='initialize'",
            [&why, &t.ownership],
        )?;
        event(
            db,
            &t.mission,
            TEAM_NOTE,
            "",
            &format!("@{} · {why}", t.member.id),
            true,
        )?;
    }
    Ok(())
}

pub fn complete(db: &Connection, key: &str, result: &Result<Receipt, DeliveryError>) -> Result<()> {
    let msg = message(db, key)?;
    let owner = required(&msg, "owner")?;
    let t = target(db, owner)?;
    validate_route(db, &load(db, required(&msg, "mission")?)?, &t)?;
    ensure!(
        owner == t.ownership
            && field(&msg, "recipient") == t.member.id
            && field(&msg, "state") == "delivering",
        "角色会话已变更 / Role session changed"
    );
    let init = field(&msg, "kind") == "initialize";
    let attempts = msg["tries"].as_i64().unwrap_or(4);
    let (state, error) = match result {
        Ok(receipt) => {
            update_live(db, t, receipt)?;
            if !init {
                db.execute("UPDATE messages SET error='' WHERE owner=? AND kind='initialize' AND error<>''",[owner])?;
            }
            // Acknowledges terminal transport only. A response is a separate
            // event, never an implicit requirement to run another model turn.
            ("processed", "")
        }
        Err(DeliveryError::WaitingForTools | DeliveryError::Retry(_)) if msg["kind"] == "native" => {
            ("failed", "命令未执行，请核对终端 / Command not sent. Check the terminal")
        }
        Err(DeliveryError::WaitingForTools) if !init => {
            // The MCP process may have exited between the last probe and
            // delivery. Core received no input. Keep the original queue order
            // and retry budget until a fresh probe verifies readiness.
            db.execute(
                "UPDATE sessions SET status='waiting_startup' WHERE owner=?",
                [owner],
            )?;
            db.execute(
                "UPDATE messages SET state='pending',attempt=attempt-1,tries=tries-1
                 WHERE id=?",
                [key],
            )?;
            return Ok(());
        }
        Err(DeliveryError::WaitingForTools) => {
            ("failed", "无法启动小队工具 / Team tools unavailable")
        }
        Err(DeliveryError::Retry(e)) if attempts < 4 => ("pending", e.as_str()),
        Err(DeliveryError::Retry(e) | DeliveryError::Failed(e)) => ("failed", e.as_str()),
        Err(DeliveryError::UnconfirmedStart(e)) if !init && t.member.agent == "codex" => {
            ("written", e.as_str())
        }
        Err(DeliveryError::Uncertain(e) | DeliveryError::UnconfirmedStart(e)) => {
            ("uncertain", e.as_str())
        }
    };
    if init && matches!(state, "failed" | "uncertain") {
        db.execute(
            "UPDATE sessions SET status=?,checked=0 WHERE owner=?",
            [state, owner],
        )?;
        event(
            db,
            required(&msg, "mission")?,
            TEAM_NOTE,
            key,
            &format!("@{} · {error}", required(&msg, "recipient")?),
            true,
        )?;
    }
    let delay = if state == "written" {
        START_GRACE
    } else {
        1_i64 << attempts.min(6)
    };
    db.execute(
        "UPDATE messages SET state=?,error=?,due=? WHERE id=?",
        params![state, error, now() + delay, key],
    )?;
    Ok(())
}
