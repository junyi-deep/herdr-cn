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
        if text.trim() != text
            && let Some(label) = LABELS.get(text.trim())
        {
            return text.replacen(text.trim(), label, 1);
        }
    }
    text.to_owned()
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
        for command in crate::commands::COMMANDS {
            assert!(
                COMMANDS
                    .get(command.name)
                    .is_some_and(|s| s.chars().any(|c| !c.is_ascii())),
                "{}",
                command.name
            );
        }
        for label in ["Repair Herdr CN", "File", "Retry", "Settings…", "Quit", "New Tab"] {
            assert!(LABELS.contains_key(label), "{label}");
        }
        assert_eq!(tr("terminal.send"), "terminal.send");
    }
}
