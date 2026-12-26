//! A pasted image belongs to one particular foreground CLI. A tab label,
//! past status message or a shell command string is not evidence of a CLI.
use super::{clipboard_file, ordinary_args, ordinary_store};
use crate::hc::Core;
use gpui::Image;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub address: String,
    created: u64,
    root: u64,
    pid: u32,
}

impl Target {
    pub(crate) fn from_record(address: &str, row: &Value) -> Option<Self> {
        if !herdr_cn_runtime::is_local_terminal(address)
            || row["address"] != address
            || row["state"] != "live"
        {
            return None;
        }
        let fg = &row["foreground"];
        let pid = u32::try_from(fg["pid"].as_u64()?).ok().filter(|p| *p > 1)?;
        if !ordinary_args::foreground_claude(fg) {
            return None;
        }
        Some(Self {
            address: address.into(),
            created: row["created_ms"].as_u64()?,
            root: row["pid"].as_u64()?,
            pid,
        })
    }

    pub(crate) fn prepare(&self, core: &Core, dir: &Path, image: Image) -> Result<Staged, String> {
        let path = clipboard_file::stage(dir, image.format, &image.bytes)?;
        let mut staged = Staged {
            path,
            text: String::new(),
            sent: false,
        };
        staged.text = crate::wsl::linux_path_if_active(&staged.path)
            .map_err(|_| "无法转换图片路径 / Could not convert image path")?;
        // The same terminal may already be back at a shell, including when
        // the window still displays the old title. Check after decoding.
        let current = core
            .call_timeout(
                "terminal.get",
                json!({"terminal":self.address}),
                Duration::from_secs(2),
            )
            .ok()
            .and_then(|row| Self::from_record(&self.address, &row));
        if current.as_ref() != Some(self)
            || (crate::wsl::active().is_none() && ordinary_store::gone(self.pid))
        {
            return Err("无法确认原 Claude Code 会话，已取消粘贴 / Cannot verify the original Claude Code session".into());
        }
        Ok(staged)
    }
}

pub(crate) struct Staged {
    path: PathBuf,
    pub text: String,
    pub sent: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.sent {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_current_local_claude_process_even_with_team_labels() {
        let mut row = json!({"address":"t1","pid":110,"created_ms":20,"state":"live",
            "title":"Claude","labels":{"herdr-cn.agent":"claude"}});
        let matches = |row: &Value| Target::from_record("t1", row).is_some();
        for (name, argv) in [
            ("powershell.exe", vec!["powershell", "-Command", "claude"]),
            ("node.exe", vec!["node", "other.js", "claude"]),
            ("claude", vec!["/bin/zsh", "claude"]),
            ("codex", vec!["codex"]),
        ] {
            row["foreground"] = json!({"pid":111,"name":name,"argv":argv});
            assert!(!matches(&row));
        }
        for (name, argv) in [
            (
                "claude.exe",
                vec!["/opt/homebrew/bin/claude", "--model", "sonnet"],
            ),
            ("claude.exe", vec![r"C:\Programs\claude.exe"]),
            (
                "node.exe",
                vec![r"C:\node.exe", r"C:\npm\@anthropic-ai\claude-code\cli.js"],
            ),
            ("npx", vec!["npx", "@anthropic-ai/claude-code"]),
        ] {
            row["foreground"] = json!({"pid":111,"name":name,"argv":argv});
            assert!(matches(&row));
        }
        row["address"] = json!("remote/t1");
        assert!(Target::from_record("remote/t1", &row).is_none());
        assert!(!matches(&row));
        row["address"] = json!("t1");
        row["state"] = json!("exited");
        assert!(!matches(&row));
    }

    #[test]
    fn focused_claude_handles_shipped_paste_keys() {
        // Use an absolute home on Windows as well, with a space to exercise path quoting.
        let home = std::env::temp_dir().join(format!("herdr paste {}", uuid::Uuid::new_v4()));
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "window::tests::claude_image_keys",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("HERDR_CN_HOME", &home)
            .env("HERDR_TEST_WINDOW", "claude_image_keys")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(home);
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success() && log.contains("1 passed"), "{log}");
    }
}
