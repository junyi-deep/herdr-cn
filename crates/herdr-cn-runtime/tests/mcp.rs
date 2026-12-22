//! Exercise the shipped stdio helper with a private spool and synthetic identities.
use herdr_cn_runtime::mcp_ready;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    thread,
};
use tempfile::TempDir;

const TEAM: &str = "11111111111141118111111111111111";
const OWNER: &str = "22222222222242228222222222222222";
const MESSAGE: &str = "33333333333343338333333333333333";
const MEMBER: &str = "前端";
const PRIVATE: &str = "fixture-private";

#[test]
fn readiness_requires_successful_tool_discovery_and_a_live_matching_stdio_peer() {
    let home = TempDir::new().unwrap();
    let spool = home.path().join("隔离 目录").join("spool");
    fs::create_dir_all(&spool).unwrap();
    let start = |signal: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"));
        cmd.arg("--mcp").arg(&spool).args([TEAM, OWNER, MEMBER]);
        if signal {
            cmd.arg("--signal-ready");
        }
        let mut child = cmd
            .env_clear()
            .current_dir(home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.as_mut().unwrap()).lines();
        let input = child.stdin.as_mut().unwrap();
        let mut request = |id: u32, method: &str| {
            let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":{}});
            writeln!(input, "{frame}").unwrap();
            let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(reply["id"], id);
            reply
        };
        let previous = mcp_ready(&spool, OWNER);
        assert_eq!(request(0, "tools/list")["error"]["code"], -32002);
        assert!(request(1, "initialize")["result"].is_object());
        assert_eq!(mcp_ready(&spool, OWNER), previous);
        assert!(request(2, "tools/list")["result"]["tools"].is_array());
        // A later response proves the listing was flushed and published.
        assert!(request(3, "ping")["result"].is_object());
        assert_eq!(mcp_ready(&spool, OWNER), previous || signal);
        assert!(!mcp_ready(&spool, TEAM));
        assert!(!mcp_ready(&spool, "../invalid"));
        child
    };
    let mut legacy = start(false);
    drop(legacy.stdin.take());
    assert!(legacy.wait().unwrap().success());
    assert!(fs::read_dir(&spool).unwrap().next().is_none());

    let mut first = start(true);
    let mut second = start(true);
    drop(first.stdin.take());
    assert!(first.wait().unwrap().success());
    assert!(mcp_ready(&spool, OWNER));
    second.kill().unwrap();
    second.wait().unwrap();
    assert!(fs::read_dir(spool.join(".mcp")).unwrap().next().is_some());
    assert!(!mcp_ready(&spool, OWNER));
    let mut fresh = start(true);
    drop(fresh.stdin.take());
    assert!(fresh.wait().unwrap().success());
    assert!(!mcp_ready(&spool, OWNER));
}

fn call(to: &str) -> Value {
    json!({"name":"send_message","arguments":{
        "message_id":MESSAGE,"to":to,"body":format!("{PRIVATE} 中文\n第二行")
    }})
}

fn exchange(calls: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let home = TempDir::new().unwrap();
    let spool = home.path().join("fixture-private 目录").join("spool");
    let decoy = home.path().join("decoy");
    fs::create_dir_all(&spool).unwrap();
    fs::create_dir(&decoy).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"))
        .arg("--mcp")
        .arg(&spool)
        .args([TEAM, OWNER, MEMBER])
        .current_dir(home.path())
        .env_clear()
        .env("HERDR_CN_SPOOL", &decoy)
        .env("HERDR_CN_MEMBER", PRIVATE)
        .env("HERDR_CN_ROUTE", TEAM)
        .env("HERDR_CN_MESSAGE", OWNER)
        .env("CODEX_THREAD_ID", TEAM)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut frames = vec![
        json!({"jsonrpc":"2.0","id":0,"method":"tools/call","params":call("user")}),
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},
            "clientInfo":{"name":"fixture","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    ];
    for (i, params) in calls.iter().enumerate() {
        frames.push(json!({"jsonrpc":"2.0","id":i+3,"method":"tools/call","params":params}));
    }
    // Drain replies concurrently: an oversized argument can exceed a Windows pipe buffer.
    let mut input = child.stdin.take().unwrap();
    let writer = thread::spawn(move || {
        for frame in frames {
            writeln!(input, "{frame}").unwrap();
        }
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    for private in [PRIVATE, TEAM, OWNER, MESSAGE, MEMBER] {
        assert!(
            !stdout.contains(private),
            "stdio exposed a private fixture value"
        );
    }
    let replies: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 3 + calls.len());
    for (id, reply) in replies.iter().enumerate() {
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], id);
    }
    assert_eq!(replies[0]["error"]["code"], -32002);
    let init = &replies[1]["result"];
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "herdr_team");
    assert!(init["capabilities"]["tools"].is_object());
    let tools = replies[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    assert_eq!(tools[2]["name"], "list_roles");
    assert_eq!(tools[2]["annotations"]["readOnlyHint"], true);
    assert_eq!(tools[3]["name"], "update_role");
    assert!(
        tools[3]["description"]
            .as_str()
            .unwrap()
            .contains("Directly update")
    );
    assert_eq!(tools[3]["annotations"]["readOnlyHint"], false);
    assert_eq!(tools[3]["annotations"]["destructiveHint"], true);
    assert_eq!(
        tools[3]["inputSchema"]["properties"]
            .as_object()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        tools[3]["inputSchema"]["required"],
        json!(["member", "revision"])
    );
    for tool in &tools[2..] {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(tool["inputSchema"]["properties"].get("owner").is_none());
    }
    assert_eq!(tools[1]["name"], "ask_user");
    assert_eq!(tools[1]["inputSchema"]["additionalProperties"], false);
    assert_eq!(tools[0]["name"], "send_message");
    let schema = &tools[0]["inputSchema"];
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"].as_object().unwrap().len(), 3);
    assert_eq!(schema["required"], json!(["message_id", "to", "body"]));
    assert!(fs::read_dir(decoy).unwrap().next().is_none());
    let reports = fs::read_dir(spool)
        .unwrap()
        .map(|file| {
            let path = file.unwrap().path();
            assert_eq!(path.extension().unwrap(), "json");
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
        })
        .collect();
    (replies.into_iter().skip(3).collect(), reports)
}

#[test]
fn disconnected_role_tools_do_not_queue_edits_or_disclose_paths() {
    let (responses, reports) = exchange(&[
        json!({"name":"list_roles"}),
        json!({"name":"update_role","arguments":{"member":MEMBER,"revision":"old","prompt":PRIVATE}}),
    ]);
    assert!(reports.is_empty());
    assert!(responses.iter().all(|r| r["result"]["isError"] == true));
}

#[test]
fn asks_with_the_pinned_role_and_rejects_malformed_choices() {
    let q = json!({"question":"选什么？","options":["甲","乙"],"multi":true,"custom":true});
    let mut args = q.clone();
    args["message_id"] = json!(MESSAGE);
    let good = json!({"name":"ask_user","arguments":args});
    let mut duplicate = good.clone();
    duplicate["arguments"]["options"] = json!(["甲", "甲"]);
    let mut foreign = good.clone();
    foreign["arguments"]["owner"] = json!(TEAM);
    let (out, docs) = exchange(&[good, duplicate, foreign]);
    assert_eq!(out[0]["result"]["isError"], false);
    let reply = out[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(reply.contains("End this turn") && reply.contains("new message_id"));
    assert!(out[1..].iter().all(|r| r["result"]["isError"] == true));
    assert_eq!(
        docs,
        vec![json!({"id":format!("ask:{OWNER}"),"message":MESSAGE,
        "route":OWNER,"member":MEMBER,"mcp_team":TEAM,"kind":"question","body":q["question"],"questions":[q]})]
    );
}

#[test]
fn mcp_pins_the_role_and_stabilizes_retries_per_recipient() {
    let long = "审".repeat(64);
    let calls = [call("@后端"), call("后端"), call("user"), call(&long)];
    let (replies, reports) = exchange(&calls);
    assert_eq!(reports.len(), calls.len());
    for reply in replies {
        assert_eq!(reply["result"]["isError"], false);
    }
    for (to, count) in [("后端", 2), ("user", 1), (long.as_str(), 1)] {
        let expected = json!({"id":format!("mcp:{OWNER}:{to}"),"message":MESSAGE,
            "kind":"message","member":MEMBER,"route":OWNER,"mcp_team":TEAM,
            "to":to,"body":format!("{PRIVATE} 中文\n第二行")});
        assert_eq!(
            reports.iter().filter(|doc| **doc == expected).count(),
            count
        );
    }
}

#[test]
fn mcp_rejects_extra_authority_and_invalid_recipients_without_writes_or_echoes() {
    let mut calls = Vec::new();
    for key in [
        "path", "spool", "command", "member", "route", "mcp_team", "session", "id",
    ] {
        let mut invalid = call("user");
        invalid["arguments"][key] = json!(PRIVATE);
        calls.push(invalid);
    }
    for to in [
        "",
        "*",
        "@*",
        "system",
        MEMBER,
        "@前端",
        "a,b",
        "../outside",
    ] {
        calls.push(call(to));
    }
    calls.push(call(&"长".repeat(65)));
    let mut tool = call("user");
    tool["name"] = json!("run_command");
    calls.push(tool);
    for (key, value) in [
        ("message_id", json!(PRIVATE)),
        ("to", json!(["user"])),
        ("body", json!(" \t")),
        ("body", json!("\u{1b}")),
        ("body", json!("a".repeat(32 * 1024 + 1))),
    ] {
        let mut invalid = call("user");
        invalid["arguments"][key] = value;
        calls.push(invalid);
    }
    let (replies, reports) = exchange(&calls);
    for reply in replies {
        assert_eq!(reply["result"]["isError"], true);
    }
    assert!(reports.is_empty());
}
