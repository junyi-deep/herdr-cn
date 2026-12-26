use super::*;
use serde_json::json;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("ordinary-store-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn row() -> Saved {
    let home = std::env::temp_dir();
    Saved {
        core: "local".into(),
        space: "sp1".into(),
        tab: "tab1".into(),
        tab_label: "tab1".into(),
        pane: "p1".into(),
        launch: "p1".into(),
        address: "t1".into(),
        created_ms: 321,
        turn: 4,
        working: false,
        pid: 2_000_000_000,
        folder: home.clone(),
        initial_cwd: home.clone(),
        cwd: home.join("subdir"),
        executable: home.join("claude"),
        home,
        agent: "claude".into(),
        flags: vec!["--dangerously-skip-permissions".into()],
        session: Uuid::new_v4().to_string(),
    }
}
fn parked_shell(s: &Saved) -> Value {
    json!({"state":"live","keep":true,"turn":0,"reported":false,"address":"t1","created_ms":321,
        "labels":{"herdr.space":"sp1","herdr.tab":"tab1","herdr.launch":"p1"},
        "cwd":s.initial_cwd,"pid":42,"argv":["/bin/zsh","-l"],
        "foreground":{"name":"zsh","argv":["/bin/zsh","-l"],"pid":42,"cwd":s.initial_cwd}})
}

#[test]
fn checkpoint_is_private_and_exactly_one_consumer_can_claim_it() {
    let tmp = Temp::new();
    let dir = &tmp.0;
    let first = row();
    let mut second = row();
    second.pane = "p2".into();
    second.address = "t2".into();
    second.launch.clear();
    second.tab_label.clear();
    second.folder.clear();
    second.agent = "codex".into();
    second.flags = vec!["--model".into(), "example".into()];
    let rows = [first, second];
    save(dir, &rows).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(dir.join(NAME)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let start = std::sync::Barrier::new(6);
    let saved = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    take(dir).unwrap()
                })
            })
            .collect();
        tasks
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(json!(saved), json!(rows));
    assert!(take(dir).unwrap().is_empty());
    save(dir, &rows).unwrap();
    save(dir, &[]).unwrap();
    assert!(take(dir).unwrap().is_empty());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}

#[test]
fn conflicting_live_panes_do_not_prevent_unrelated_panes_from_recovering() {
    let a = row();
    let mut b = a.clone();
    b.address = "t2".into();
    b.pane = "p2".into();
    b.session.make_ascii_uppercase();
    let mut c = row();
    c.address = "t3".into();
    c.pane = "p3".into();
    let mut d = row();
    d.address = "t4".into();
    d.pane = "p4".into();
    d.cwd = "relative".into();
    let keep = independent(vec![a, b, c, d]);
    assert_eq!(keep.len(), 1);
    assert_eq!(keep[0].address, "t3");
    validate(&keep).unwrap();
}

#[test]
fn forged_ambiguous_or_unfiltered_rows_are_never_restored() {
    let tmp = Temp::new();
    let dir = &tmp.0;
    let first = row();
    let mut second = row();
    second.address = "t2".into();
    second.pane = "p2".into();
    for (field, value) in [
        ("session", json!(first.session.to_uppercase())),
        ("address", json!("t1")),
        ("pane", json!("p1")),
        ("address", json!("remote/t2")),
        ("core", json!("other")),
        ("tab_label", json!("tab2")),
        ("flags", json!(["--api-key", "fixture"])),
        ("flags", json!(["private task"])),
        ("agent", json!("shell")),
        ("session", json!("no-id")),
        ("cwd", json!("relative")),
        ("executable", json!("claude")),
        ("pid", json!(0)),
        ("home", json!("")),
        ("initial_cwd", json!("relative")),
        ("created_ms", json!(0)),
    ] {
        let mut data = json!([first, second]);
        data[1][field] = value;
        let invalid: Vec<Saved> = serde_json::from_value(data.clone()).unwrap();
        assert!(save(dir, &invalid).is_err(), "{field}");
        write(dir, &serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(take(dir).is_err(), "{field}");
        assert!(take(dir).unwrap().is_empty());
    }
    let mut extra = json!([first]);
    extra[0]["task"] = json!("private task");
    for bad in [serde_json::to_vec(&extra).unwrap(), b"[".to_vec()] {
        write(dir, &bad).unwrap();
        assert!(take(dir).is_err());
        assert!(take(dir).unwrap().is_empty());
    }
    assert!(write(dir, &vec![b' '; LIMIT as usize + 1]).is_err());
    write(dir, b"[]").unwrap();
    // An oversized file arriving outside the writer must also fail on read.
    OpenOptions::new()
        .write(true)
        .open(dir.join(NAME))
        .unwrap()
        .set_len(LIMIT + 1)
        .unwrap();
    assert!(take(dir).is_err());
    assert!(take(dir).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn refuses_exposed_files_and_does_not_follow_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let tmp = Temp::new();
    let dir = &tmp.0;
    save(dir, &[row()]).unwrap();
    let path = dir.join(NAME);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(take(dir).is_err());
    let other = dir.join("other");
    fs::write(&other, b"unchanged").unwrap();
    symlink(&other, &path).unwrap();
    assert!(take(dir).is_err());
    symlink(&other, &path).unwrap();
    save(dir, &[row()]).unwrap();
    assert_eq!(fs::read(other).unwrap(), b"unchanged");
    assert_eq!(take(dir).unwrap().len(), 1);
}

#[test]
fn only_a_fresh_empty_shell_at_the_original_address_can_be_replaced() {
    let mut s = row();
    let base = parked_shell(&s);
    assert!(parked(&s, &base));
    let mut retained = base.clone();
    retained["turn"] = json!(s.turn);
    assert!(parked(&s, &retained));
    retained["turn"] = json!(s.turn + 1);
    assert!(!parked(&s, &retained));
    s.working = true;
    assert!(parked(&s, &retained));
    retained["turn"] = json!(s.turn + 2);
    assert!(!parked(&s, &retained));
    s.working = false;
    for (path, value) in [
        ("/address", json!("t2")),
        ("/created_ms", json!(123)),
        ("/state", json!("finished")),
        ("/keep", json!(false)),
        ("/pid", json!(s.pid)),
        ("/turn", json!(1)),
        ("/reported", json!(true)),
        ("/cwd", json!(s.home.join("elsewhere"))),
        ("/foreground", Value::Null),
        ("/foreground/cwd", json!(s.home.join("elsewhere"))),
        ("/foreground/name", json!("node")),
        ("/foreground/argv", json!(["/bin/zsh", "-c", "exit"])),
        ("/foreground/pid", json!(231)),
        ("/argv", json!(["/bin/zsh", "-lic", "exec other"])),
        ("/argv", json!(["claude", "--resume", s.session])),
        ("/labels/herdr.launch", json!("p2")),
        ("/labels/herdr.space", json!("sp2")),
        ("/labels/herdr.tab", json!("tab2")),
    ] {
        let mut r = base.clone();
        *r.pointer_mut(path).unwrap() = value;
        assert!(!parked(&s, &r), "{path}");
    }
    for key in ["herdr-cn.mission", "herdr-cn.route", "herdr-cn.slot-team"] {
        let mut r = base.clone();
        r["labels"][key] = json!("another");
        assert!(!parked(&s, &r));
    }
    let mut moved = base.clone();
    moved["cwd"] = json!(s.cwd);
    moved["foreground"]["cwd"] = json!(s.cwd);
    assert!(parked(&s, &moved));
    moved["labels"] = json!({"herdr.space":"sp1"});
    assert!(!parked(&s, &moved));
    s.launch.clear();
    s.tab_label.clear();
    assert!(parked(&s, &moved));
    s.pid = std::process::id();
    assert!(!parked(&s, &moved));
}

#[test]
fn system_login_shell_may_have_the_macos_bash_process_name() {
    let s = row();
    let mut r = parked_shell(&s);
    r["argv"] = json!(["/bin/sh", "-l"]);
    r["foreground"]["name"] = json!("bash");
    r["foreground"]["argv"] = r["argv"].clone();
    assert_eq!(parked(&s, &r), cfg!(target_os = "macos"));
    for argv in [json!(["/other/sh", "-l"]), json!(["/bin/sh", "-c", "run"])] {
        r["foreground"]["argv"] = argv;
        assert!(!parked(&s, &r));
    }
}

#[test]
fn a_powershell_command_or_unobserved_launch_is_not_an_idle_prompt() {
    for args in [
        json!(["-NoExit", "-Command", "start-agent"]),
        json!(["-NoExit", "-Command", " ".repeat(266)]),
        json!(["-NoExit", "-Command", "__resume", "anything"]),
    ] {
        assert!(!core_prompt(args.as_array().unwrap()));
    }
}

// Point at the unpacked, checksum-verified Windows release when re-pinning
// Core. Check bytes in place without running or copying any Core code here.
#[test]
#[ignore = "requires HERDR_CN_TEST_WINDOWS_CORE pointing at the pinned Windows executable"]
fn released_windows_prompt_matches_only_the_exact_core_hook() {
    let exe = fs::read(std::env::var_os("HERDR_CN_TEST_WINDOWS_CORE").unwrap()).unwrap();
    let marker = b"$global:__hc_prompt";
    let offset = exe
        .windows(marker.len())
        .position(|part| part == marker)
        .unwrap();
    let body = std::str::from_utf8(&exe[offset..offset + 266]).unwrap();
    let mut args = json!(["-NoExit", "-Command", body]);
    assert!(core_prompt(args.as_array().unwrap()));
    args[2] = json!(format!("{body} "));
    assert!(!core_prompt(args.as_array().unwrap()));
    args[2] = json!(format!("{}!", &body[1..]));
    assert!(!core_prompt(args.as_array().unwrap()));
    #[cfg(windows)]
    for name in ["pwsh.exe", "powershell.exe"] {
        let s = row();
        let mut r = parked_shell(&s);
        r["argv"] = json!([name, "-NoExit", "-Command", body]);
        r["foreground"]["name"] = json!(name);
        r["foreground"]["argv"] = r["argv"].clone();
        assert!(parked(&s, &r));
        r["foreground"]["argv"][3] = json!("__resume");
        assert!(!parked(&s, &r));
    }
}
