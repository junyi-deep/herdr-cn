//! Workspace team read models. Keep the native terminal projection independent
//! of the mod's template catalog, workspace settings and paginated activity.
use crate::{
    Runtime, STOPPED, bridge, diagnostic,
    model::{Mission, field, required},
    questions,
    store::{Store, TEAM_NOTE, list, message_row, templates},
    team_lifecycle, team_mode, teams,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Row, params};
use serde_json::{Value, json};

impl Runtime {
    /// Host-only read for layout, routes and native pane operations. Use the
    /// same team_snapshot scope as request(). No JSON operation grants this
    /// view to other mods. A result must never replace a fresh write guard.
    pub fn team_overview(&self, request: &Value) -> Result<Value, String> {
        let shared = &self.0.shared;
        let guard = shared.lock()?;
        if shared.stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        overview(guard.as_ref().ok_or(STOPPED)?, request).map_err(diagnostic)
    }
}

pub(crate) fn overview(store: &Store, req: &Value) -> Result<Value> {
    ensure!(
        req["op"] == "team_snapshot" && req.get("mission").is_none(),
        "请使用工作区小队 / Use workspace teams"
    );
    ensure!(!store.switching, team_mode::PAUSED);
    // scoped always checks enabled, suspended, id, space and project.
    let team = teams::scoped(&store.db, req)?;
    let mut out = projection(&store.db, &team, &store.diagnostic)?;
    bridge::snapshot(store, &mut out);
    Ok(out)
}

pub(crate) fn read(db: &Connection, req: &Value, diagnostic: &str) -> Result<Value> {
    let mut out = match required(req, "op")? {
        "templates" => json!({"diagnostic":diagnostic}),
        "teams" => {
            let mut out = json!({"diagnostic":diagnostic});
            out["teams"] = Value::Array(list(
                db,
                "SELECT id,json_extract(doc,'$.goal'),json_extract(doc,'$.project'),created
                   FROM missions WHERE json_extract(doc,'$.space')=?1 AND state='paused'
                   AND id NOT IN (SELECT mission FROM suspended_teams)
                   AND (?2='' OR json_extract(doc,'$.project')=?2) ORDER BY rowid DESC",
                params![required(req, "space")?, field(req, "project")],
                |r| {
                    Ok(
                        json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,
                    "space":req["space"],"project":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?}),
                    )
                },
            )?);
            out
        }
        "team_snapshot" => {
            let team = teams::scoped(db, req)?;
            let mut out = projection(db, &team, diagnostic)?;
            activity(db, &team, req, &mut out)?;
            out
        }
        _ => anyhow::bail!("未知操作 / Unknown team operation"),
    };
    out["crews"] = Value::Array(templates(db)?);
    Ok(out)
}

// An owner is allocated exactly once, together with its initialize
// intent. A retry creates a new owner. Stop at that owner's initialization
// record instead of joining and filtering every message for every role.
pub(crate) const CONVERSATIONS: &str =
    "SELECT s.member,s.status,s.owner,json_extract(s.target,'$.terminal'),
                json_extract(s.target,'$.session'),q.error,s.checked,
                COALESCE(json_extract(s.target,'$.permission'),'inherit'),
                COALESCE(json_extract(s.target,'$.source.mode'),'')
           FROM sessions s JOIN messages q ON q.seq=(
               SELECT init.seq FROM messages init
               WHERE init.owner=s.owner AND init.kind='initialize' LIMIT 1)
          WHERE s.mission=? AND s.task=? AND s.status!='retired'
            AND q.mission=s.mission AND q.task=s.task ORDER BY s.rowid";

fn projection(db: &Connection, m: &Mission, diagnostic: &str) -> Result<Value> {
    let mut out = json!({
        "diagnostic":diagnostic,
        "team":{"id":m.id,"name":m.goal,"space":m.space,"project":m.project,
            "permission":m.permission,"crew":m.crew,"layout":m.team_layout,
            "tab_names":m.tab_names,"created":m.created}
    });
    out["conversations"] = Value::Array(list(
        db,
        CONVERSATIONS,
        params![m.id, TEAM_NOTE],
        conversation,
    )?);
    Ok(out)
}

fn conversation(row: &Row<'_>) -> rusqlite::Result<Value> {
    let status: String = row.get(1)?;
    let terminal: String = row.get(3)?;
    let session: String = row.get(4)?;
    let ready = team_lifecycle::ready(&status);
    // After restart a saved terminal number is not evidence of ownership.
    let checked = row.get::<_, i64>(6)? > 0;
    let stopped = team_lifecycle::stopped(&status);
    let needs_new = stopped
        && !terminal.is_empty()
        && session.is_empty()
        && row.get::<_, String>(8)? != "resume";
    Ok(json!({
        "member":row.get::<_,String>(0)?,"owner":row.get::<_,String>(2)?,
        "permission":row.get::<_,String>(7)?,
        "terminal":if ready && checked {terminal.as_str()} else {""},
        "session":session,"error":row.get::<_,String>(5)?,
        "status":if ready && !checked {"initializing"} else {team_lifecycle::display(&status)},
        "closed":status=="closed","needs_new":needs_new,"retryable":stopped
    }))
}

fn activity(db: &Connection, m: &Mission, req: &Value, out: &mut Value) -> Result<()> {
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
    questions::snapshot(db, m, out)
}
