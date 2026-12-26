use super::*;
use serde_json::json;

const ID: &str = "4eb492b8-5afb-431b-8995-444444444444";
const OTHER: &str = "66666666-8888-4422-9988-fefefefefefe";

fn restored(record: Value, id: &str) -> Vec<String> {
    let saved = capture(&record).expect("ordinary CLI");
    if let Some(pinned) = saved.explicit {
        assert_eq!(pinned, id);
    }
    resume(&saved.agent, &saved.flags, id).unwrap()
}

#[test]
fn claude_preserves_the_exact_permission_and_model_without_the_task_or_binary() {
    let args = restored(
        json!({"argv":["/opt/cli/claude","--settings","/fixtures/模型 one.json",
        "--model=sonnet","--dangerously-skip-permissions","--name","title","--session-id",ID,"task\nbody"],
        "foreground":{"name":"claude","argv":["claude"]},"status":{"app":"claude-code","session_id":ID}}),
        ID,
    );
    assert_eq!(
        args,
        [
            "--settings",
            "/fixtures/模型 one.json",
            "--model=sonnet",
            "--dangerously-skip-permissions",
            "--resume",
            ID
        ]
    );
    for option in [
        "--allow-dangerously-skip-permissions",
        "--permission-mode=plan",
        "--permission-mode=bypassPermissions",
    ] {
        assert_eq!(
            restored(json!({"argv":["claude",option,"-c"]}), ID),
            [option, "--resume", ID]
        );
    }
    assert_eq!(
        restored(
            json!({"argv":["claude","--","--dangerously-skip-permissions"]}),
            ID
        ),
        ["--resume", ID]
    );
}

#[test]
fn codex_interactive_options_on_both_sides_of_resume_survive_exactly_once() {
    let record = json!({"argv":[r"C:\Program Files\codex.EXE","--no-daemon","resume","-p","test",
        ID,"-m=coder","-c","model_reasoning_effort=\"high\"","--dangerously-bypass-approvals-and-sandbox","task"]});
    assert_eq!(
        restored(record, ID),
        [
            "--no-daemon",
            "-p",
            "test",
            "-m=coder",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--dangerously-bypass-approvals-and-sandbox",
            "resume",
            ID
        ]
    );
    assert_eq!(
        restored(
            json!({"argv":["codex","-sread-only","--ask-for-approval=on-request",
        "resume","--last","prompt"]}),
            ID
        ),
        ["-sread-only", "--ask-for-approval=on-request", "resume", ID]
    );
    assert_eq!(
        restored(json!({"argv":["codex","--","--yolo"]}), ID),
        ["resume", ID]
    );
    assert_eq!(restored(json!({"argv":["codex"]}), ID), ["resume", ID]);
}

#[test]
fn shell_started_cli_uses_foreground_arguments_and_never_parses_an_arbitrary_command() {
    for shell in [
        json!(["/bin/zsh", "-f"]),
        json!(["powershell.exe", "-NoExit", "-Command", "& 'claude'"]),
        json!(["cmd.exe"]),
        json!([
            "/bin/zsh",
            "-lic",
            "\"$@\"; exec \"$0\" -li",
            "/bin/zsh",
            "claude",
            "--dangerously-skip-permissions"
        ]),
    ] {
        let record = json!({"argv":shell,"foreground":{"name":"codex","pid":345,
            "argv":["codex","--model","custom","not saved"]}});
        assert_eq!(restored(record, ID), ["--model", "custom", "resume", ID]);
    }
    let wrapper = json!([
        "/bin/zsh",
        "-lic",
        "\"$@\"; exec \"$0\" -li",
        "/bin/zsh",
        "claude",
        "--model=sonnet"
    ]);
    assert_eq!(
        restored(json!({"argv":wrapper}), ID),
        ["--model=sonnet", "--resume", ID]
    );
    assert!(
        capture(&json!({"argv":wrapper,"foreground":{"name":"zsh","argv":["-zsh"]}})).is_none()
    );
    for argv in [
        json!(["/bin/sh", "-c", "codex --yolo"]),
        json!(["powershell", "-Command", "& 'claude'"]),
        json!([
            "/bin/zsh",
            "-lic",
            "x; \"$@\"; exec \"$0\" -li",
            "/bin/zsh",
            "codex",
            "--yolo"
        ]),
    ] {
        assert!(capture(&json!({"argv":argv,"status":{"app":"claude"}})).is_none());
    }
}

#[test]
fn a_manual_windows_claude_uses_the_foreground_not_the_login_prompt() {
    let mut r = json!({
        "pid": 41,
        "argv": ["powershell.exe", "-NoExit", "-Command", "prompt hook"],
        "foreground": {"name": "claude.exe", "pid": 42,
            "argv": [r"C:\Tools\claude.exe", "--dangerously-skip-permissions", "private prompt"]}
    });
    assert_eq!(
        restored(r.clone(), ID),
        ["--dangerously-skip-permissions", "--resume", ID]
    );
    r["foreground"] = Value::Null;
    assert!(capture(&r).is_none());
}

#[test]
fn windows_and_npm_launchers_supply_no_executable_or_script_to_restore() {
    for argv in [
        json!([
            r"C:\Program Files\nodejs\node.exe",
            r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js",
            "--resume",
            ID
        ]),
        json!(["npx", "@anthropic-ai/claude-code", "-r", ID]),
        json!([r"C:\npm\claude.cmd", format!("--resume={ID}")]),
    ] {
        assert_eq!(restored(json!({"argv":argv}), ID), ["--resume", ID]);
    }
    assert_eq!(
        restored(
            json!({"foreground":{"name":"node.exe","argv":["node","/npm/@openai/codex/bin/codex.js","--search"]}}),
            ID
        ),
        ["--search", "resume", ID]
    );
    assert!(capture(&json!({"argv":["node","/tmp/codex.js","--yolo"]})).is_none());
}

#[test]
fn team_labels_foreign_agents_and_conflicting_ids_invalidate_the_record() {
    for key in [
        "herdr-cn.route",
        "herdr-cn.slot-team",
        "herdr-cn.task",
        "herdr-cn.agent",
        "herdr-cn.session",
    ] {
        assert!(capture(&json!({"labels":{key:"team"},"argv":["claude"]})).is_none());
    }
    assert_eq!(
        restored(
            json!({"labels":{"herdr.space":"s1","herdr-cn.route":""},
        "argv":["claude","-r",ID]}),
            ID
        ),
        ["--resume", ID]
    );
    for record in [
        json!({"argv":["claude","-r",ID],"status":{"app":"claude","session_id":OTHER}}),
        json!({"argv":["codex"],"foreground":{"argv":["claude"]}}),
        json!({"argv":["codex"],"report":{"app":"claude","session_id":ID}}),
        json!({"argv":["codex"],"status":{"session_id":ID},"reported":{"session_id":OTHER}}),
        json!({"argv":["codex","resume",ID],"report":{"session_id":"not-id"}}),
    ] {
        assert!(capture(&record).is_none());
    }
}

#[test]
fn reject_noninteractive_modes_secrets_hooks_and_malformed_values_without_fallback() {
    for argv in [
        json!(["claude", "-p", "task"]),
        json!(["claude", "--mcp-config", "payload"]),
        json!(["claude", "--settings", r#"{"env":{"TOKEN":"private"}}"#]),
        json!(["claude", "--settings", r#"{"hooks":{}}"#]),
        json!(["claude", "--resume", OTHER, "--fork-session"]),
        json!(["claude", "--model", "sk-fake"]),
        json!(["claude", "--model", "--dangerously-skip-permissions"]),
        json!(["claude", "--allowedTools", "Bash(*)"]),
        json!(["claude", "--agent", "a;echo"]),
        json!(["claude", "--permission-mode", "bogus"]),
        json!(["claude", "--resume", ID, "-r", OTHER]),
        json!(["claude", "--name", "--dangerously-skip-permissions"]),
        json!(["codex", "exec", "task"]),
        json!(["codex", "fork", OTHER]),
        json!(["codex", "login"]),
        json!(["codex", "--remote-auth-token-env", "TOKEN"]),
        json!(["codex", "--dangerously-bypass-hook-trust"]),
        json!(["codex", "-c", "mcp_servers.herdr_team.command='tool'"]),
        json!(["codex", "--config=hooks.foo=bar"]),
        json!(["codex", "--profile", "../../bad"]),
        json!(["codex", "-s", "read-only", "--sandbox=danger-full-access"]),
        json!(["codex", "--model", "http://a"]),
        json!(["codex", "--yolo=true"]),
        json!(["codex", "--model", false]),
        json!(["codex", "--add-dir", "/tmp"]),
    ] {
        assert!(
            capture(&json!({"argv":argv,"foreground":{"argv":[argv[0]]}})).is_none(),
            "{argv}"
        );
    }
}

#[test]
fn a_saved_flag_vector_cannot_add_a_prompt_session_or_unknown_option() {
    for agent in ["claude", "codex"] {
        for id in [
            "",
            "--last",
            "00000000-0000-0000-0000-000000000000",
            "not a session",
        ] {
            assert!(resume(agent, &[], id).is_none());
        }
        for flags in [
            vec!["task"],
            vec!["--", "--yolo"],
            vec!["--session-id", OTHER],
            vec!["--resume", OTHER],
            vec!["resume", OTHER],
            vec!["--name", "title"],
            vec!["--model", "$(command)"],
            vec!["--model"],
        ] {
            assert!(
                resume(
                    agent,
                    &flags.into_iter().map(String::from).collect::<Vec<_>>(),
                    ID
                )
                .is_none()
            );
        }
    }
    assert!(resume("sh", &[], ID).is_none());
}

#[test]
fn windows_native_tab_roundtrips_only_the_apps_fixed_word_format() {
    let words = [
        r"C:\Program Files\Claude\claude.cmd",
        "--settings",
        r"C:\User's Files\profile.json",
        "--dangerously-skip-permissions",
        "--resume",
        ID,
        "discard this 'task'; $(ignored)",
    ]
    .map(String::from);
    let line = crate::programs::powershell_line(&words);
    let shell = |text: &str| json!({"argv":[r"C:\Program Files\PowerShell\7\pwsh.exe","-NoExit","-Command",text]});
    assert_eq!(
        restored(shell(&line), ID),
        [
            "--settings",
            r"C:\User's Files\profile.json",
            "--dangerously-skip-permissions",
            "--resume",
            ID
        ]
    );
    for bad in [
        "& 'codex' '--yolo' ; echo injected",
        "& 'codex' '--model' $env:MODEL",
        "& 'codex' '--yolo",
        "& 'codex' '--yolo'|run",
        "& \"codex\" '--yolo'",
        "& 'node' 'script.js' 'claude'",
        "& 'claude' '--settings' '{\"hooks\":{}}'",
    ] {
        assert!(capture(&shell(bad)).is_none(), "{bad}");
    }
    for foreground in [
        json!({"name":"powershell.exe"}),
        json!({"name":"cmd.exe","argv":["cmd.exe"]}),
        json!({"argv":["-zsh"]}),
        json!({"name":"pwsh","argv":["claude"]}),
    ] {
        let mut record = shell(&line);
        record["foreground"] = foreground;
        assert!(capture(&record).is_none());
    }
    assert_eq!(
        restored(
            json!({"argv":["powershell.exe","-NoExit","-Command",line],
        "foreground":{"name":"codex.exe","argv":["codex","--no-alt-screen"]}}),
            ID
        ),
        ["--no-alt-screen", "resume", ID]
    );
}

#[test]
fn no_command_line_or_project_program_is_inferred_from_a_suffix() {
    for value in [
        "cmd.exe /c C:\\bin\\codex",
        "./claude",
        "..\\codex.exe",
        "env /usr/bin/claude",
    ] {
        assert!(capture(&json!({"argv":[value]})).is_none());
    }
}
