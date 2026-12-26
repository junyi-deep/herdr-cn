use super::*;
use crate::{Scratch, digest_tree, scratch};
use serde_json::json;

struct Fixture {
    _tmp: Scratch,
    root: PathBuf,
    stage: PathBuf,
    release: Release,
}

impl Fixture {
    fn new() -> Self {
        let tmp = scratch(&std::env::temp_dir()).unwrap();
        let root = tmp.0.join("Herdr 测试");
        let stage = sibling(&root, ".new");
        for (dir, build) in [(&root, "previous"), (&stage, "next")] {
            fs::create_dir_all(dir.join("conpty/x64")).unwrap();
            for name in ["herdr-app.exe", "components.json", "herdr-cn-report.exe"] {
                fs::write(dir.join(name), build).unwrap();
            }
            for name in [
                "herdr-core.exe",
                "conpty/conpty.dll",
                "conpty/x64/OpenConsole.exe",
                "hc.exe",
            ] {
                fs::write(dir.join(name), "fixed").unwrap();
            }
        }
        let release = Release {
            tree: digest_tree(&stage).unwrap(),
            core: "pin".into(),
            ..Default::default()
        };
        Self {
            _tmp: tmp,
            root,
            stage,
            release,
        }
    }
}

#[test]
fn update_lock_is_install_scoped_and_released_on_drop() {
    let Fixture {
        root, stage, _tmp, ..
    } = Fixture::new();
    let lock = reserve(&root).unwrap();
    assert_eq!(
        reserve(&root).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(reserve(&stage).is_ok());
    drop(lock);
    assert!(reserve(&root).is_ok());
}

#[test]
fn retired_components_or_extra_files_preserve_the_backup_after_health_checks() {
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    fs::write(root.join("user-data.txt"), "mine").unwrap();
    install(&root, &stage, &release, "pin", |_, keep| {
        assert!(!keep);
        Ok(())
    })
    .unwrap();
    release.verify_tree(&root).unwrap();
    assert!(backup(&root, &json!({"backup":".old","keep_core":false})).is_none());
    let old = sibling(&root, ".old");
    assert_eq!(fs::read(old.join("user-data.txt")).unwrap(), b"mine");
}

#[test]
fn unchanged_files_and_existing_backup_are_never_renamed_or_deleted() {
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    let old = sibling(&root, ".old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("holder.exe"), "still running").unwrap();
    install_with(
        &root,
        &stage,
        &release,
        "pin",
        |slot, keep| {
            assert_eq!(slot, ".old.1");
            assert!(keep);
            Ok(())
        },
        |from, to| {
            assert_ne!(from, root);
            assert_ne!(to, root);
            assert!(matches!(
                from.file_name().and_then(|n| n.to_str()),
                Some("herdr-app.exe" | "components.json" | "herdr-cn-report.exe")
            ));
            fs::rename(from, to)
        },
    )
    .unwrap();
    assert_eq!(fs::read(old.join("holder.exe")).unwrap(), b"still running");
    let marker = json!({"backup":".old.1","keep_core":true});
    let retired = sibling(&root, ".old.1");
    assert_eq!(backup(&root, &marker), Some(retired.clone()));
    fs::write(retired.join(".moving/extra"), "mine").unwrap();
    assert!(backup(&root, &marker).is_none());
    assert_eq!(
        fs::read(sibling(&root, ".old.1").join("herdr-app.exe")).unwrap(),
        b"previous"
    );
    assert_eq!(
        fs::read(sibling(&root, ".old.1").join("herdr-core.exe")).unwrap(),
        b"fixed"
    );
    assert!(!stage.exists());
    release.verify_tree(&root).unwrap();
}

#[test]
fn interrupted_rotation_reverses_every_prior_move_and_preserves_the_stage() {
    for stop_at in 1..=6 {
        let Fixture {
            root,
            stage,
            release,
            _tmp,
        } = Fixture::new();
        let before = digest_tree(&root).unwrap();
        let count = std::cell::Cell::new(0);
        let error = install_with(
            &root,
            &stage,
            &release,
            "pin",
            |_, _| Ok(()),
            |from, to| {
                count.set(count.get() + 1);
                if count.get() == stop_at {
                    return Err(io::Error::from_raw_os_error(32));
                }
                fs::rename(from, to)
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("File busy"));
        assert_eq!(digest_tree(&root).unwrap(), before);
        release.verify_tree(&stage).unwrap();
        assert!(!sibling(&root, ".old").exists());
    }
}

#[test]
fn stale_or_tampered_stage_cannot_activate_and_post_swap_corruption_rolls_back() {
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    let before = digest_tree(&root).unwrap();
    fs::write(stage.join("components.json"), "forged").unwrap();
    assert!(install(&root, &stage, &release, "pin", |_, _| panic!()).is_err());
    fs::write(stage.join("components.json"), "next").unwrap();
    let result = install_with(
        &root,
        &stage,
        &release,
        "pin",
        |_, _| Ok(()),
        |from, to| {
            fs::rename(from, to)?;
            if to == root.join("herdr-app.exe") && from == stage.join("herdr-app.exe") {
                fs::write(to, "corrupt")?;
            }
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(digest_tree(&root).unwrap(), before);
    assert!(release.verify_tree(&stage).is_err());
}

#[test]
fn different_core_or_conpty_rotates_the_complete_directory_and_rolls_back_on_failure() {
    for component in [
        "herdr-core.exe",
        "conpty/conpty.dll",
        "conpty/x64/OpenConsole.exe",
    ] {
        let Fixture {
            root,
            stage,
            release,
            _tmp,
        } = Fixture::new();
        fs::write(root.join(component), "different bits, same version").unwrap();
        let before = digest_tree(&root).unwrap();
        let result = install_with(
            &root,
            &stage,
            &release,
            "pin",
            |_, keep| {
                assert!(!keep);
                Ok(())
            },
            |from, to| {
                if from == stage {
                    return Err(io::Error::from_raw_os_error(5));
                }
                fs::rename(from, to)
            },
        );
        assert!(result.unwrap_err().to_string().contains("Access denied"));
        assert_eq!(digest_tree(&root).unwrap(), before);
        release.verify_tree(&stage).unwrap();
        install(&root, &stage, &release, "pin", |_, keep| {
            assert!(!keep);
            Ok(())
        })
        .unwrap();
        release.verify_tree(&root).unwrap();
        assert_eq!(digest_tree(&sibling(&root, ".old")).unwrap(), before);
    }
}

#[test]
fn backup_slots_are_bounded_and_marker_cannot_direct_cleanup_elsewhere() {
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    assert_eq!(backup(&root, &json!({})), Some(sibling(&root, ".old")));
    for bad in [
        json!(""),
        json!(".old/../elsewhere"),
        json!("other"),
        json!(true),
        json!(null),
    ] {
        assert!(backup(&root, &json!({"backup":bad})).is_none());
    }
    for slot in BACKUPS {
        assert_eq!(
            backup(&root, &json!({"backup":slot})),
            Some(sibling(&root, slot))
        );
        fs::write(sibling(&root, slot), "do not remove").unwrap();
    }
    assert!(install(&root, &stage, &release, "pin", |_, _| panic!()).is_err());
    for slot in BACKUPS {
        assert_eq!(fs::read(sibling(&root, slot)).unwrap(), b"do not remove");
    }
    release.verify_tree(&stage).unwrap();
}

#[test]
fn failed_marker_or_rollback_retains_a_complete_original_copy() {
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    let before = digest_tree(&root).unwrap();
    assert!(
        install(&root, &stage, &release, "pin", |_, _| Err(
            io::Error::other("blocked")
        ))
        .is_err()
    );
    assert_eq!(digest_tree(&root).unwrap(), before);
    assert!(!sibling(&root, ".old").exists());
    let result = install_with(
        &root,
        &stage,
        &release,
        "pin",
        |_, _| Ok(()),
        |from, to| {
            if to == root.join("herdr-app.exe") {
                return Err(io::Error::from_raw_os_error(32));
            }
            fs::rename(from, to)
        },
    );
    assert!(result.unwrap_err().to_string().contains("Restore failed"));
    let old = sibling(&root, ".old");
    for name in ["herdr-app.exe", "herdr-cn-report.exe", "components.json"] {
        assert_eq!(fs::read(old.join(name)).unwrap(), b"previous");
    }
}

#[cfg(windows)]
#[test]
fn held_image() {
    if std::env::var_os("HERDR_TEST_INSTALL_HOLD").is_some() {
        io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn running_windows_image_held_core_and_conpty_survive_the_swap() {
    use std::{
        os::windows::fs::OpenOptionsExt,
        process::{Command, Stdio},
    };
    let Fixture {
        root,
        stage,
        release,
        _tmp,
    } = Fixture::new();
    let exe = root.join("herdr-app.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let old = sibling(&root, ".old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("holder.exe"), "previous holder").unwrap();
    let handles = [
        old.join("holder.exe"),
        root.join("herdr-core.exe"),
        root.join("conpty/conpty.dll"),
        root.join("conpty/x64/OpenConsole.exe"),
    ]
    .map(|p| {
        fs::File::options()
            .read(true)
            .share_mode(1)
            .open(p)
            .unwrap()
    });
    assert!(fs::remove_file(old.join("holder.exe")).is_err());
    let mut child = Command::new(&exe)
        .current_dir(&root)
        .env("HERDR_TEST_INSTALL_HOLD", "1")
        .args(["--exact", "windows_install::tests::held_image"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let result = install(&root, &stage, &release, "pin", |_, _| Ok(()));
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    result.unwrap();
    release.verify_tree(&root).unwrap();
    assert_eq!(handles[0].metadata().unwrap().len(), 15);
}
