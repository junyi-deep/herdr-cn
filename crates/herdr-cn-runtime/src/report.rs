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

mod mcp;

const HELP:&str="herdr-cn-report [--spool DIR --message ID] [--route OWNER --member ID] [--id STABLE_ID] KIND [BODY] [--to MEMBER|*|user] [--artifacts REFS] [--verification EVIDENCE] [--session UUID]
  Role terminals inherit HERDR_CN_SPOOL, HERDR_CN_MESSAGE, HERDR_CN_ROUTE and HERDR_CN_MEMBER.
  received | processed                    Confirm receipt / processing of a message
  progress | question | error BODY         Progress, request input, or report failure
  message BODY --to MEMBER                 Address @member, '*' for the team, or user
  result BODY --artifacts REFS --verification EVIDENCE
  approve BODY --verification EVIDENCE | changes BODY
Use one stable --id per distinct event and reuse it on retries. A queued report is not yet imported.";

fn main() -> Result<()> {
    let mut args = env::args().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--hook") {
        args.next();
        let agent = args.next().filter(|_| args.next().is_none());
        return herdr_cn_runtime::hooks::run(agent.as_deref());
    }
    if args.peek().is_some_and(|s| s == "--mcp") {
        return mcp::run(args.skip(1).collect());
    }
    let mut doc = json!({"id":Uuid::new_v4().simple().to_string()});
    let mut spool = env::var_os("HERDR_CN_SPOOL")
        .map(PathBuf::from)
        .unwrap_or_default();
    for (field, key) in [
        ("message", "HERDR_CN_MESSAGE"),
        ("route", "HERDR_CN_ROUTE"),
        ("member", "HERDR_CN_MEMBER"),
    ] {
        if let Ok(value) = env::var(key) {
            doc[field] = json!(value);
        }
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--spool" => spool = PathBuf::from(args.next().context(HELP)?),
            "--message" | "--route" | "--member" | "--id" | "--to" | "--artifacts"
            | "--verification" | "--session" => {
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
    enqueue(&spool, &doc)?;
    println!("{}", json!({"queued":doc["id"]}));
    Ok(())
}

fn enqueue(spool: &std::path::Path, doc: &serde_json::Value) -> Result<()> {
    ensure!(
        spool.is_absolute() && spool.is_dir(),
        "--spool requires the existing application spool directory"
    );
    herdr_cn_runtime::validate_report(doc)?;
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let name = format!("{nanos:032}-{}", Uuid::new_v4().simple());
    let tmp = spool.join(format!("{name}.writing"));
    let mut file = File::create_new(&tmp)?;
    file.write_all(&serde_json::to_vec(doc)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, spool.join(format!("{name}.json")))?;
    #[cfg(unix)]
    File::open(spool)?.sync_all()?;
    Ok(())
}
