//! Offline end-to-end test. The child test process has no access to the
//! parent's shell environment, CLI credentials or socket configuration.
#![cfg(target_os = "macos")]

use super::{adapter::Local, replace_core};
use crate::hc::Core;
use herdr_cn_runtime::Runtime;
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

const CHILD_MARKER: &str = "HERDR_CN_TEST_PTY_HOME";
const SESSION: &str = "f0e3799b-4f3d-47a8-89e2-222233334444";

#[test]
#[ignore = "requires HERDR_CN_TEST_CORE and HERDR_CN_TEST_REPORT paths to built binaries"]
fn isolated_core_pty() {
    if let Some(home) = env::var_os(CHILD_MARKER) {
        let root = PathBuf::from(home);
        // Never reach an unverified Core, even if the test runner has a stray marker.
        assert_eq!(env::current_exe().unwrap(), root.join("test-runner"));
        assert_eq!(
            env::var_os("HC_SOCKET").unwrap(),
            root.join("run/test.sock").as_os_str()
        );
        assert!(env::var("HC_SESSION").unwrap().starts_with("test-"));
        assert_eq!(
            env::var_os("XDG_STATE_HOME").unwrap(),
            root.join("state").as_os_str()
        );
        exercise(&root);
        return;
    }

    let core = env::var_os("HERDR_CN_TEST_CORE").expect("path to pinned herdr-core");
    let report = env::var_os("HERDR_CN_TEST_REPORT").expect("path to built herdr-cn-report");
    let session = format!("test-{}", uuid::Uuid::new_v4().simple());
    let root = PathBuf::from("/private/tmp").join(&session);
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    for subdir in ["run", "state", "config", "project"] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(root.join(subdir))
            .unwrap();
    }
    fs::copy(core, root.join("herdr-core")).unwrap();
    fs::copy(report, root.join("herdr-cn-report")).unwrap();
    fs::copy(env::current_exe().unwrap(), root.join("test-runner")).unwrap();

    let isolated = |name: &str| {
        let mut cmd = Command::new(root.join(name));
        cmd.env_clear()
            .current_dir(&root)
            .env(CHILD_MARKER, &root)
            .env("HC_TEST_ISOLATED", "1")
            .env("HC_SESSION", &session)
            .env("HC_SOCKET", root.join("run/test.sock"))
            .env("HC_SETTLE_MS", "0")
            .env("HERDR_CN_HOME", &root)
            .env("HOME", &root)
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .env("LANG", "en_US.UTF-8");
        cmd
    };
    let status = isolated("test-runner")
        .args([
            "--ignored",
            "--exact",
            "cn::real_tests::isolated_core_pty",
            "--nocapture",
            "--test-threads=1",
        ])
        .status();
    // Only this test's randomly named session, private socket and scratch paths.
    let stopped = isolated("herdr-core").args(["server", "stop"]).status();
    let completed = root.join("passed").is_file();
    fs::remove_dir_all(root).unwrap();
    assert!(status.unwrap().success() && completed);
    assert!(stopped.unwrap().success());
}

fn wait_for(runtime: &Runtime, test: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let snap = runtime.request(json!({"op":"snapshot"})).unwrap();
        if test(&snap) {
            return snap;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "PTY test stalled: {snap}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

fn exercise(root: &Path) {
    crate::core_bin::validate(&crate::core_bin::path()).unwrap();
    let core = Core::connect().unwrap();
    crate::hc::check(&core.hello).unwrap();
    replace_core(core.clone());
    let rt = Runtime::start(root.to_owned(), Local).unwrap();
    rt.request(json!({
        "op":"save_crew", "crew":{"id":"crew","name":"PTY integration","members":[
            {"id":"worker","agent":"fixture","role":"tester","cli":"/bin/sh",
             "args":["-c",AGENT,"fixture",root,SESSION]}
        ]}
    }))
    .unwrap();
    rt.request(json!({
        "op":"create","crew":"crew","project":root.join("project"),
        "goal":"检查终端","criteria":"回答抵达原终端",
        "tasks":[{"id":"T1","member":"worker","title":"检查中文与会话恢复"}]
    }))
    .unwrap();
    let first = wait_for(&rt, |s| s["mission"]["state"] == "waiting_user");
    let terminal = &first["tasks"][0]["terminal"];
    assert_eq!(first["tasks"][0]["session"], SESSION);
    let screen = core
        .call("terminal.read", json!({"terminal":terminal}))
        .unwrap();
    assert!(
        screen["text"].as_str().unwrap().contains("终端已连接"),
        "{screen}"
    );
    let record = core
        .call("terminal.get", json!({"terminal":terminal}))
        .unwrap();
    assert_eq!(
        record["labels"]["herdr-cn.route"],
        first["tasks"][0]["owner"]
    );
    rt.shutdown();

    let restored = Runtime::start(root.to_owned(), Local).unwrap();
    let pending = wait_for(&restored, |s| s["questions"][0]["state"] == "open");
    restored
        .request(json!({
            "op":"answer","message":pending["questions"][0]["id"],"body":"确认通过"
        }))
        .unwrap();
    let last = wait_for(&restored, |s| s["mission"]["state"] == "completed");
    assert_eq!(last["tasks"][0]["terminal"], *terminal);
    assert_eq!(last["tasks"][0]["result"], "已验收");
    assert_eq!(last["tasks"][0]["session"], SESSION);
    assert_eq!(
        fs::read_to_string(root.join("project/answer.txt"))
            .unwrap()
            .trim(),
        "Answer: 确认通过"
    );
    assert_eq!(
        core.call("terminal.list", json!({})).unwrap()["terminals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    restored.shutdown();
    fs::write(root.join("passed"), b"ok").unwrap();
}

// Reads only our test's fixed marker and opaque message ID, never executes a prompt.
const AGENT: &str = r#"
set -eu
test -t 0 && test -t 1 || exit 1
stty -echo
printf '终端已连接\n'
report() { "$1/herdr-cn-report" --spool "$1/mission/spool" --message "$2" --session "$3" "$4" "$5"; }
rest=${3#* --message }
dispatch=${rest%% *}
report "$1" "$dispatch" "$2" received ""
report "$1" "$dispatch" "$2" question "允许验收吗？"
while IFS= read -r line; do
    case "$line" in
        "Answer: "*) printf '%s\n' "$line" > answer.txt ;;
        *" --message "*)
            test -f answer.txt || exit 2
            rest=${line#* --message }
            reply=${rest%% *}
            "$1/herdr-cn-report" --spool "$1/mission/spool" --message "$reply" --session "$2" result "已验收" --artifacts answer.txt --verification "test -f answer.txt"
            ;;
    esac
done
"#;
