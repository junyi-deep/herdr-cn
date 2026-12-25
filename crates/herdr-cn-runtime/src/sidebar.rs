//! Read-only navigation projection. Never return a prompt, command, message,
//! approval payload or CLI session key to a workspace or agent list.
use crate::{
    bridge,
    model::{field, required},
    store::{Store, TEAM_NOTE},
};
use anyhow::Result;
use rusqlite::params;
use serde_json::{Value, json};

pub fn teams(store: &Store, req: &Value) -> Result<Value> {
    let space = required(req, "space")?;
    let project = field(req, "project");
    // Walk members in template order (a retry changes session row order).
    // LEFT JOIN keeps empty teams and not-yet-initialized roles visible.
    let mut query = store.db.prepare_cached(
        "SELECT m.id,json_extract(m.doc,'$.goal'),json_extract(m.doc,'$.project'),
                json_extract(c.value,'$.id'),json_extract(c.value,'$.display_name'),
                json_extract(c.value,'$.role'),json_extract(c.value,'$.avatar'),
                json_extract(c.value,'$.agent'),s.owner,s.status,s.checked,
                json_extract(s.target,'$.terminal'),
                EXISTS(SELECT 1 FROM messages q WHERE q.owner=s.owner AND q.state='open'
                       AND q.kind='team_question' AND q.mission=m.id AND q.sender=s.member AND q.task=?3)
           FROM missions m LEFT JOIN json_each(m.doc,'$.crew.members') c
           LEFT JOIN sessions s ON s.mission=m.id AND s.member=json_extract(c.value,'$.id')
                    AND s.task=?3 AND s.status!='retired'
          WHERE m.state='paused' AND json_extract(m.doc,'$.space')=?1
            AND m.id NOT IN (SELECT mission FROM suspended_teams)
            AND (?2='' OR json_extract(m.doc,'$.project')=?2)
          ORDER BY m.rowid DESC,c.key",
    )?;
    let mut rows = query.query(params![space, project, TEAM_NOTE])?;
    let mut teams = Vec::<Value>::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if teams.last().is_none_or(|v| v["id"] != id) {
            teams.push(json!({"space":space,"project":row.get::<_,String>(2)?,
                "id":id,"name":row.get::<_,String>(1)?,"roles":[]}));
            if req["delete_review"] == id {
                let team = teams.last_mut().unwrap();
                team["tool_owners"] = json!(crate::teams::tool_owners(&store.db, &id)?);
                // An older permission change could retire a route but leave
                // the CLI in a regular tab. Never authorize a kill on it.
                team["prior_tools"] = json!(store.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE mission=? AND task=?
                     AND status='retired' AND json_extract(target,'$.terminal')!=''
                     AND json_extract(target,'$.permission') IN ('collaboration','full'))",
                    params![id, TEAM_NOTE],
                    |row| row.get::<_, bool>(0),
                )?);
            }
        }
        let Some(member) = row.get::<_, Option<String>>(3)? else {
            continue;
        };
        let text = |index: usize| {
            row.get::<_, Option<String>>(index)
                .map(Option::unwrap_or_default)
        };
        let status = text(9)?;
        let checked = row.get::<_, Option<i64>>(10)?.unwrap_or(0) > 0;
        let ready = crate::team_lifecycle::ready(&status);
        let terminal = text(11)?;
        let visible = ready && checked && crate::is_local_terminal(&terminal);
        let display = if status.is_empty() || (ready && !visible) {
            "initializing"
        } else if visible && row.get::<_, bool>(12)? {
            "waiting_input"
        } else {
            crate::team_lifecycle::display(&status)
        };
        teams.last_mut().unwrap()["roles"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "member":member,"display_name":text(4)?,"role":text(5)?,"avatar":text(6)?,
                "agent":text(7)?,"owner":text(8)?,"status":display,"closed":status=="closed",
                "terminal":if visible {terminal.as_str()} else {""}
            }));
    }
    // Use the same live hook identity and expiry checks as the activity view.
    if !store.waiting.is_empty() {
        for team in &mut teams {
            let mut snapshot = json!({"team":{"id":team["id"]}});
            snapshot["conversations"] = team["roles"].take();
            bridge::snapshot(store, &mut snapshot);
            team["roles"] = snapshot["conversations"].take();
        }
    }
    let mut out = json!({});
    out["teams"] = Value::Array(teams);
    Ok(out)
}
