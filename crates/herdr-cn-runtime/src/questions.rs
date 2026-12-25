//! Structured questions share one validator with the synchronous CLI bridge.
//! Only a feed question may start a new turn. A hook must answer its caller.
use crate::{model::*, store::*, teams};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn enabled() -> bool {
    true
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Question {
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    multi: bool,
    #[serde(default = "enabled")]
    custom: bool,
}

pub(crate) fn text_ok(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= max
        && !s.chars().any(|c| {
            (c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}

fn parse(data: &Value) -> Result<Vec<Question>> {
    let qs: Vec<Question> = serde_json::from_value(data.clone())?;
    ensure!((1..=4).contains(&qs.len()), "Invalid question count");
    for (i, q) in qs.iter().enumerate() {
        ensure!(
            text_ok(&q.question, 2048)
                && q.options.len() <= 12
                && (q.custom || !q.options.is_empty())
                && !qs[..i].iter().any(|p| p.question == q.question)
                && q.options.iter().enumerate().all(|(i, v)| text_ok(v, 512)
                    && !q.options[..i].iter().any(|p| p.trim() == v.trim())),
            "问题或选项无效 / Invalid question or options"
        );
    }
    Ok(qs)
}

pub(crate) fn checked(data: &Value) -> Result<Value> {
    Ok(serde_json::to_value(parse(data)?)?)
}

// UI passes indices rather than arbitrary option text. An explicit free-form
// field is distinct from a choice even when the strings happen to match.
pub(crate) fn answers(data: &Value, response: &Value) -> Result<Vec<Vec<String>>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Selection {
        selected: Vec<usize>,
        custom: String,
    }
    let questions = parse(data)?;
    let input: Vec<Selection> = serde_json::from_value(response.clone())?;
    ensure!(
        input.len() == questions.len(),
        "请回答每个问题 / Answer all questions"
    );
    questions
        .into_iter()
        .zip(input)
        .map(|(q, a)| {
            let mut out = vec![];
            for index in a.selected {
                ensure!(
                    index < q.options.len() && !out.contains(&q.options[index]),
                    "Invalid option"
                );
                out.push(q.options[index].clone());
            }
            let value = a.custom.trim();
            if !value.is_empty() {
                ensure!(
                    q.custom && text_ok(value, 4096) && !out.iter().any(|o| o.trim() == value),
                    "自定义回答无效 / Invalid custom answer"
                );
                out.push(value.to_owned());
            }
            ensure!(
                !out.is_empty() && (q.multi || out.len() == 1),
                "请选择或输入答案 / Choose or enter a valid answer"
            );
            Ok(out)
        })
        .collect()
}

pub fn record(db: &Connection, msg: &Value, d: &Value) -> Result<()> {
    let data = if let Some(data) = d.get("questions") {
        checked(data)?
    } else {
        checked(&json!([{"question":required(d,"body")?}]))?
    };
    let owner = required(msg, "owner")?;
    if d.get("mcp_team").is_some() {
        ensure!(
            d["id"] == format!("ask:{owner}")
                && data.as_array().unwrap().len() == 1
                && d["body"] == data[0]["question"],
            "Invalid team question"
        );
    }
    post(
        db,
        Post {
            mission: required(msg, "mission")?,
            task: TEAM_NOTE,
            owner,
            kind: "team_question",
            sender: required(msg, "recipient")?,
            recipient: "user",
            body: &data.to_string(),
            reply: required(msg, "id")?,
            state: "open",
        },
    )?;
    Ok(())
}

pub fn snapshot(db: &Connection, m: &Mission, out: &mut Value) -> Result<()> {
    // Outstanding questions follow the current route across feed pagination.
    out["interactions"]=Value::Array(list(db,
        "SELECT q.id,q.sender,q.owner,q.body,q.created FROM messages q JOIN sessions s ON q.owner=s.owner
         WHERE q.mission=? AND q.task=? AND q.kind='team_question' AND q.state='open'
           AND s.member=q.sender AND s.mission=q.mission AND s.status!='retired' ORDER BY q.seq LIMIT 64",
         params![m.id,TEAM_NOTE],|r| Ok(json!({"kind":"question","id":r.get::<_,String>(0)?,
             "member":r.get::<_,String>(1)?,"owner":r.get::<_,String>(2)?,
             "questions":serde_json::from_str::<Value>(&r.get::<_,String>(3)?).unwrap_or_default(),
             "created":r.get::<_,i64>(4)?})))?);
    if let Some(feed) = out["feed"].as_array_mut() {
        for msg in feed {
            if msg["kind"] == "team_question" {
                let qs = serde_json::from_str::<Value>(field(msg, "body"))?;
                msg["kind"] = json!("question");
                msg["body"] = qs[0]["question"].clone();
            }
        }
    }
    Ok(())
}

pub fn answer(db: &Connection, m: &Mission, req: &Value) -> Result<Value> {
    let key = required(req, "request")?;
    let msg = message(db, key)?;
    let member = required(req, "member")?;
    let owner = required(req, "owner")?;
    ensure!(
        msg["mission"] == m.id
            && msg["task"] == TEAM_NOTE
            && msg["owner"] == owner
            && msg["kind"] == "team_question"
            && msg["state"] == "open"
            && msg["recipient"] == "user"
            && msg["sender"] == member
            && teams::recipient(db, m, member)? == owner,
        "问题已失效或已回答 / Question expired or already answered"
    );
    ensure!(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE owner=? AND checked>0
         AND status NOT IN ('failed','exited','retired','initializing','disconnected','uncertain'))",
        [owner], |row| row.get::<_,bool>(0))? && crate::is_local_terminal(&target(db, owner)?.terminal),
        "原角色会话暂不可用 / Original role is unavailable"
    );
    let data: Value = serde_json::from_str(required(&msg, "body")?)?;
    let replies = answers(&data, &req["answers"])?;
    let body = parse(&data)?
        .iter()
        .zip(replies)
        .map(|(q, a)| format!("{} → {}", q.question, a.join("、")))
        .collect::<Vec<_>>()
        .join("\n");
    ensure!(
        db.execute(
            "UPDATE messages SET state='answered' WHERE id=? AND state='open'",
            [key]
        )? == 1,
        "Already answered"
    );
    post(
        db,
        Post {
            mission: &m.id,
            task: TEAM_NOTE,
            owner,
            kind: "message",
            sender: "user",
            recipient: member,
            body: &body,
            reply: key,
            state: "pending",
        },
    )?;
    Ok(json!({"id":m.id}))
}
