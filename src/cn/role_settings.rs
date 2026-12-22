//! Claude accepts one --settings. Sending a second one discards the first.
//! Leave the original paths in the crew snapshot. Read the file afresh before
//! a restart and at spawn, with no file contents in errors or temporary files.
use super::{Permission, Target, Value, check_permission_args, folder, json};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const LIMIT: u64 = 2 * 1024 * 1024;
const INVALID: &str = "请检查 --settings 本机 JSON 文件（最大 2 MiB） / Check the local settings JSON file (2 MiB maximum)";
const CONFLICT: &str = "配置文件包含权限、钩子或不支持的配置项，请使用独立的模型与 API 配置 / Settings include permissions, hooks or unsupported options. Use a model and API profile.";

fn load(t: &Target, value: &str) -> Result<(PathBuf, Value), String> {
    if !herdr_cn_runtime::settings_path(value) {
        return Err(INVALID.into());
    }
    let path = if let Some(rest) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix(r"~\"))
    {
        crate::mods::home().join(rest)
    } else {
        Path::new(folder(&t.member)).join(value)
    };
    let regular = |m: std::fs::Metadata| m.is_file() && m.len() <= LIMIT;
    if !path.metadata().is_ok_and(regular) {
        return Err(INVALID.into());
    }
    let f = File::open(&path).map_err(|_| INVALID)?;
    if !f.metadata().is_ok_and(regular) {
        return Err(INVALID.into());
    }
    let mut bytes = Vec::new();
    f.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    let doc: Value = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| INVALID)?;
    if !doc.is_object() {
        return Err(INVALID.into());
    }
    Ok((path, doc))
}

// Only provider-specific variables, never PATH, NODE_OPTIONS, CLAUDE_CONFIG_DIR,
// the proxy, or our team route. Secrets go only to the selected child's env.
fn provider_key(name: &str) -> bool {
    matches!(
        name,
        "ANTHROPIC_API_KEY"
            | "ANTHROPIC_AUTH_TOKEN"
            | "ANTHROPIC_BASE_URL"
            | "ANTHROPIC_MODEL"
            | "ANTHROPIC_SMALL_FAST_MODEL"
            | "CLAUDE_CODE_SUBAGENT_MODEL"
            | "ANTHROPIC_DEFAULT_HAIKU_MODEL"
            | "ANTHROPIC_DEFAULT_SONNET_MODEL"
            | "ANTHROPIC_DEFAULT_OPUS_MODEL"
            | "API_TIMEOUT_MS"
            | "CLAUDE_CODE_MAX_OUTPUT_TOKENS"
            | "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"
            | "CLAUDE_CODE_EFFORT_LEVEL"
            | "MAX_THINKING_TOKENS"
            | "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS"
    )
}

fn merge(mut doc: Value, env: &mut Value) -> Result<Value, String> {
    let obj = doc.as_object_mut().ok_or(INVALID)?;
    obj.remove("$schema");
    let vars = obj.remove("env").unwrap_or_else(|| json!({}));
    let vars = vars.as_object().ok_or(INVALID)?;
    for (name, value) in obj {
        let valid = match name.as_str() {
            "model" | "language" | "effortLevel" | "outputStyle" => {
                value.as_str().is_some_and(|v| {
                    !v.is_empty()
                        && !v.starts_with("sk-")
                        && v.len() <= 200
                        && v.chars()
                            .all(|c| c.is_alphanumeric() || "._:/+@[]- ".contains(c))
                })
            }
            "alwaysThinkingEnabled" | "fastMode" | "spinnerTipsEnabled" => value.is_boolean(),
            _ => false,
        };
        if !valid {
            return Err(CONFLICT.into());
        }
    }
    for (name, val) in vars {
        if !provider_key(name) {
            return Err("--settings 的 env 含小队不支持的变量，请仅保留 API 与模型相关配置 / Unsupported settings.env entry. Use a model and API profile.".into());
        }
        if !val
            .as_str()
            .is_some_and(|s| s.len() <= 16384 && !s.chars().any(char::is_control))
        {
            return Err("--settings 的 env 值必须是单行字符串 / Use single-line string values in settings.env.".into());
        }
    }
    for (name, val) in vars {
        env[name] = val.clone();
    }
    Ok(doc)
}

pub(super) fn apply(t: &Target, argv: &mut Vec<String>, env: &mut Value) -> Result<Value, String> {
    check_permission_args(&t.member, t.permission)?;
    let mut args = t.member.args.iter();
    let mut settings = json!({});
    while let Some(arg) = args.next() {
        let value = if let Some(value) = arg.strip_prefix("--settings=") {
            value
        } else if arg == "--settings" {
            args.next().ok_or(INVALID)?
        } else {
            argv.push(arg.clone());
            continue;
        };
        if t.permission == Permission::Inherit && value.trim_start().starts_with('{') {
            // Existing inline settings on legacy templates are read-only.
            argv.extend(["--settings".into(), value.into()]);
            continue;
        }
        let (path, doc) = load(t, value)?;
        if t.permission == Permission::Inherit {
            if doc["permissions"]["defaultMode"] == "bypassPermissions" {
                return Err(CONFLICT.into());
            }
            argv.extend(["--settings".into(), path.to_str().ok_or(INVALID)?.into()]);
        } else {
            settings = merge(doc, env)?;
        }
    }
    Ok(settings)
}
