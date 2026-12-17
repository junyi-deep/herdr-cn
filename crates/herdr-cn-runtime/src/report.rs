//! Single-purpose helper. Never opens the application's DB or starts a scheduler.
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::SystemTime,
};
use uuid::Uuid;

const HELP:&str="herdr-cn-report --spool DIR --message ID [--id STABLE_ID] KIND [BODY] [--to MEMBER|*] [--artifacts REFS] [--verification EVIDENCE] [--session UUID]
  received | processed                    Confirm receipt / processing of a message
  progress | question | error BODY         Progress, request input, or report failure
  message BODY --to MEMBER                 Send a note to another member or '*' for team
  result BODY --artifacts REFS --verification EVIDENCE
  approve BODY --verification EVIDENCE | changes BODY
Use one stable --id per distinct event and reuse it on retries. A queued report is not yet imported.";

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut doc = json!({"id":Uuid::new_v4().simple().to_string()});
    let mut spool = PathBuf::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--spool" => spool = PathBuf::from(args.next().context(HELP)?),
            "--message" | "--id" | "--to" | "--artifacts" | "--verification" | "--session" => {
                doc[&arg[2..]] = json!(args.next().context(HELP)?);
            }
            kind if doc["kind"].is_null() => {
                ensure!(
                    matches!(
                        kind,
                        "received"
                            | "processed"
                            | "progress"
                            | "question"
                            | "error"
                            | "message"
                            | "result"
                            | "approve"
                            | "changes"
                    ),
                    HELP
                );
                doc["kind"] = json!(kind);
            }
            body if doc["body"].is_null() => doc["body"] = json!(body),
            _ => bail!(HELP),
        }
    }
    if doc["session"].is_null()
        && let Ok(session) = env::var("CODEX_THREAD_ID")
        && Uuid::parse_str(&session).is_ok()
    {
        doc["codex_session"] = json!(session);
    }
    ensure!(
        spool.is_absolute() && spool.is_dir(),
        "--spool requires the existing application spool directory"
    );
    herdr_cn_runtime::validate_report(&doc)?;
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let name = format!("{nanos:032}-{}", Uuid::new_v4().simple());
    let tmp = spool.join(format!("{name}.writing"));
    let mut file = File::create_new(&tmp)?;
    file.write_all(&serde_json::to_vec(&doc)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, spool.join(format!("{name}.json")))?;
    #[cfg(unix)]
    File::open(spool)?.sync_all()?;
    println!("{}", json!({"queued":doc["id"]}));
    Ok(())
}
