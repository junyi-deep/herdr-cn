//! Exercise the shipped helper over stdin/stdout and the real transient bridge.
//! No CLI, model, user settings or pre-existing terminals participate.
use herdr_cn_runtime::{DeliveryError, Probe, Receipt, Runtime, Target, Transport};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const SESSION: &str = "0e61285d-71fc-4bd5-b916-6da32c8ccc08";
const LIMIT: Duration = Duration::from_secs(12);
struct Offline;

fn idle(t: &Target) -> Receipt {
    Receipt {
        terminal: if t.member.agent == "claude" {
            "t1"
        } else {
            "t2"
        }
        .into(),
        session: SESSION.into(),
        status: "idle".into(),
    }
}

impl Transport for Offline {
    fn initialize(&mut self, t: &Target, _: &str, _: &Path) -> Result<Receipt, DeliveryError> {
        Ok(idle(t))
    }
    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        Ok(Probe::Live(idle(t)))
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("Unexpected reconnection")
    }
    fn deliver(&mut self, _: &Target, _: &str) -> Result<Receipt, DeliveryError> {
        panic!("An answer must not start another turn")
    }
}

fn start(home: &Path, team: &Value, agent: &str, owner: &Value, event: Value) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"))
        .args(["--hook", agent])
        .env("HERDR_CN_TEAM", team.as_str().unwrap())
        .env("HERDR_CN_SPOOL", home.join("mission/spool"))
        .env("HERDR_CN_MEMBER", agent)
        .env("HERDR_CN_AGENT", agent)
        .env("HERDR_CN_ROUTE", owner.as_str().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{event}").unwrap();
    child
}

fn finish(mut child: Child) -> Value {
    let deadline = Instant::now() + LIMIT;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Hook did not return to the CLI")
        }
        thread::sleep(Duration::from_millis(15));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cli_hooks_wait_for_a_single_matching_decision_and_return_only_to_their_caller() {
    let temp = TempDir::new().unwrap();
    let home = temp.path();
    let rt = Runtime::start_teams(home.to_owned(), Offline).unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"pair","name":"Pair","members":[
            {"id":"claude","agent":"claude","role":"A"},{"id":"codex","agent":"codex","role":"B"}
        ]}}),
    )
    .unwrap();
    let templates = rt.request(json!({"op":"templates"})).unwrap();
    let id = rt
        .request(
            json!({"op":"team_create","space":"s","project":home,"name":"Pair",
        "permission":"collaboration","template":templates["crews"][0]}),
        )
        .unwrap()["id"]
        .clone();
    let snapshot = || {
        rt.request(json!({"op":"team_snapshot","space":"s","project":home,"id":id}))
            .unwrap()
    };
    let wait = |stage: &str, ready: fn(&Value) -> bool| {
        let deadline = Instant::now() + LIMIT;
        loop {
            let s = snapshot();
            if ready(&s) {
                break s;
            }
            assert!(Instant::now() < deadline, "Timed out waiting for {stage}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    let initial = wait("role initialization", |s| {
        s["conversations"]
            .as_array()
            .is_some_and(|roles| roles.len() == 2 && roles.iter().all(|r| r["status"] == "idle"))
    });
    let owner = |agent: &str| {
        initial["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|role| role["member"] == agent)
            .unwrap()["owner"]
            .clone()
    };
    let approval = json!({"hook_event_name":"PermissionRequest","cwd":home,
        "session_id":SESSION,"tool_name":"Bash","tool_input":{"command":"echo local-fixture"}});
    let question = json!({"hook_event_name":"PreToolUse","session_id":SESSION,
    "tool_name":"AskUserQuestion","tool_input":{"questions":[
        {"question":"要启用哪些检查？","options":[{"label":"格式"},{"label":"单测","description":"单元测试"}],"multiSelect":true},
        {"question":"优先级？","options":[{"label":"常规 — 默认","description":"普通"},{"label":"紧急"}]}
    ]}});
    // An address, or a valid route belonging to another member, is insufficient.
    assert_eq!(
        finish(start(
            home,
            &id,
            "codex",
            &owner("claude"),
            approval.clone()
        )),
        json!({})
    );
    let mut wrong = approval.clone();
    wrong["session_id"] = json!(uuid::Uuid::new_v4().to_string());
    assert_eq!(
        finish(start(home, &id, "claude", &owner("claude"), wrong)),
        json!({})
    );
    for (agent, decision) in [("codex", "deny"), ("claude", "allow"), ("claude", "answer")] {
        let asking = decision == "answer";
        let input = if asking { &question } else { &approval };
        let child = start(home, &id, agent, &owner(agent), input.clone());
        let current = wait(decision, |s| s["interactions"][0]["live"] == true);
        let card = &current["interactions"][0];
        assert_eq!(card["member"], agent);
        assert_eq!(card["owner"], owner(agent));
        assert!(
            current["feed"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| !r.to_string().contains("local-fixture"))
        );
        let mut reply = json!({"op":"team_respond","space":"s","project":home,"id":id,
            "member":agent,"owner":card["owner"],"request":card["id"]});
        if asking {
            assert_eq!(
                card["questions"][0]["options"],
                json!(["格式", "单测 — 单元测试"])
            );
            assert!(card.get("option_labels").is_none());
            reply["answers"] = json!([{"selected":[1],"custom":"补充检查\n包括中文"},
                {"selected":[0],"custom":""}]);
            for (input, error) in [
                ("单测", "重复"),
                ("token=fixture", "敏感"),
                ("格式", "直接选择"),
            ] {
                let mut invalid = reply.clone();
                invalid["answers"][0]["custom"] = json!(input);
                assert!(rt.request(invalid).unwrap_err().contains(error));
                assert_eq!(snapshot()["interactions"][0]["id"], card["id"]);
            }
            let mut approval = reply.clone();
            approval["decision"] = json!("allow");
            assert!(rt.request(approval).is_err());
        } else {
            assert_eq!(card["tool"], "Bash");
            assert!(
                card["detail"]
                    .as_str()
                    .unwrap()
                    .contains("echo local-fixture")
            );
            reply["decision"] = json!(decision);
        }
        let mut forged = reply.clone();
        forged["option_labels"] = json!([["allow"]]);
        assert!(rt.request(forged).is_err());
        let mut stale = reply.clone();
        stale["owner"] = json!("stale");
        assert!(rt.request(stale).is_err());
        rt.request(reply.clone()).unwrap();
        assert!(rt.request(reply).is_err());
        let result = finish(child);
        let out = &result["hookSpecificOutput"];
        if asking {
            assert_eq!(out["hookEventName"], "PreToolUse");
            assert_eq!(
                out["updatedInput"]["questions"],
                question["tool_input"]["questions"]
            );
            assert_eq!(
                out["updatedInput"]["answers"]["要启用哪些检查？"],
                "单测, 补充检查\n包括中文"
            );
            assert_eq!(out["updatedInput"]["answers"]["优先级？"], "常规 — 默认");
        } else {
            assert_eq!(out["decision"], json!({"behavior":decision}));
        }
        assert_eq!(snapshot()["interactions"], json!([]));
    }
    let child = start(home, &id, "codex", &owner("codex"), approval);
    wait("shutdown request", |s| s["interactions"][0]["live"] == true);
    rt.shutdown();
    assert_eq!(finish(child), json!({}));
}

#[test]
fn role_tools_use_the_live_sidecar_and_apply_only_the_reviewed_patch() {
    use std::io::{BufRead, BufReader};
    let temp = TempDir::new().unwrap();
    let home = temp.path();
    let rt = Runtime::start_teams(home.to_owned(), Offline).unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"qa","name":"QA","members":[
            {"id":"dev","agent":"claude","role":"developer","prompt":"old"}
        ]}}),
    )
    .unwrap();
    let template = rt.request(json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let id = rt
        .request(
            json!({"op":"team_create","space":"s","project":home,"name":"QA",
        "permission":"collaboration","template":template}),
        )
        .unwrap()["id"]
        .clone();
    let wait = |ready: fn(&Value) -> bool| {
        let deadline = Instant::now() + LIMIT;
        loop {
            let s = rt
                .request(json!({"op":"team_snapshot","space":"s","project":home,"id":id}))
                .unwrap();
            if ready(&s) {
                break s;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for role tools"
            );
            thread::sleep(Duration::from_millis(20));
        }
    };
    let owner =
        wait(|s| s["conversations"][0]["status"] == "idle")["conversations"][0]["owner"].clone();
    let mut child = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"))
        .arg("--mcp")
        .arg(home.join("mission/spool"))
        .args([id.as_str().unwrap(), owner.as_str().unwrap(), "dev"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |id: u32, method: &str, params: Value| {
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(input, "{frame}").unwrap();
    };
    let mut read = |id: u32| {
        let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], id);
        reply["result"].clone()
    };
    send(1, "initialize", json!({}));
    assert!(read(1).is_object());
    send(2, "tools/call", json!({"name":"list_roles"}));
    let data = read(2);
    assert_eq!(data["isError"], false);
    let roles: Value = serde_json::from_str(data["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(roles["roles"][0]["prompt"], "old");
    let edit = json!({"name":"update_role","arguments":{"revision":roles["roles"][0]["revision"],
        "member":"dev","display_name":"开发者","prompt":"new"}});
    send(3, "tools/call", edit.clone());
    let pending = wait(|s| s["interactions"][0]["kind"] == "role_update");
    let card = &pending["interactions"][0];
    assert_eq!(card["before"]["prompt"], "old");
    assert_eq!(card["after"]["prompt"], "new");
    rt.request(
        json!({"op":"team_respond","space":"s","project":home,"id":id,
        "member":"dev","owner":owner,"request":card["id"],"kind":"role_update","decision":"allow"}),
    )
    .unwrap();
    let reply = read(3);
    assert_eq!(reply["isError"], false);
    let result: Value =
        serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result["updated"], true);
    assert_eq!(result["role"]["prompt"], "new");
    assert_eq!(result["role"]["display_name"], "开发者");
    assert_eq!(result["role"]["role"], "developer");
    assert_ne!(result["role"]["revision"], roles["roles"][0]["revision"]);
    send(4, "tools/call", edit);
    assert_eq!(read(4)["isError"], true);
    drop(input);
    assert!(child.wait().unwrap().success());
    rt.shutdown();
}
