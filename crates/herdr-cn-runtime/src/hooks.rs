//! Synchronous native CLI hooks. No text is read from the PTY. A missing
//! decision is an empty hook result, leaving the CLI's normal UI in control.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const MAX_INPUT: usize = 128 * 1024;
const WAIT: Duration = Duration::from_secs(90);

pub fn run(agent: Option<&str>) -> Result<()> {
    // Never echo the input, the endpoint or an error from the bridge to the
    // model. This also covers process shutdown, timeout and stale identities.
    let output = respond(agent).unwrap_or_else(|_| json!({}));
    writeln!(io::stdout().lock(), "{output}")?;
    Ok(())
}

fn respond(agent: Option<&str>) -> Result<Value> {
    let agent = agent.context("Missing CLI")?;
    ensure!(matches!(agent, "claude" | "codex") && env::var("HERDR_CN_AGENT")? == agent);
    let spool = PathBuf::from(env::var_os("HERDR_CN_SPOOL").context("Missing spool")?);
    let team = env::var("HERDR_CN_TEAM")?;
    let owner = env::var("HERDR_CN_ROUTE")?;
    let member = env::var("HERDR_CN_MEMBER")?;
    ensure!(spool.is_absolute() && spool.ends_with("spool") && spool.is_dir());
    Uuid::parse_str(&team)?;
    Uuid::parse_str(&owner)?;
    let mut data = Vec::new();
    io::stdin()
        .take(MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_INPUT);
    handle(agent, &serde_json::from_slice(&data)?, |session, card| {
        crate::interact(&spool, &team, &owner, &member, agent, session, card, WAIT)
    })
}

// A decision must cover the complete input as displayed. Ambiguous controls,
// likely credentials and oversized input stay exclusively in the terminal.
fn visible(text: &str, max: usize) -> bool {
    if text.trim().is_empty()
        || text.len() > max
        || text.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}')
        })
    {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    ![
        "token",
        "secret",
        "password",
        "passwd",
        "passphrase",
        "credential",
        "api-key",
        "api_key",
        "apikey",
        "authorization",
        "bearer ",
        "cookie",
        "private key",
        "private_key",
        "access_key",
        "x-auth",
        "proxy-user",
        "--user ",
        "ghp_",
        "github_pat_",
        "gho_",
        "akia",
        "xoxb-",
        "xoxp-",
        "密钥",
        "密码",
        "令牌",
        "凭证",
        "口令",
        ".env",
        "-encodedcommand",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        && !lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| word.starts_with("sk-"))
        && !(lower.contains("://") && lower.contains('@'))
        && !text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word.len() >= 40 && word.bytes().any(|c| c.is_ascii_digit()))
}

fn handle(
    agent: &str,
    event: &Value,
    ask: impl FnOnce(&str, Value) -> Result<Value>,
) -> Result<Value> {
    let session = event["session_id"].as_str().context("Missing session")?;
    Uuid::parse_str(session)?;
    // A child agent is not the team role whose route this process inherited.
    ensure!(event["agent_id"].is_null());
    let tool = event["tool_name"].as_str().context("Missing tool")?;
    let input = &event["tool_input"];
    let name = event["hook_event_name"].as_str().context("Missing event")?;
    if (agent, name, tool) == ("claude", "PreToolUse", "AskUserQuestion") {
        return question(input, |card| ask(session, card));
    }
    ensure!(matches!(agent, "claude" | "codex") && name == "PermissionRequest");
    let cwd = event["cwd"].as_str().context("Missing cwd")?;
    ensure!(Path::new(cwd).is_absolute() && visible(cwd, 2048));
    ensure!(visible(tool, 128) && input.as_object().is_some_and(|v| !v.is_empty()));
    // Only forward actions whose entire subject is present. E.g. ExitPlanMode
    // and login flows are not ordinary, single-operation approvals.
    match tool {
        "Bash" | "PowerShell" | "apply_patch" => {
            ensure!(
                input["command"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
            );
        }
        "Edit" | "Write" | "Read" => {
            ensure!(
                input["file_path"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
            );
        }
        _ => anyhow::bail!("Unsupported approval"),
    }
    let detail = serde_json::to_string_pretty(input)?;
    ensure!(detail.len() <= 16 * 1024 && safe_payload(input));
    let reply = ask(
        session,
        json!({
            "kind":"approval", "tool":tool, "detail":detail, "cwd":cwd
        }),
    )?;
    let decision = reply["decision"].as_str().context("Missing decision")?;
    ensure!(matches!(decision, "allow" | "deny") && reply == json!({"decision":decision}));
    Ok(json!({"hookSpecificOutput":{
        "hookEventName":"PermissionRequest","decision":{"behavior":decision}
    }}))
}

fn safe_payload(value: &Value) -> bool {
    match value {
        Value::Object(o) => o.iter().all(|(k, v)| visible(k, 512) && safe_payload(v)),
        Value::Array(a) => a.iter().all(safe_payload),
        // JSON escapes line breaks and tabs in the displayed operation.
        // A real apply_patch or file edit typically includes several lines.
        Value::String(s) => s.is_empty() || visible(&s.replace(['\r', '\n', '\t'], " "), 16 * 1024),
        _ => true,
    }
}

fn question(input: &Value, ask: impl FnOnce(Value) -> Result<Value>) -> Result<Value> {
    let questions = input["questions"].as_array().context("Missing questions")?;
    ensure!((1..=4).contains(&questions.len()) && input.get("answers").is_none());
    let mut names = HashSet::new();
    let mut rows = Vec::new();
    let mut option_labels = Vec::new();
    for q in questions {
        let name = q["question"].as_str().context("Missing question")?;
        ensure!(visible(name, 2048) && names.insert(name));
        let options = q["options"].as_array().context("Missing options")?;
        ensure!((1..=12).contains(&options.len()));
        let multi = q
            .get("multiSelect")
            .map_or(Some(false), Value::as_bool)
            .context("Bad type")?;
        let mut labels = HashSet::new();
        let mut original = Vec::new();
        let mut display = Vec::new();
        for opt in options {
            let label = opt["label"].as_str().context("Missing option")?;
            ensure!(
                visible(label, 512) && labels.insert(label.trim()) && opt.get("preview").is_none()
            );
            let shown = match opt.get("description") {
                None => label.to_owned(),
                Some(v) if v == "" => label.to_owned(),
                Some(v) => format!("{} — {}", label, v.as_str().context("Invalid description")?),
            };
            ensure!(visible(&shown, 512) && !display.contains(&shown));
            original.push(label.to_owned());
            display.push(shown);
        }
        option_labels.push(original);
        rows.push(json!({"question":name,"options":display,"multi":multi,"custom":true}));
    }
    let reply = ask(json!({"kind":"question","questions":rows,"option_labels":option_labels}))?;
    ensure!(reply.as_object().is_some_and(|o| o.len() == 1));
    let mapped = native_answers(&rows, &option_labels, &reply["answers"])?;
    Ok(json!({"hookSpecificOutput":{
        "hookEventName":"PreToolUse","permissionDecision":"allow",
        "updatedInput":{"questions": questions, "answers":mapped}
    }}))
}

// Check the exact Claude answer before the host consumes the pending card.
// Check it again against the hook's own input before returning to the CLI.
// A label itself may contain the separator used in the displayed option.
pub(crate) fn native_answers(
    rows: &[Value],
    labels: &[Vec<String>],
    answers: &Value,
) -> Result<Value> {
    let answers = answers.as_array().context("Missing answers")?;
    ensure!(answers.len() == rows.len());
    let mut mapped = serde_json::Map::new();
    for (i, (row, answer)) in rows.iter().zip(answers).enumerate() {
        let items = answer.as_array().context("Invalid answer")?;
        let options = row["options"].as_array().context("Invalid options")?;
        ensure!(!items.is_empty() && (items.len() == 1 || row["multi"] == true));
        let mut custom = false;
        let mut values = Vec::new();
        let mut seen = HashSet::new();
        for item in items {
            let value = if let Some(index) = options.iter().position(|v| v == item) {
                labels
                    .get(i)
                    .and_then(|group| group.get(index))
                    .context("Missing label")?
                    .as_str()
            } else {
                ensure!(!custom);
                custom = true;
                item.as_str().context("Invalid answer")?
            };
            ensure!(
                visible(&value.replace(['\r', '\n', '\t'], " "), 4096),
                "回答含疑似敏感信息、不可见字符或过长，请修改后重试 / Remove sensitive or unsupported content from the answer"
            );
            ensure!(
                seen.insert(value.trim()),
                "自定义回复与已选项重复，请修改后重试 / Custom answer duplicates a selected option"
            );
            values.push(value);
        }
        mapped.insert(
            row["question"].as_str().context("Missing name")?.into(),
            json!(values.join(", ")),
        );
    }
    Ok(Value::Object(mapped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Value {
        json!({"session_id":Uuid::new_v4().to_string(),"cwd":env::temp_dir(),
            "hook_event_name":"PermissionRequest","tool_name":"PowerShell",
            "tool_input":{"command":"Get-ChildItem","description":"Check files"}})
    }

    #[test]
    fn patch_is_shown_in_full_and_only_an_unambiguous_decision_is_accepted() {
        let mut e = event();
        e["tool_name"] = json!("apply_patch");
        e["tool_input"] =
            json!({"command":"*** Begin Patch\n*** Add File: task-list\n+ok\n*** End Patch"});
        assert!(
            handle("codex", &e, |_, card| {
                assert_eq!(
                    serde_json::from_str::<Value>(card["detail"].as_str().unwrap())?,
                    e["tool_input"]
                );
                Ok(json!({"decision":"allow","answers":[]}))
            })
            .is_err()
        );
        assert!(handle("codex", &e, |_, _| Ok(json!({"decision":"deny"}))).is_ok());
    }

    #[test]
    fn approval_requires_a_decision_for_the_complete_input() {
        let mut e = event();
        for agent in ["claude", "codex"] {
            if agent == "codex" {
                e["tool_name"] = json!("Bash");
            }
            for decision in ["allow", "deny"] {
                let result = handle(agent, &e, |session, card| {
                    assert_eq!(session, e["session_id"]);
                    assert_eq!(card["kind"], "approval");
                    assert_eq!(card["tool"], e["tool_name"]);
                    assert_eq!(card["cwd"], e["cwd"]);
                    assert_eq!(
                        serde_json::from_str::<Value>(card["detail"].as_str().unwrap())?,
                        e["tool_input"]
                    );
                    Ok(json!({"decision":decision}))
                })
                .unwrap();
                assert_eq!(
                    result,
                    json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest",
                    "decision":{"behavior":decision}}})
                );
            }
            assert!(handle(agent, &e, |_, _| anyhow::bail!("Timeout")).is_err());
            assert!(handle(agent, &e, |_, _| Ok(json!({"decision":"allow_session"}))).is_err());
        }
    }

    #[test]
    fn sensitive_ambiguous_oversized_or_unrelated_input_never_leaves_the_hook() {
        for (key, value) in [
            ("agent_id", json!("subagent")),
            ("session_id", json!("not-a-session")),
            ("cwd", json!("relative")),
            ("hook_event_name", json!("Notification")),
            ("tool_name", json!("ExitPlanMode")),
            ("tool_name", json!("AskUserQuestion")),
            ("tool_input", json!({"description":"Approve me"})),
            (
                "tool_input",
                json!({"command":"curl https://user:fixture@test.invalid"}),
            ),
            (
                "tool_input",
                json!({"command":"curl","env":{"API_KEY":"fixture"}}),
            ),
            (
                "tool_input",
                json!({"command":"Set-Test --password fixture"}),
            ),
            ("tool_input", json!({"command":"read\u{202e}exe"})),
            ("tool_input", json!({"command":"echo ok\u{1b}[2J"})),
            ("tool_input", json!({"command":"a".repeat(16384)})),
        ] {
            let mut e = event();
            e[key] = value;
            assert!(handle("claude", &e, |_, _| panic!("not a safe card")).is_err());
        }
    }

    #[test]
    fn ask_user_question_requires_a_complete_claude_response() {
        let mut e = event();
        e["hook_event_name"] = json!("PreToolUse");
        e["tool_name"] = json!("AskUserQuestion");
        e["tool_input"] = json!({"questions":[
            {"question":"Which?","header":"pick","options":[{"label":"x","description":"first"},{"label":"y"}]},
            {"question":"What else?","multiSelect":true,"options":[{"label":"A"},{"label":"B"}]}
        ]});
        let result = handle("claude", &e, |_, card| {
            assert_eq!(card["questions"][0]["options"][0], "x — first");
            Ok(json!({"answers":[["x — first"],["B","补充"]]}))
        })
        .unwrap();
        let updated = &result["hookSpecificOutput"]["updatedInput"];
        assert_eq!(updated["questions"], e["tool_input"]["questions"]);
        assert_eq!(
            updated["answers"],
            json!({"Which?":"x","What else?":"B, 补充"})
        );
        assert!(handle("codex", &e, |_, _| panic!("native question")).is_err());
        for a in [
            json!([]),
            json!([[], ["B"]]),
            json!([["x", "y"], ["B"]]),
            json!([["x"], ["A", "A"]]),
        ] {
            assert!(handle("claude", &e, |_, _| Ok(json!({"answers":a}))).is_err());
        }
        e["tool_input"]["questions"][1]["question"] = json!("Which?");
        assert!(handle("claude", &e, |_, _| panic!("ambiguous question")).is_err());
    }
}
