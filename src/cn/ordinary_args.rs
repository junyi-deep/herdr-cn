//! Recover interactive options, never executable paths, shell commands or task text.
//! The host resolves its own launcher and verifies the original native history.
use serde_json::Value;
use std::collections::HashSet;
use uuid::Uuid;

pub(super) struct Args {
    pub agent: String,
    pub flags: Vec<String>,
    pub explicit: Option<String>,
}

fn uuid(s: &str) -> Option<String> {
    let id = Uuid::parse_str(s).ok()?;
    (!id.is_nil() && s.eq_ignore_ascii_case(&id.to_string())).then(|| id.to_string())
}

fn base(path: &str) -> String {
    // Never identify a whole command string or a relative project launcher by
    // a trailing "/claude" or "\codex". Only recognize bare names and paths.
    if path.contains(['/', '\\'])
        && !path.starts_with('/')
        && !matches!(
            path.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'/' | b'\\', ..]
        )
    {
        return String::new();
    }
    let file = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    [".exe", ".cmd", ".ps1"]
        .into_iter()
        .find_map(|ext| file.strip_suffix(ext))
        .unwrap_or(&file)
        .to_owned()
}

fn agent_name(name: &str) -> Option<&'static str> {
    match base(name).as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    }
}

pub(super) fn foreground_claude(fg: &Value) -> bool {
    let name = fg["name"].as_str().unwrap_or_default();
    let direct = agent_name(name) == Some("claude");
    if !direct && !matches!(base(name).as_str(), "node" | "npx") {
        return false;
    }
    let argv = &fg["argv"];
    let Some(program) = argv[0].as_str().filter(|s| !s.is_empty()) else {
        return direct;
    };
    // Only inspect the executable and, for JS launchers, the package entry.
    if matches!(base(program).as_str(), "node" | "npx") {
        let entry = argv[1].as_str().unwrap_or_default();
        return matches!(launcher(&[program.into(), entry.into()]), Some(("claude", _)));
    }
    direct && agent_name(program) == Some("claude")
}

fn launcher(argv: &[String]) -> Option<(&'static str, &[String])> {
    let (program, rest) = argv.split_first()?;
    if let Some(agent) = agent_name(program) {
        return Some((agent, rest));
    }
    // Recognize only the official package entrypoints. Never search a
    // command line for the first token that happens to look like an agent.
    let (name, rest) = rest.split_first()?;
    let agent = match base(program).as_str() {
        "node" => {
            let script = name.replace('\\', "/").to_ascii_lowercase();
            if script.ends_with("/@openai/codex/bin/codex.js") {
                "codex"
            } else if script.ends_with("/@anthropic-ai/claude-code/cli.js") {
                "claude"
            } else {
                return None;
            }
        }
        "npx" => match name.as_str() {
            "@openai/codex" => "codex",
            "@anthropic-ai/claude-code" => "claude",
            _ => return None,
        },
        _ => return None,
    };
    Some((agent, rest))
}

// Herdr's exact Unix wrapper keeps the CLI argv in separate positional slots.
// A shell may outlive its first CLI. Prefer the current foreground argv there.
fn wrapped(argv: &[String]) -> bool {
    let [sh, switch, script, shell, ..] = argv else {
        return false;
    };
    if sh != shell {
        return false;
    }
    match base(sh).as_str() {
        "fish" => matches!(
            (switch.as_str(), script.as_str()),
            ("-lic", "command $argv[2..]; exec $argv[1] -li")
                | ("-ic", "command $argv[2..]; exec $argv[1] -i")
        ),
        "sh" | "zsh" | "bash" | "ksh" | "dash" => matches!(
            (switch.as_str(), script.as_str()),
            ("-lic", "\"$@\"; exec \"$0\" -li") | ("-ic", "\"$@\"; exec \"$0\" -i")
        ),
        _ => false,
    }
}

// Local Windows tabs are started with programs::powershell_line. Decode just
// that representation, rejecting interpolation, operators and incomplete
// quotes. The caller receives argv, and never passes the line to a shell.
fn powershell(argv: &[String]) -> Option<Vec<String>> {
    let [sh, stay, command, line] = argv else {
        return None;
    };
    if !matches!(base(sh).as_str(), "pwsh" | "powershell")
        || stay != "-NoExit"
        || command != "-Command"
        || line.len() > 65536
    {
        return None;
    }
    let mut input = line.strip_prefix("& ")?.chars().peekable();
    let mut words = Vec::new();
    while input.next() == Some('\'') {
        if words.len() >= 128 {
            return None;
        }
        let mut word = String::new();
        loop {
            let c = input.next()?;
            if c == '\'' {
                if input.peek() != Some(&'\'') {
                    break;
                }
                input.next();
            }
            word.push(c);
        }
        words.push(word);
        match input.next() {
            None => break,
            Some(' ') => (),
            _ => return None,
        }
    }
    (crate::programs::powershell_line(&words) == *line).then_some(words)
}

pub(super) fn capture(record: &Value) -> Option<Args> {
    if record["labels"].as_object().is_some_and(|labels| {
        labels
            .iter()
            .any(|(k, v)| k.starts_with("herdr-cn.") && v != "")
    }) {
        return None;
    }
    let read = |v: &Value| -> Option<Vec<String>> {
        if v.is_null() {
            return Some(Vec::new());
        }
        let a = v.as_array()?;
        if a.len() > 128 {
            return None;
        }
        a.iter().map(|v| v.as_str().map(str::to_owned)).collect()
    };
    let root = read(&record["argv"])?;
    let fg = &record["foreground"];
    let active = read(&fg["argv"])?;
    let is_shell = |name: &str| {
        matches!(
            base(name.trim_start_matches('-')).as_str(),
            "bash" | "zsh" | "sh" | "fish" | "dash" | "ksh" | "nu" | "cmd" | "pwsh" | "powershell"
        )
    };
    if fg["name"].as_str().is_some_and(is_shell) || active.first().is_some_and(|s| is_shell(s)) {
        return None;
    }
    let decoded;
    let (agent, tokens) = if let Some(direct) = launcher(&root) {
        if let Some((other, _)) = launcher(&active)
            && direct.0 != other
        {
            return None;
        }
        direct
    } else if !active.is_empty() {
        // Includes interactive shells and Windows PowerShell. Only the
        // actual foreground process can supply arguments, never -Command.
        launcher(&active)?
    } else {
        if fg["name"].as_str().is_some_and(|n| agent_name(n).is_none()) {
            return None;
        }
        if wrapped(&root) {
            launcher(&root[4..])?
        } else {
            decoded = powershell(&root)?;
            launcher(&decoded)?
        }
    };
    if fg["name"]
        .as_str()
        .and_then(agent_name)
        .is_some_and(|other| other != agent)
    {
        return None;
    }
    let args = parse(agent, tokens)?;
    let mut known = args.explicit.clone();
    for key in ["status", "report", "reported"] {
        let report = &record[key];
        if report["app"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && agent_name(s) != Some(agent))
        {
            return None;
        }
        if let Some(id) = report["session_id"].as_str().filter(|s| !s.is_empty()) {
            let id = uuid(id)?;
            if known.as_ref().is_some_and(|old| *old != id) {
                return None;
            }
            known = Some(id);
        }
    }
    Some(args)
}

fn safe_value(key: &str, value: &str) -> bool {
    if value.is_empty()
        || value.len() > 4096
        || value.starts_with('-')
        || value.contains("://")
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if [
        "sk-",
        "github_pat_",
        "ghp_",
        "xoxb-",
        "akia",
        "herdr_team",
        "herdr_cn_",
    ]
    .iter()
    .any(|prefix| lower.contains(prefix))
    {
        return false;
    }
    let word = || {
        value.len() <= 200
            && value
                .chars()
                .all(|c| c.is_alphanumeric() || "._:/+@[]-".contains(c))
    };
    match key {
        "--model" => word(),
        "--profile" | "--agent" => {
            word() && !value.contains(['/', ':']) && !matches!(value, "." | "..")
        }
        "--settings" => {
            herdr_cn_runtime::settings_path(value)
                && !value.contains([';', '&', '|', '<', '>', '$', '\u{60}', '"', '{', '}', '='])
        }
        "--effort" => matches!(value, "low" | "medium" | "high" | "xhigh" | "max"),
        "--permission-mode" => matches!(
            value,
            "default"
                | "acceptEdits"
                | "auto"
                | "bypassPermissions"
                | "manual"
                | "dontAsk"
                | "plan"
        ),
        "--setting-sources" => value
            .split(',')
            .all(|v| matches!(v, "user" | "project" | "local")),
        "--sandbox" => matches!(
            value,
            "read-only" | "workspace-write" | "danger-full-access"
        ),
        "--ask-for-approval" => {
            matches!(value, "on-request" | "never" | "untrusted" | "on-failure")
        }
        "--local-provider" => matches!(value, "lmstudio" | "ollama"),
        "--config" => value
            .strip_prefix("model_reasoning_effort=")
            .is_some_and(|effort| {
                let effort = effort
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(effort);
                matches!(
                    effort,
                    "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
                )
            }),
        _ => false,
    }
}

fn command(agent: &str, token: &str) -> bool {
    match agent {
        "claude" => matches!(
            token,
            "accept-program"
                | "agents"
                | "attach"
                | "auth"
                | "auto-mode"
                | "doctor"
                | "gateway"
                | "import"
                | "install"
                | "logs"
                | "mcp"
                | "plugin"
                | "plugins"
                | "purge"
                | "respawn"
                | "rm"
                | "setup-token"
                | "stop"
                | "kill"
                | "ultrareview"
                | "update"
                | "upgrade"
        ),
        _ => matches!(
            token,
            "agents"
                | "exec"
                | "e"
                | "review"
                | "login"
                | "logout"
                | "mcp"
                | "plugin"
                | "app-server"
                | "remote-control"
                | "app"
                | "completion"
                | "update"
                | "doctor"
                | "sandbox"
                | "debug"
                | "queue"
                | "archive"
                | "delete"
                | "migrate-rollouts"
                | "migrate-nfs-db"
                | "unarchive"
                | "fork"
                | "exec-server"
                | "features"
                | "help"
        ),
    }
}

fn option<'a>(agent: &str, token: &'a str) -> (&'a str, Option<&'a str>) {
    if agent == "codex" {
        for (short, key) in [
            ("-m", "--model"),
            ("-p", "--profile"),
            ("-a", "--ask-for-approval"),
            ("-s", "--sandbox"),
            ("-c", "--config"),
        ] {
            if let Some(v) = token.strip_prefix(short) {
                return (
                    key,
                    (!v.is_empty()).then(|| v.strip_prefix('=').unwrap_or(v)),
                );
            }
        }
    }
    token
        .split_once('=')
        .map_or((token, None), |(k, v)| (k, Some(v)))
}

// Parse positively known interactive grammar. Unknown options can consume
// following tokens or change permission semantics, so decline the whole run.
fn parse(agent: &str, tokens: &[String]) -> Option<Args> {
    if !matches!(agent, "codex" | "claude") || tokens.len() > 128 {
        return None;
    }
    let mut flags = Vec::new();
    let mut explicit = None;
    let mut seen = HashSet::new();
    let mut resume = false;
    let mut task = false;
    let mut i = 0;
    while i < tokens.len() {
        let start = i;
        let token = tokens[i].as_str();
        i += 1;
        if token == "--" {
            break;
        }
        if !token.starts_with('-') {
            if task {
                return None;
            }
            if agent == "codex" && token == "resume" && !resume {
                resume = true;
            } else if resume && explicit.is_none() && !seen.contains("--last") {
                explicit = Some(uuid(token)?);
            } else {
                if !resume && command(agent, token) {
                    return None;
                }
                task = true;
            }
            continue;
        }
        let (key, inline) = option(agent, token);
        let mut take = || {
            if let Some(value) = inline {
                return Some(value);
            }
            let v = tokens.get(i)?;
            if v.starts_with('-') {
                return None;
            }
            i += 1;
            Some(v.as_str())
        };
        match (agent, key) {
            ("claude", "--session-id" | "--resume" | "-r" | "--continue" | "-c") => {
                if !seen.insert("session") {
                    return None;
                }
                if matches!(key, "--continue" | "-c") {
                    if inline.is_some() {
                        return None;
                    }
                } else if let Some(value) = take() {
                    explicit = Some(uuid(value)?);
                } else if key == "--session-id" {
                    return None;
                }
                continue;
            }
            ("claude", "--name" | "-n") => {
                take()?;
                continue;
            }
            ("codex", "--last" | "--all" | "--include-non-interactive")
                if resume && inline.is_none() =>
            {
                if !seen.insert(key) || (key == "--last" && explicit.is_some()) {
                    return None;
                }
                continue;
            }
            (
                "claude",
                "--dangerously-skip-permissions"
                | "--allow-dangerously-skip-permissions"
                | "--verbose"
                | "--bare"
                | "--restricted"
                | "--safe-mode"
                | "--no-chrome"
                | "--strict-mcp-config"
                | "--disable-slash-commands"
                | "--ax-screen-reader",
            )
            | (
                "codex",
                "--dangerously-bypass-approvals-and-sandbox"
                | "--yolo"
                | "--approve-for-me"
                | "--no-daemon"
                | "--no-alt-screen"
                | "--oss"
                | "--strict-config"
                | "--search",
            ) => {
                if inline.is_some() {
                    return None;
                }
            }
            (_, "--model")
            | (
                "claude",
                "--settings" | "--agent" | "--effort" | "--permission-mode" | "--setting-sources",
            )
            | (
                "codex",
                "--profile" | "--sandbox" | "--ask-for-approval" | "--local-provider" | "--config",
            ) => {
                if !safe_value(key, take()?) {
                    return None;
                }
            }
            _ => return None,
        }
        if !seen.insert(key) {
            return None;
        }
        flags.extend_from_slice(&tokens[start..i]);
    }
    Some(Args {
        agent: agent.into(),
        flags,
        explicit,
    })
}

pub(super) fn resume(agent: &str, flags: &[String], id: &str) -> Option<Vec<String>> {
    let mut saved = parse(agent, flags)?;
    if saved.flags != flags {
        return None;
    }
    saved.flags.push(
        if agent == "claude" {
            "--resume"
        } else {
            "resume"
        }
        .to_owned(),
    );
    saved.flags.push(uuid(id)?);
    Some(saved.flags)
}

#[cfg(test)]
#[path = "ordinary_args_tests.rs"]
mod tests;
