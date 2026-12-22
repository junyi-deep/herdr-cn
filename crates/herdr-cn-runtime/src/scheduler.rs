use crate::{
    DeliveryError, Permission, Probe, Receipt, Target, Transport, inbox, model::*, store::*,
    teams::Claim,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::HashSet, path::Path};

const MAX_ATTEMPTS: i64 = 4;
const ACK_DEADLINE: i64 = 120;
const WRITE_UNCERTAIN: &str = "未收到确认，可能已执行。请先核对终端 / Unconfirmed, possibly executed. Inspect terminal before retry";

/// Commit the transition out of "delivering" before allowing any more sends.
/// A later spool report can disambiguate it; neither PTY status nor a restart can.
pub fn recover(store: &mut Store) -> Result<()> {
    let tx = store.db.transaction()?;
    crate::teams::recover(&tx)?;
    if store.teams_only {
        tx.commit()?;
        return Ok(());
    }
    mark_uncertain(&tx, true)?;
    tx.execute("UPDATE sessions SET checked=0 WHERE mission IN (SELECT id FROM missions WHERE state NOT IN ('completed','cancelled')) AND checked<>0",[])?;
    for mut m in active(&tx)? {
        let mut changed = false;
        for t in &mut m.tasks {
            if t.state.running() && t.state != State::WaitingUser && !t.owner.is_empty() {
                let prior:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND state IN ('written','received','processed'))",[&t.owner],|r|r.get(0))?;
                if prior {
                    t.block(State::Recovering, "正在核对会话 / Reconciling session");
                    changed = true;
                }
            }
        }
        if changed {
            save(&tx, &m)?;
            event(
                &tx,
                &m.id,
                "",
                "",
                "正在恢复会话 / Reconciling sessions",
                false,
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn interrupt(db: &Connection, key: &str, state: State, why: &str) -> Result<()> {
    let msg = message(db, key)?;
    let mission = field(&msg, "mission");
    let task = field(&msg, "task");
    let mut m = load(db, mission)?;
    if field(&msg, "kind") != "message"
        && let t = m.task(task)?
        && t.owner == field(&msg, "owner")
        && !t.state.is_done()
    {
        t.block(state, why);
        save(db, &m)?;
    }
    event(db, mission, task, key, why, true)
}

fn mark_uncertain(db: &Connection, crash: bool) -> Result<()> {
    let ids = list(
        db,
        "SELECT q.id FROM messages q JOIN missions m ON m.id=q.mission
         WHERE (((q.state='written' OR (q.state='received' AND q.kind='message')) AND q.due<=?)
                OR (q.state='delivering' AND ?))
           AND json_extract(m.doc,'$.space') IS NULL",
        params![now(), crash],
        |r| r.get::<_, String>(0),
    )?;
    for key in ids {
        db.execute(
            "UPDATE messages SET state='uncertain',error=? WHERE id=?",
            [WRITE_UNCERTAIN, &key],
        )?;
        interrupt(db, &key, State::Interrupted, WRITE_UNCERTAIN)?;
    }
    Ok(())
}

fn schedule(db: &Connection, m: &mut Mission) -> Result<()> {
    if m.paused.is_some() {
        return Ok(());
    }
    // An interrupted job can still be running in a live shell. Hold its
    // slot until a report, verified session, or operator decision arrives.
    let occupied = m
        .tasks
        .iter()
        .filter(|t| t.state.running() || t.state == State::Interrupted)
        .count();
    let mut slots = m.limit.saturating_sub(occupied);
    let ready: HashSet<_> = m
        .tasks
        .iter()
        .filter(|t| t.state.is_done())
        .map(|t| t.id.clone())
        .collect();
    let mut changed = false;
    for i in 0..m.tasks.len() {
        let t = &m.tasks[i];
        if t.state.running()
            && !matches!(t.state, State::WaitingUser | State::Recovering)
            && now() - t.started >= t.timeout
        {
            let why =
                "任务超时，请检查原终端后再重试 / Timed out. Inspect prior terminal before retry";
            event(db, &m.id, &t.id, &t.dispatch, why, true)?;
            db.execute("UPDATE messages SET state=CASE WHEN state='pending' THEN 'failed' ELSE 'uncertain' END,error=? WHERE owner=? AND state IN ('pending','written','received') AND kind!='message'",[why,&t.owner])?;
            m.tasks[i].block(State::Interrupted, why);
            changed = true;
            continue;
        }
        if t.state != State::Queued {
            continue;
        }
        let unmet = t
            .depends
            .iter()
            .filter(|d| !ready.contains(*d))
            .cloned()
            .collect::<Vec<_>>();
        let reason = if !unmet.is_empty() {
            format!("等待依赖 / Waiting for {}", unmet.join(", "))
        } else if slots == 0 {
            "等待并发空位 / Waiting for a free slot".into()
        } else {
            String::new()
        };
        if !reason.is_empty() {
            if reason != t.reason {
                m.tasks[i].reason = reason;
                changed = true;
            }
            continue;
        }
        let owner = if t.owner.is_empty() {
            new_route(db, m, &t.id, &t.active, "", "")?
        } else {
            t.owner.clone()
        };
        let kind = if t.stage == "review" {
            "review"
        } else {
            "dispatch"
        };
        let body = task_description(m, t)?;
        let key = post(
            db,
            Post {
                mission: &m.id,
                task: &t.id,
                owner: &owner,
                kind,
                sender: "system",
                recipient: &t.active,
                body: &body,
                reply: "",
                state: "pending",
            },
        )?;
        let t = &mut m.tasks[i];
        t.owner = owner;
        t.started = now();
        t.dispatch = key;
        t.attempt += 1;
        t.block(t.waiting(), "");
        changed = true;
        slots -= 1;
    }
    if changed {
        save(db, m)?;
    }
    Ok(())
}

fn task_description(m: &Mission, t: &Task) -> Result<String> {
    let member = m.crew.member(&t.active)?;
    let mut body = format!(
        "Mission {} — {}\nContext: {}\nAcceptance: {}\nTeam: {}\nYou are {} ({}) {}\n{}\nTask {} [{}]: {}",
        m.id,
        m.goal,
        m.context,
        m.criteria,
        m.crew
            .members
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        t.active,
        member.role,
        member.duty,
        member.prompt,
        t.id,
        t.stage,
        t.title
    );
    for dep in m.tasks.iter().filter(|x| t.depends.contains(&x.id)) {
        body.push_str(&format!(
            "\nDependency {} ({:?}): {}\nArtifacts: {}\nChecks: {}",
            dep.id, dep.state, dep.result, dep.artifacts, dep.verification
        ));
    }
    if !t.result.is_empty() {
        body.push_str(&format!(
            "\nPrior result: {}\nArtifacts: {}\nChecks: {}\nReview: {}",
            t.result, t.artifacts, t.verification, t.feedback
        ));
    }
    Ok(body)
}

pub enum Action {
    Initialize {
        claim: Claim,
        target: Target,
        key: String,
        spool: std::path::PathBuf,
    },
    RoleProbe(Target, Claim),
    Send {
        claim: Claim,
        target: Target,
        key: String,
        prompt: String,
        native: bool,
    },
    Probe {
        target: Target,
        explicit: bool,
        resume: bool,
    },
}

fn quote(path: &Path) -> String {
    if cfg!(windows) {
        format!("'{}'", path.display().to_string().replace('\'', "''"))
    } else {
        format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
    }
}

fn report_command(root: &Path, key: &str) -> Result<String> {
    let helper = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "herdr-cn-report.exe"
    } else {
        "herdr-cn-report"
    });
    let executable = if cfg!(windows) { "& " } else { "" };
    Ok(format!(
        "{executable}{} --spool {} --message {key}",
        quote(&helper),
        quote(&root.join("spool"))
    ))
}

// Older editors copied the handle into duty. Preserve only distinct legacy
// instructions without duplicating the handle, label, role or prompt.
fn team_instructions(member: &crate::Member) -> std::borrow::Cow<'_, str> {
    let duty = member.duty.trim();
    if duty.is_empty()
        || [
            &member.id,
            &member.display_name,
            &member.role,
            &member.prompt,
        ]
        .iter()
        .any(|text| text.trim() == duty)
    {
        member.prompt.as_str().into()
    } else if member.prompt.is_empty() {
        duty.into()
    } else {
        format!("{duty}\n{}", member.prompt).into()
    }
}

pub fn team_prompt(
    root: &Path,
    key: &str,
    t: &Target,
    roster: &str,
    from: &str,
    body: &str,
) -> Result<String> {
    let member = &t.member;
    let instructions = team_instructions(member);
    // On Windows the Codex TUI can discard raw LF and tab characters when
    // burst detection is off. Preserve line boundaries in a single input.
    let single_line = cfg!(windows) && member.agent == "codex";
    let context = if single_line {
        let data = serde_json::json!({
            "member": member.id, "role": member.role,
            "instructions": instructions, "team": roster, "from": from, "body": body,
        });
        format!("You are @{}. Team message (JSON): {data}", member.id)
    } else {
        format!(
            "You are @{} ({}).\n{instructions}\nYour team: {roster}.\nFrom @{from}:\n{body}\n",
            member.id, member.role
        )
    };
    let (reply, guidance) = team_reply(root, key, t, from)?;
    let prompt = if single_line {
        format!("{context} {guidance} {reply}").replace(['\n', '\t'], " ")
    } else {
        format!("{context}\n{reply}\n{guidance}")
    };
    Ok(prompt
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect())
}

fn team_reply(root: &Path, key: &str, t: &Target, from: &str) -> Result<(String, &'static str)> {
    let member = &t.member;
    if t.permission != Permission::Inherit {
        let tool = if member.agent == "codex" {
            "mcp__herdr_team__send_message or herdr_team.send_message"
        } else {
            "mcp__herdr_team__send_message"
        };
        let action = if from == "user" {
            "Send your answer to the user. Also message each teammate the user asks you to contact directly."
        } else {
            "Respond only if requested or needed. Do not echo messages or acknowledge acknowledgements."
        };
        return Ok((
            format!(
                "{action} For all replies and handoffs use only the herdr_team MCP tool ({tool}). \
                 Pass exactly three arguments: message_id=\"{key}\" (this incoming message), \
                 to=\"user\" or the exact teammate ID without @, and body (plain text). \
                 When you need user input or a decision, use herdr_team.ask_user instead: \
                 message_id=\"{key}\", question, options (short strings), multi (boolean), custom (boolean). \
                 Ask once then wait for a new message. Never use a question as permission to run a tool."
            ),
            "Send at most once per recipient for this incoming message. Avoid automatic reply loops. \
             Never use the shell to send messages. If the tool fails, do not claim delivery. Do not include credentials.",
        ));
    }

    let command = report_command(root, key)?;
    let shell = if cfg!(windows) { " in PowerShell" } else { "" };
    let reply = if member.agent == "codex" && from == "user" {
        format!(
            "Send your answer once to the shared activity feed using the shell tool{shell}. \
            A terminal answer alone will not reach the feed. Replace 'text' with your answer. \
            Request approval if needed. If blocked, do not claim delivery. \
            Keep --id for this reply only. Omit --id for questions or messages to teammates.\n\
            {command} --route {} --member {} --id reply-{key} message 'text' --to user",
            t.ownership, member.id
        )
    } else {
        format!(
            "Reply on the shared activity feed by running{shell}:\n\
            {command} --route {} --member {} message 'text' --to user",
            t.ownership, member.id
        )
    };
    let guidance = "To collaborate, replace the recipient with '@member' or '*' for everyone else. \
        To ask the human, replace message and its arguments with question 'text'. \
        Avoid automatic reply loops. Do not include credentials.";
    Ok((reply, guidance))
}

fn prompt(root: &Path, key: &str, body: &str, kind: &str) -> Result<String> {
    let command = report_command(root, key)?;
    let shell = if cfg!(windows) { " in PowerShell" } else { "" };
    // Never paste control sequences from a report, prompt or generated artifact into the TUI.
    let body: String = body
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let instructions = match kind {
        "message" => {
            "This is a team note only. Acknowledge with processed. Do not use this ID to submit a task result."
        }
        "review" => {
            "Independently check the artifacts and acceptance criteria. Use approve 'summary' --verification 'checks and results' or changes 'required changes'."
        }
        "answer" => {
            "This is an answer to your question. Continue your original assignment. Submit the final result or review using this message ID."
        }
        _ => {
            "Use result 'summary' --artifacts 'paths or commits' --verification 'checks and results' only after meeting the acceptance criteria."
        }
    };
    Ok(format!(
        "{}\n\n[herdr-cn {kind}] First run this exact command{shell} to confirm receipt:\n{command} received\nFor subsequent reports replace received with progress 'text', question 'text' (then wait), message 'text' --to 'member or *', or error 'reason'. Use --id UNIQUE_EVENT_ID for idempotent retries of one event. {instructions} Do not include secrets.",
        body
    ))
}

/// Only row identities cross the SQLite/transport boundary. Every send is
/// claimed durably before execution, and all checks are repeated on completion.
pub fn prepare(store: &mut Store, tick: bool) -> Result<Option<Action>> {
    if store.updating || store.switching {
        return Ok(None);
    }
    if tick {
        inbox::import(&mut store.db, &store.root)?;
    }
    let tx = store.db.transaction()?;
    if tick {
        crate::teams::expire_written(&tx)?;
    }
    if tick && !store.teams_only {
        mark_uncertain(&tx, false)?;
        for mut m in active(&tx)? {
            schedule(&tx, &mut m)?;
        }
    }
    let mut action = if crate::team_mode::enabled(&tx)? {
        crate::teams::claim(&tx, &store.root, &mut store.role_poll, &store.waiting)?
    } else {
        None
    };
    if action.is_none() && !store.teams_only {
        action = claim(&tx, &store.root)?;
    }
    tx.commit()?;
    Ok(action)
}

fn claim(db: &Connection, root: &Path) -> Result<Option<Action>> {
    let key = db
        .query_row(
            "SELECT q.id FROM messages q JOIN missions m ON q.mission=m.id
        WHERE q.state='pending' AND q.due<=? AND m.state!='cancelled' AND json_extract(m.doc,'$.space') IS NULL
        AND (m.state!='paused' OR (q.task=?2 AND q.kind='message' AND json_array_length(m.doc,'$.tasks')=0))
        AND (q.task!=?2 OR NOT EXISTS(SELECT 1 FROM messages prev WHERE prev.owner=q.owner AND prev.seq<q.seq
            AND prev.state IN ('pending','delivering','written','received','uncertain')))
        ORDER BY q.seq LIMIT 1",
            params![now(),TEAM_NOTE],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    if let Some(key) = key {
        let msg = message(db, &key)?;
        let t = target(db, required(&msg, "owner")?)?;
        if t.bound {
            // A process crash may leave the manual association incomplete.
            // Never acquire a recycled tN just because its old number matches.
            let mut verified = t.clone();
            verified.bound = false;
            db.execute(
                "UPDATE sessions SET target=? WHERE owner=?",
                params![serde_json::to_string(&verified)?, t.ownership],
            )?;
        }
        let body = field(&msg, "body");
        let kind = field(&msg, "kind");
        let labelled = if kind == "message" {
            ensure!(
                t.mission == field(&msg, "mission")
                    && t.member.id == field(&msg, "recipient")
                    && t.ownership == field(&msg, "owner"),
                "消息路由不匹配 / Note route mismatch"
            );
            let from = field(&msg, "sender");
            if field(&msg, "task") == TEAM_NOTE {
                format!(
                    "You are @{} ({})\n{}\nFrom {from}\n{body}",
                    t.member.id,
                    t.member.role,
                    team_instructions(&t.member)
                )
            } else {
                format!("From {from} · {}\n{body}", field(&msg, "task"))
            }
        } else if kind == "answer" {
            let q = message(db, field(&msg, "reply_to"))?;
            format!("Question: {}\nAnswer: {body}", field(&q, "body"))
        } else {
            body.into()
        };
        let prompt = prompt(root, &key, &labelled, kind)?;
        let rows=db.execute("UPDATE messages SET state='delivering',attempt=attempt+1,tries=tries+1 WHERE id=? AND state='pending'",[&key])?;
        ensure!(rows == 1, "投递所有权冲突 / Delivery claim lost");
        event(
            db,
            &t.mission,
            field(&msg, "task"),
            &key,
            "开始投递 / Delivery started",
            false,
        )?;
        return Ok(Some(Action::Send {
            claim: Claim::default(),
            target: t,
            key,
            prompt,
            native: false,
        }));
    }
    let row=db.query_row("SELECT s.owner,s.reconnect,m.state,s.checked FROM sessions s JOIN missions m ON s.mission=m.id
        WHERE s.reconnect=1 OR (m.state NOT IN ('completed','cancelled') AND s.checked<=? AND
            EXISTS(SELECT 1 FROM json_each(m.doc,'$.tasks') t WHERE json_extract(t.value,'$.owner')=s.owner
              AND json_extract(t.value,'$.state') IN ('running','waiting_user','waiting_agent','waiting_review','recovering','interrupted')
              AND (s.status!='new' OR json_extract(t.value,'$.state')='interrupted'
                   OR EXISTS(SELECT 1 FROM messages WHERE owner=s.owner AND state IN ('received','written','processed')))))
        ORDER BY s.reconnect DESC,s.checked LIMIT 1",[now()-5],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?))).optional()?;
    if let Some((owner, explicit, state, checked)) = row {
        let target = target(db, &owner)?;
        let task_state = load(db, &target.mission)?.task(&target.task)?.state;
        let resume = explicit
            || state != "paused"
                && (task_state == State::Recovering
                    || (task_state == State::WaitingUser && checked == 0));
        db.execute(
            "UPDATE sessions SET checked=?,reconnect=0 WHERE owner=?",
            params![now(), owner],
        )?;
        return Ok(Some(Action::Probe {
            target,
            explicit,
            resume,
        }));
    }
    Ok(None)
}

pub enum Outcome {
    Discarded,
    RoleStatus(Box<Target>, Result<Probe, String>, Claim),
    Delivery(String, Result<Receipt, DeliveryError>, Claim),
    Status(Box<Target>, bool, Result<Receipt, String>),
}

impl Action {
    pub fn run(self, transport: &mut impl Transport) -> Outcome {
        match self {
            Self::RoleProbe(_, claim)
            | Self::Initialize { claim, .. }
            | Self::Send { claim, .. }
                if claim.revoked() =>
            {
                Outcome::Discarded
            }
            Self::RoleProbe(target, claim) => {
                let result = transport.probe(&target);
                Outcome::RoleStatus(Box::new(target), result, claim)
            }
            Self::Initialize {
                target,
                key,
                spool,
                claim,
            } => {
                let result = transport.initialize(&target, &key, &spool).and_then(|r| {
                    verify_receipt(&target, &r).map_err(DeliveryError::Uncertain)?;
                    Ok(r)
                });
                Outcome::Delivery(key, result, claim)
            }
            Self::Send {
                mut target,
                key,
                prompt,
                claim,
                native,
            } => {
                let ready = if !target.terminal.is_empty() || !target.session.is_empty() {
                    match transport.probe(&target) {
                        Ok(Probe::Live(r)) => verify_receipt(&target, &r)
                            .map_err(DeliveryError::Failed)
                            .and_then(|()| {
                                if native && (r.terminal != target.terminal || !matches!(r.status.as_str(), "idle" | "done")) {
                                    return Err(DeliveryError::Failed("角色状态或会话已变更 / Role state or terminal changed".into()));
                                }
                                if target.task == TEAM_NOTE && r.status == "waiting_startup" {
                                    return Err(DeliveryError::WaitingForTools);
                                }
                                target.bound = false;
                                target.terminal = r.terminal;
                                if !r.session.is_empty() {
                                    target.session = r.session;
                                }
                                Ok(())
                            }),
                        Ok(Probe::Missing(why)) => Err(DeliveryError::Failed(why)),
                        Ok(Probe::Resumable(_)) => Err(DeliveryError::Failed(
                            "请恢复会话后重试 / Reconnect before retrying delivery".into(),
                        )),
                        Err(why) => Err(DeliveryError::Retry(why)),
                    }
                } else {
                    Ok(())
                };
                // The team may have been deleted while the probe was blocked.
                if claim.revoked() {
                    return Outcome::Discarded;
                }
                Outcome::Delivery(
                    key,
                    ready
                        .and_then(|()| if native {
                            transport.native_command(&target, &prompt)
                        } else {
                            transport.deliver(&target, &prompt)
                        })
                        .and_then(|r| {
                            verify_receipt(&target, &r).map_err(DeliveryError::Uncertain)?;
                            Ok(r)
                        }),
                    claim,
                )
            }
            Self::Probe {
                target,
                explicit,
                resume,
            } => {
                let result = match transport.probe(&target) {
                    Ok(Probe::Live(r)) => Ok(r),
                    Ok(Probe::Resumable(r)) if resume => {
                        if target.session.is_empty() || r.session != target.session {
                            Err("恢复标识缺失或不匹配 / Resume ID missing or mismatched".into())
                        } else {
                            transport.reconnect(&target)
                        }
                    }
                    Ok(Probe::Resumable(_)) => {
                        Err("会话可恢复，请重新连接 / Session can be resumed. Reconnect".into())
                    }
                    Ok(Probe::Missing(why)) | Err(why) => Err(why),
                };
                let result = result.and_then(|r| {
                    verify_receipt(&target, &r)?;
                    Ok(r)
                });
                Outcome::Status(Box::new(target), explicit, result)
            }
        }
    }
}

pub(crate) fn verify_receipt(t: &Target, r: &Receipt) -> Result<(), String> {
    if !crate::is_local_terminal(&r.terminal) {
        return Err("终端回执缺少本机地址 / Missing local terminal in receipt".into());
    }
    if t.source.as_ref().is_some_and(|source| match source.mode {
        crate::SourceMode::Resume => r.session != source.id,
        crate::SourceMode::Fork => r.session == source.id,
    }) || (!t.session.is_empty() && !r.session.is_empty() && t.session != r.session)
    {
        return Err("会话标识冲突 / Session mismatch".into());
    }
    Ok(())
}

pub(crate) fn update_route(db: &Connection, mut t: Target, r: &Receipt) -> Result<()> {
    t.terminal = r.terminal.clone();
    if !r.session.is_empty() {
        t.session = r.session.clone();
    }
    db.execute(
        "UPDATE sessions SET target=?,status=?,checked=? WHERE owner=?",
        params![serde_json::to_string(&t)?, r.status, now(), t.ownership],
    )?;
    Ok(())
}

impl Outcome {
    pub fn commit(&self, db: &mut Connection) -> Result<()> {
        let tx = db.transaction()?;
        match self {
            Self::Discarded => return Ok(()),
            Self::RoleStatus(_, _, claim) | Self::Delivery(_, _, claim) if claim.revoked() => {
                return Ok(());
            }
            Self::RoleStatus(t, result, _) => crate::teams::probed(&tx, t, result)?,
            Self::Delivery(key, result, _) => record_delivery(&tx, key, result)?,
            Self::Status(t, explicit, result) => record_probe(&tx, t, *explicit, result)?,
        }
        tx.commit()?;
        Ok(())
    }
}

fn record_delivery(
    db: &Connection,
    key: &str,
    result: &Result<Receipt, DeliveryError>,
) -> Result<()> {
    let msg = message(db, key)?;
    let mission = field(&msg, "mission");
    let task = field(&msg, "task");
    if task == TEAM_NOTE && !load(db, mission)?.space.is_empty() {
        return crate::teams::complete(db, key, result);
    }
    let t = target(db, required(&msg, "owner")?)?;
    if field(&msg, "state") != "delivering" {
        if let Ok(r) = result {
            update_route(db, t, r)?;
        }
        event(
            db,
            mission,
            task,
            key,
            "任务已取消，仍需核对在途操作 / Cancelled during delivery. Check for side effects",
            true,
        )?;
        return Ok(());
    }
    match result {
        Ok(receipt) => {
            update_route(db, t, receipt)?;
            db.execute(
                "UPDATE messages SET state='written',error='',due=? WHERE id=?",
                params![now() + ACK_DEADLINE, key],
            )?;
            event(
                db,
                mission,
                task,
                key,
                "已写入终端，等待确认 / Written to terminal. Awaiting receipt",
                false,
            )?;
        }
        Err(err) => {
            let attempt = msg["tries"].as_i64().unwrap_or(MAX_ATTEMPTS);
            let (state, why): (&str, &str) = match err {
                DeliveryError::WaitingForTools => ("failed", "Unexpected team tool wait"),
                DeliveryError::Retry(e) if attempt < MAX_ATTEMPTS => ("pending", e),
                DeliveryError::Retry(e) | DeliveryError::Failed(e) => ("failed", e),
                DeliveryError::Uncertain(e) | DeliveryError::UnconfirmedStart(e) => {
                    ("uncertain", e)
                }
            };
            db.execute(
                "UPDATE messages SET state=?,error=?,due=? WHERE id=?",
                params![state, why, now() + (1_i64 << attempt.min(6)), key],
            )?;
            if state == "pending" {
                event(
                    db,
                    mission,
                    task,
                    key,
                    &format!("等待重试 / Backoff {attempt}: {why}"),
                    true,
                )?;
            } else {
                interrupt(
                    db,
                    key,
                    if state == "failed" {
                        State::Failed
                    } else {
                        State::Interrupted
                    },
                    why,
                )?;
            }
        }
    }
    Ok(())
}

fn record_probe(
    db: &Connection,
    target: &Target,
    explicit: bool,
    result: &Result<Receipt, String>,
) -> Result<()> {
    let mut m = load(db, &target.mission)?;
    let t = m.task(&target.task)?;
    if t.owner != target.ownership || t.state.is_done() {
        return Ok(());
    }
    let previous: String = db.query_row(
        "SELECT status FROM sessions WHERE owner=?",
        [&t.owner],
        |r| r.get(0),
    )?;
    match result {
        Ok(r) => {
            update_route(db, target.clone(), r)?;
            if previous == "disconnected" || explicit || t.state == State::Recovering {
                let unresolved:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND kind!='message' AND state IN ('uncertain','failed','cancelled'))",[&t.owner],|r|r.get(0))?;
                if !unresolved
                    && t.state != State::WaitingUser
                    && (t.state == State::Recovering || t.state == State::Interrupted)
                {
                    let received: bool = db.query_row(
                        "SELECT state IN ('received','processed') FROM messages WHERE id=?",
                        [&t.dispatch],
                        |r| r.get(0),
                    )?;
                    let state = if received && t.stage == "work" {
                        State::Running
                    } else {
                        t.waiting()
                    };
                    t.block(state, "");
                }
                event(
                    db,
                    &target.mission,
                    &t.id,
                    &t.dispatch,
                    "会话已核对，未重复派发 / Session verified without replay",
                    false,
                )?;
                save(db, &m)?;
            }
        }
        Err(why) => {
            db.execute(
                "UPDATE sessions SET status='disconnected' WHERE owner=?",
                [&t.owner],
            )?;
            if previous != "disconnected" || explicit || t.state == State::Recovering {
                if t.state.running() && t.state != State::WaitingUser {
                    t.block(State::Interrupted, why);
                }
                event(db, &target.mission, &t.id, &t.dispatch, why, true)?;
                save(db, &m)?;
            }
        }
    }
    Ok(())
}
