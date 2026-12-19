use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub duty: String,
    #[serde(default)]
    pub prompt: String,
    pub agent: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub worktree: String,
    #[serde(default)]
    pub cli: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// A durable route. Only the host knows how to verify the binding with Core.
/// Empty terminal/session on a fresh delivery. Never infer ownership from a PTY number.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub mission: String,
    pub task: String,
    pub member: Member,
    pub ownership: String,
    pub terminal: String,
    pub session: String,
    /// One-use permission to label a manually selected terminal. The durable
    /// copy is cleared before the first probe so restarts require matching labels.
    pub bound: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub terminal: String,
    pub session: String,
    pub status: String,
}

#[derive(Debug)]
pub enum Probe {
    Live(Receipt),
    Resumable(Receipt),
    Missing(String),
}

#[derive(Debug)]
pub enum DeliveryError {
    /// Transport has proof no input was submitted. Retry with backoff.
    Retry(String),
    /// Configuration or other persistent problem; operator action needed.
    Failed(String),
    /// Transport cannot rule out write or launch. No automatic replay.
    Uncertain(String),
}

pub trait Transport: Send + 'static {
    /// Open a role's interactive CLI without submitting a prompt. The durable
    /// message ID identifies reports emitted directly from this terminal.
    fn initialize(
        &mut self,
        _target: &Target,
        _key: &str,
        _spool: &std::path::Path,
    ) -> Result<Receipt, DeliveryError> {
        Err(DeliveryError::Failed(
            "Role initialization unavailable".into(),
        ))
    }
    fn probe(&mut self, target: &Target) -> Result<Probe, String>;
    fn deliver(&mut self, target: &Target, prompt: &str) -> Result<Receipt, DeliveryError>;
    /// Restore the session without injecting any user input.
    fn reconnect(&mut self, target: &Target) -> Result<Receipt, String>;
}
