//! A single-use checkpoint for ordinary local Agent panes. A live PTY always
//! wins. Reopen only a verified native thread whose kept terminal came back as
//! a login shell. No stored shell commands, terminal input or prompts.
use super::{
    adapter, agent_path, launcher, mods, ordinary_args,
    ordinary_store::{self, Saved},
    runtime, sources,
};
use crate::{
    hc::{self, Core},
    layout::{Content, Kind},
    mirror::Document,
    mirror_sync::{self, Outcome, Work},
    model::Model,
};
use herdr_cn_runtime::{SessionSource, SourceMode, is_local_terminal, native};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use uuid::Uuid;

#[path = "ordinary_watch.rs"]
mod monitor;
pub(super) use monitor::{checkpoint, watch};
pub(crate) use monitor::{observe, reconnect};

static SKIPPED: AtomicBool = AtomicBool::new(false);
pub(crate) fn take_warning() -> bool {
    SKIPPED.swap(false, Ordering::Relaxed)
}

pub(super) fn layout(core: &Core, timeout: Duration) -> Option<(Model, u64)> {
    let Outcome::Read(doc, version) = mirror_sync::round_timeout(
        core,
        Work {
            machine: String::new(),
            version: 0,
            write: None,
        },
        timeout,
    )
    .1
    else {
        return None;
    };
    let mut model = Model::default();
    doc.replace(&mut model, None);
    (Document::capture(&model, None) == doc).then_some((model, version))
}

fn id(
    record: &Value,
    agent: &str,
    home: &Path,
    cwd: &Path,
    explicit: Option<String>,
) -> Option<String> {
    let mut ids = HashSet::new();
    let mut add = |s: &str| {
        let id = Uuid::parse_str(s).ok()?;
        if id.is_nil() || !id.to_string().eq_ignore_ascii_case(s) {
            return None;
        }
        ids.insert(id.to_string());
        Some(())
    };
    if let Some(s) = explicit {
        add(&s)?;
    }
    for key in ["status", "report", "reported"] {
        if let Some(s) = record[key]["session_id"].as_str().filter(|v| !v.is_empty()) {
            if let Some(app) = record[key]["app"].as_str()
                && !app.eq_ignore_ascii_case(agent)
                && !(agent == "claude" && app.eq_ignore_ascii_case("claude-code"))
            {
                return None;
            }
            add(s)?;
        }
    }
    let process = match agent {
        "claude" => [&record["foreground"], record].into_iter().find_map(|p| {
            native::claude_process_session(
                home,
                u32::try_from(p["pid"].as_u64()?).ok()?,
                record["created_ms"].as_u64(),
            )
        }),
        "codex" => adapter::codex_session::discover(record, home, cwd),
        _ => return None,
    };
    if let Some(s) = process {
        add(&s)?;
    }
    if ids.len() != 1 {
        return None;
    }
    ids.into_iter().next()
}

fn capture(
    core: &Core,
    r: &Value,
    space: &crate::model::Space,
    tab: &str,
    pane: &str,
    previous: Option<&Saved>,
) -> Option<Saved> {
    let labels = &r["labels"];
    let address = r["address"].as_str()?;
    if r["state"] != "live"
        || r["keep"] != true
        || !is_local_terminal(address)
        || !r["parent"].is_null()
        || labels["herdr.space"] != space.id
        || labels["herdr.tab"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != tab)
        || labels
            .as_object()?
            .iter()
            .any(|(k, v)| k.starts_with("herdr-cn.") && v != "")
    {
        return None;
    }
    let args = ordinary_args::capture(r)?;
    let agent = args.agent;
    let initial_cwd = PathBuf::from(r["cwd"].as_str()?);
    let (_, home) = sources::profile(&agent).ok()?;
    let cwd = r["foreground"]["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| initial_cwd.clone());
    let session = id(r, &agent, &home, &cwd, args.explicit)?;
    let executable = PathBuf::from(agent_path(&agent)?);
    let row = Saved {
        core: core.hello["core"]["id"].as_str()?.to_owned(),
        space: space.id.clone(),
        tab: tab.into(),
        pane: pane.into(),
        address: address.into(),
        launch: labels["herdr.launch"].as_str().unwrap_or_default().into(),
        tab_label: labels["herdr.tab"].as_str().unwrap_or_default().into(),
        created_ms: r["created_ms"].as_u64()?,
        pid: u32::try_from(r["pid"].as_u64()?).ok()?,
        turn: r["turn"].as_u64().unwrap_or(0),
        working: hc::status_word(&r["status"]) == "working",
        folder: space.folder.clone().into(),
        cwd,
        initial_cwd,
        home,
        agent,
        flags: args.flags,
        session,
        executable,
    };
    // Foreground and native registration can change without a new PTY.
    // Re-read them above; avoid rescanning the whole history directory per
    // turn. The launch path still unconditionally revalidates the history.
    if !previous.is_some_and(|old| {
        old.core == row.core
            && old.agent == row.agent
            && old.session == row.session
            && old.executable == row.executable
            && old.cwd == row.cwd
            && old.home == row.home
    }) {
        native::check_session(&row.agent, &row.home, &row.cwd, &row.session).ok()??;
        launcher(&row.agent, &row.executable).ok()?;
    }
    Some(row)
}

fn collect(core: &Core, previous: &[Saved], timeout: Duration) -> Option<Vec<Saved>> {
    let mut list = core
        .call_timeout("terminal.list", json!({}), timeout)
        .ok()?;
    let mut by_addr = HashMap::new();
    for r in list["terminals"].as_array_mut()? {
        if r["state"] != "live" {
            continue;
        }
        let addr = r["address"].as_str()?;
        if is_local_terminal(addr) && by_addr.insert(addr.to_owned(), r.take()).is_some() {
            return None;
        }
    }
    if by_addr.is_empty() {
        return Some(vec![]);
    }
    let (model, _) = layout(core, timeout)?;
    let prior: HashMap<_, _> = previous.iter().map(|s| (s.address.as_str(), s)).collect();
    let mut saved = Vec::new();
    for space in &model.spaces {
        if space.machine.is_some() {
            continue;
        }
        for tab in &space.tabs {
            for p in tab.root.terminals() {
                let Some(row) = p.terminal().and_then(|a| by_addr.get(a)) else {
                    continue;
                };
                let last = prior.get(row["address"].as_str()?).copied();
                if let Some(s) = capture(core, row, space, &tab.id, &p.id, last) {
                    saved.push(s);
                }
            }
        }
    }
    Some(ordinary_store::independent(saved))
}

fn address(model: &Model, s: &Saved) -> bool {
    model.space(&s.space).is_some_and(|space| {
        space.machine.is_none()
            && Path::new(&space.folder) == s.folder
            && space.tab(&s.tab).is_some_and(|t| {
                t.root.find(&s.pane).and_then(|n| n.terminal()) == Some(s.address.as_str())
            })
    }) && model
        .all_addresses()
        .iter()
        .filter(|a| **a == s.address)
        .count()
        == 1
}

fn replace(model: &mut Model, s: &Saved, next: &str) -> Option<()> {
    if !address(model, s) || !is_local_terminal(next) || model.pane_of(next).is_some() {
        return None;
    }
    let p = model.tab_mut(&s.tab)?.root.find_mut(&s.pane)?;
    let Kind::Block {
        content: Content::Terminal { terminal },
    } = &mut p.kind
    else {
        return None;
    };
    *terminal = next.into();
    Some(())
}

fn get(core: &Core, addr: &str) -> Option<Value> {
    core.call_timeout(
        "terminal.get",
        json!({"terminal":addr}),
        Duration::from_secs(2),
    )
    .ok()
}

fn command(s: &Saved) -> Option<Vec<String>> {
    if agent_path(&s.agent).map(PathBuf::from).as_ref() != Some(&s.executable)
        || sources::profile(&s.agent).ok()?.1 != s.home
        || !s.cwd.is_dir()
    {
        return None;
    }
    let mut argv = launcher(&s.agent, &s.executable).ok()?;
    argv.extend(ordinary_args::resume(&s.agent, &s.flags, &s.session)?);
    Some(argv)
}

fn resume(core: &Core, s: &Saved, record: &Value) -> Option<()> {
    if !ordinary_store::parked(s, record) {
        return None;
    }
    let argv = command(s)?;
    let mut env = hc::terminal_env(None).ok()?;
    if runtime()
        .ok()?
        .reserved_sessions(&s.agent)
        .ok()?
        .contains(&s.session)
    {
        return None;
    }
    sources::verify(
        core,
        &s.agent,
        &s.cwd,
        &SessionSource {
            mode: SourceMode::Resume,
            id: s.session.clone(),
        },
        &mut env,
    )
    .ok()?;
    let (mut model, version) = layout(core, Duration::from_secs(2))?;
    if !address(&model, s) || !ordinary_store::parked(s, &get(core, &s.address)?) {
        return None;
    }
    let token = Uuid::new_v4().simple().to_string();
    // Launch with an argument vector. Never send a command to a shell. In
    // case the layout changed, native space adoption still exposes the PTY.
    let mut start = json!({"argv":argv,"cwd":s.cwd,"env":env,"keep":true,"no_parent":true,
        "labels":{"herdr.space":s.space,"herdr.launch":token,"herdr.seen":"0"}});
    if let (Some(cols), Some(rows)) = (record["cols"].as_u64(), record["rows"].as_u64()) {
        start["size"] = json!({"cols":cols,"rows":rows});
    }
    if super::STOPPING.load(Ordering::Acquire) {
        return None;
    }
    let started = core
        .call_timeout("terminal.run", start, Duration::from_secs(5))
        .ok()?;
    let next = started["address"].as_str()?;
    replace(&mut model, s, next)?;
    let new = get(core, next)?;
    if new["state"] != "live"
        || new["address"] != next
        || new["created_ms"].as_u64().is_none_or(|n| n == 0)
        || new["labels"]["herdr.launch"] != token
        || new["labels"]["herdr.space"] != s.space
        || !ordinary_store::parked(s, &get(core, &s.address)?)
    {
        return None;
    }
    let work = Work {
        machine: String::new(),
        version,
        write: Some(Document::capture(&model, None)),
    };
    if !matches!(
        mirror_sync::round_timeout(core, work, Duration::from_secs(3)).1,
        Outcome::Written(..)
    ) {
        return None;
    }
    // Only attach the tab label once the new leaf is committed. A stale
    // document must not force an unadopted PTY into a tab chosen elsewhere.
    let live = get(core, next)?;
    if live["address"] != next
        || live["state"] != "live"
        || live["created_ms"] != new["created_ms"]
        || live["labels"]["herdr.launch"] != token
        || live["labels"]["herdr.space"] != s.space
        || live["labels"]["herdr.tab"]
            .as_str()
            .is_some_and(|tab| !tab.is_empty())
    {
        return None;
    }
    core.call_timeout(
        "terminal.label",
        json!({"terminal":next,"labels":{"herdr.tab":s.tab}}),
        Duration::from_secs(2),
    )
    .ok()?;
    // Use the upstream park semantics. Do not kill a shell or its children.
    if !ordinary_store::parked(s, &get(core, &s.address)?) {
        return None;
    }
    core.call_timeout(
        "terminal.label",
        json!({"terminal":s.address,
        "labels":{"herdr.space":"","herdr.tab":""}}),
        Duration::from_secs(2),
    )
    .ok()?;
    core.call_timeout(
        "terminal.keep",
        json!({"terminal":s.address,"keep":false}),
        Duration::from_secs(2),
    )
    .ok()?;
    Some(())
}

pub(super) fn restore(core: &Core) {
    super::ordinary_names::recover(core);
    let Ok(rows) = ordinary_store::take(&mods::app_dir()) else {
        SKIPPED.store(true, Ordering::Relaxed);
        return;
    };
    // Core may still be starting the replacement shell. Wait for a read-only
    // foreground snapshot, with one deadline shared across all panes. Never
    // retry a launch, even when the RPC response did not reach us.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    for s in &rows {
        if core.hello["core"]["id"] != s.core {
            SKIPPED.store(true, Ordering::Relaxed);
            continue;
        }
        let mut record = get(core, &s.address);
        while let Some(r) = &record {
            if r["created_ms"] != s.created_ms
                || matches!(r["reason"].as_str(), Some("killed" | "exited"))
                || (r["state"] == "live" && r["pid"] == s.pid)
                || ordinary_store::parked(s, r)
                || std::time::Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
            record = get(core, &s.address);
        }
        let Some(r) = record else {
            SKIPPED.store(true, Ordering::Relaxed);
            continue;
        };
        if r["state"] == "live" && r["pid"] == s.pid && r["created_ms"] == s.created_ms {
            continue;
        }
        if r["state"] != "live" || r["created_ms"] != s.created_ms || resume(core, s, &r).is_none()
        {
            SKIPPED.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn saved() -> Saved {
        let dir = std::env::temp_dir();
        Saved {
            core: "c".into(),
            space: "s".into(),
            tab: "a".into(),
            tab_label: "a".into(),
            pane: "p1".into(),
            address: "t1".into(),
            created_ms: 1,
            pid: 42,
            turn: 1,
            working: false,
            folder: dir.clone(),
            home: dir.clone(),
            launch: "l".into(),
            cwd: dir.clone(),
            initial_cwd: dir.clone(),
            executable: dir.join("claude"),
            agent: "claude".into(),
            flags: vec![],
            session: Uuid::new_v4().to_string(),
        }
    }
    #[test]
    fn restore_replaces_only_the_verified_leaf_of_the_original_split() {
        use crate::{layout::Axis, model::Tab};
        let row = saved();
        let mut m = Model::default();
        m.add_space(
            "s",
            "ordinary",
            row.folder.to_str().unwrap(),
            Tab::new("a", "Work", "p1", "t1"),
        );
        assert!(m.split("p1", Axis::Column, "p2", "t2"));
        m.tab_mut("a").unwrap().root.find_mut("p1").unwrap().title = Some("Review".into());
        m.add_tab_unselected("s", Tab::new("b", "Work", "p3", "t3"));
        let original = Document::capture(&m, None);
        for (key, value) in [
            ("space", "elsewhere"),
            ("tab", "b"),
            ("pane", "p2"),
            ("address", "t2"),
            ("folder", "changed"),
        ] {
            let mut bad = json!(row);
            bad[key] = json!(value);
            assert!(replace(&mut m, &serde_json::from_value(bad).unwrap(), "t4").is_none());
        }
        assert!(replace(&mut m, &row, "t2").is_none());
        assert_eq!(original, Document::capture(&m, None));
        replace(&mut m, &row, "t4").unwrap();
        assert_eq!(m.all_addresses(), ["t4", "t2", "t3"]);
        let tab = m.space("s").unwrap().tab("a").unwrap();
        assert_eq!(tab.name, "Work");
        assert_eq!(
            tab.root.find("p1").unwrap().title.as_deref(),
            Some("Review")
        );
        assert!(replace(&mut m, &row, "t5").is_none());
        let mut changed = row.clone();
        changed.address = "t4".into();
        replace(&mut m, &changed, "t1").unwrap();
        assert_eq!(original, Document::capture(&m, None));
    }
    #[test]
    fn failed_core_reads_are_not_an_authoritative_empty_listing() {
        for response in [
            None,
            Some(json!({})),
            Some(json!({"terminals":[{"state":"live"}]})),
            Some(json!({"terminals":[{"state":"live","address":"t1"}]})),
        ] {
            let core = hc::with_test_rpc(move |req| {
                if req["method"] == "terminal.list" {
                    return response.clone().map(Ok);
                }
                Some(Err(json!({"message":"disconnected"})))
            });
            assert!(collect(&core, &[], Duration::from_millis(50)).is_none());
        }
        let core = hc::with_test_rpc(|_| Some(Ok(json!({"terminals":[]}))));
        assert!(
            collect(&core, &[], Duration::from_secs(1))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn conflicting_or_non_session_reports_do_not_provide_recovery_authority() {
        let s = saved();
        let mut r = json!({"status":{"app":"claude","session_id":s.session}});
        let read = |r: &Value| id(r, "claude", &s.home, &s.cwd, Some(s.session.clone()));
        assert_eq!(read(&r), Some(s.session.clone()));
        r["report"] = json!({"session_id":Uuid::new_v4().to_string()});
        assert_eq!(read(&r), None);
        r["report"] = json!({"app":"codex","session_id":s.session});
        assert_eq!(read(&r), None);
        r["report"] = json!({"session_id":"untrusted"});
        assert_eq!(read(&r), None);
    }
}
