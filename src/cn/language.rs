//! Only rendered host labels use this dictionary. The model always keeps
//! protocol keys and command names in their original form.
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

static CHINESE: AtomicBool = AtomicBool::new(!cfg!(test));
static LABELS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut map: HashMap<String, String> =
        serde_json::from_str(include_str!("../../defaults/zh-CN.json")).expect("stock translations");
    map.extend(
        serde_json::from_str::<HashMap<String, String>>(include_str!("labels.json")).expect("native translations"),
    );
    map
});
static COMMANDS: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("commands.json")).expect("commands"));

pub fn activate() {
    CHINESE.store(super::preferences().read().unwrap().locale != "en", Ordering::Relaxed);
}
pub fn chinese() -> bool {
    CHINESE.load(Ordering::Relaxed)
}
pub fn tr(text: &str) -> String {
    if chinese() {
        if let Some(label) = LABELS.get(text) {
            return label.clone();
        }
        if let Some(label) = count_label(text) {
            return label;
        }
        if text.trim() != text
            && let Some(label) = LABELS.get(text.trim())
        {
            return text.replacen(text.trim(), label, 1);
        }
    }
    text.to_owned()
}

fn count_label(text: &str) -> Option<String> {
    if let Some(n) = text.strip_prefix("Zoomed · ").and_then(|s| s.strip_suffix(" panes"))
        && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
    {
        return Some(format!("已放大 · 共 {n} 个窗格"));
    }
    let number = text.strip_prefix("· ").unwrap_or(text);
    let (n, tail) = number.split_once(' ')?;
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match tail {
        "agent" | "agents" => Some(format!("{n} 个智能体")),
        "need you" | "needs you" => Some(format!("· {n} 个待处理")),
        "file" | "files" => Some(format!("{n} 个文件")),
        "tab" | "tabs" => Some(format!("{n} 个标签页")),
        "terminal" | "terminals" => Some(format!("{n} 个终端")),
        "matches" => Some(format!("{n} 个匹配项")),
        _ => None,
    }
}

pub fn command_description(name: &str, original: &str) -> String {
    if chinese()
        && let Some(description) = COMMANDS.get(name)
    {
        return description.clone();
    }
    original.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translation_coverage() {
        assert_eq!(count_label("· 2 need you").as_deref(), Some("· 2 个待处理"));
        assert_eq!(count_label("Zoomed · 3 panes").as_deref(), Some("已放大 · 共 3 个窗格"));
        assert_eq!(count_label("Zoomed · other panes"), None);
        assert_eq!(count_label("1 agent").as_deref(), Some("1 个智能体"));
        assert_eq!(count_label("project files"), None);
        for command in crate::commands::COMMANDS {
            assert!(
                COMMANDS
                    .get(command.name)
                    .is_some_and(|s| s.chars().any(|c| !c.is_ascii())),
                "{}",
                command.name
            );
        }
        for label in [
            "Repair Herdr CN", "File", "Retry", "Settings…", "Quit", "New Tab",
            "Next match (Enter)", "Previous match (Shift+Enter)", "Close search",
            "Restart to install the update", "Open Updates", "What changed",
            "Dismiss update notification", "Dismiss update error", "Core update failed",
            "Updated to", "is ready to install", "is available",
        ] {
            assert!(LABELS.get(label).is_some_and(|s| !s.is_ascii()), "{label}");
        }
        assert_eq!(count_label("17 matches").as_deref(), Some("17 个匹配项"));
        assert_eq!(tr("terminal.send"), "terminal.send");
    }
}
