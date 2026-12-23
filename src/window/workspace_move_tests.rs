#[test]
fn workspace_moves_from_context_menus_keep_the_original_terminals() {
    in_own_process("workspace_move_interaction");
}

#[gpui::test]
fn workspace_move_interaction(cx: &mut gpui::TestAppContext) {
    use crate::{
        cn,
        layout::Axis,
        mirror::Document,
        model::{Model, Tab},
        mods,
    };
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    if !running_alone("workspace_move_interaction") {
        return;
    }
    cx.update(gpui_base::init);
    // Keep the shipped menu and dialog. This layout only omits the terminal
    // renderer, which would otherwise attach viewers to the fake Core.
    let (view, cx) = open_window(
        cx,
        "unused",
        "export default () => null;",
        json!({"id":"test","type":"row","children":[]}),
    );
    let root = std::path::absolute(mods::app_dir()).unwrap();
    let from = root.join("one");
    let first = from.join("project one");
    let to = root.join("two");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    let mut model = Model::default();
    model.add_space(
        "src",
        "same",
        from.to_str().unwrap(),
        Tab::new("a", "shell", "p1", "t1"),
    );
    assert!(model.split("p1", Axis::Column, "p2", "t2"));
    model.add_space(
        "dst",
        "same",
        to.to_str().unwrap(),
        Tab::new("b", "shell", "p3", "t3"),
    );
    model.select_tab("a");
    let mut live = Vec::new();
    for (address, pane, space, tab, cwd) in [
        ("t1", "p1", "src", "a", &first),
        ("t2", "p2", "src", "a", &from),
        ("t3", "p3", "dst", "b", &to),
    ] {
        model
            .pane_folders
            .insert(pane.into(), cwd.to_str().unwrap().into());
        live.push(json!({
            "address":address, "state":"live", "created_ms":1, "keep":true, "cwd":cwd,
            "labels":{"herdr.space":space, "herdr.tab":tab, "herdr.launch":pane}
        }));
    }
    let initial = Document::capture(&model, None);
    let mut doc = json!(initial);
    let mut version = 0u64;
    let mut records = live.clone();
    let trace = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = trace.clone();
    let competing_write = Arc::new(Mutex::new(None::<Document>));
    let competing = competing_write.clone();
    let mut core = crate::hc::with_test_rpc(move |r| {
        let p = &r["params"];
        let method = r["method"].as_str().unwrap();
        // The presentation-only "where" label is written independently.
        if method == "doc.set"
            || (method == "terminal.label"
                && (p["labels"]["herdr.space"].is_string() || p["labels"]["herdr.tab"].is_string()))
            || matches!(
                method,
                "terminal.run" | "terminal.kill" | "terminal.send" | "terminal.write"
            )
        {
            log.lock().unwrap().push(r.clone());
        }
        let result = match method {
            "terminal.list" => json!({"terminals":records}),
            "terminal.get" | "terminal.label" => {
                let record = records
                    .iter_mut()
                    .find(|rec| rec["address"] == p["terminal"])?;
                if let Some(labels) = p["labels"].as_object() {
                    record["labels"]
                        .as_object_mut()
                        .unwrap()
                        .extend(labels.clone());
                }
                record.clone()
            }
            "doc.get" => json!({"version":version,"value":doc}),
            "doc.set" => {
                if let Some(other) = competing.lock().unwrap().take() {
                    doc = json!(other);
                    version += 1;
                }
                if p["version"] != version {
                    return Some(Err(json!({"message":"changed","data":{"kind":"conflict"}})));
                }
                version += 1;
                doc = p["value"].clone();
                json!({"version":version})
            }
            _ => json!({}),
        };
        Some(Ok(result))
    });
    Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
    assert!(cn::start(core.clone()));
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        this.model = model;
        let slot = this.documents.entry(String::new()).or_default();
        slot.available = true;
        slot.connected = true;
        slot.document = Some(initial.clone());
        for rec in live {
            let addr = rec["address"].as_str().unwrap().to_owned();
            this.cwds
                .insert(addr.clone(), rec["cwd"].as_str().unwrap().into());
            this.live.insert(addr, rec);
        }
        this.sync(window, cx);
    });
    let paint = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
    };
    let keys = |cx: &mut gpui::VisualTestContext, sequence: &str| {
        for key in sequence.split_whitespace() {
            cx.simulate_keystrokes(key);
            paint(cx);
        }
    };
    let menu = |cx: &mut gpui::VisualTestContext, kind: &str, sequence: &str| {
        view.update_in(cx, |this, window, cx| {
            let target = if kind == "tab" {
                json!({"id":"a", "space":this.model.space_of("p1").unwrap().id})
            } else {
                this.terminal_menu_target("p2", "t2")
            };
            this.open_menu(kind, target, None, window, cx);
        });
        paint(cx);
        keys(cx, sequence);
    };
    let dialog = |cx: &mut gpui::VisualTestContext, kind: &str| {
        view.read_with(cx, |this, _| {
            let slot = &this.overlays.last().expect("move dialog").slot;
            let inst = &this.copies[slot].inst;
            assert_eq!(inst.name, "cn-move");
            assert_eq!(inst.props["kind"], kind);
            inst.props.clone()
        })
    };
    let check_write = |cx: &mut gpui::VisualTestContext, terms: &[&str]| {
        let changes = std::mem::take(&mut *trace.lock().unwrap());
        assert_eq!(changes.len(), 1 + terms.len(), "{changes:?}");
        assert_eq!(changes[0]["method"], "doc.set");
        view.read_with(cx, |this, _| {
            assert_eq!(
                changes[0]["params"]["value"],
                json!(Document::capture(&this.model, None))
            );
            for term in terms {
                let call = changes[1..]
                    .iter()
                    .find(|item| item["params"]["terminal"] == *term)
                    .expect("only moved terminal labels should change");
                assert_eq!(call["method"], "terminal.label");
                let pane = this.model.pane_of(term).unwrap();
                let labels = &call["params"]["labels"];
                assert_eq!(
                    labels["herdr.space"],
                    this.model.space_of(&pane).unwrap().id
                );
                assert_eq!(labels["herdr.tab"], this.model.tab_of(&pane).unwrap().id);
            }
        });
    };
    paint(cx);
    menu(cx, "tab", "down down enter");
    dialog(cx, "tab");
    keys(cx, "down escape");
    view.read_with(cx, |this, _| {
        assert!(this.overlays.iter().all(|o| !o.kind.modal_keys()));
        assert_eq!(Document::capture(&this.model, None), initial);
    });
    assert!(trace.lock().unwrap().is_empty());

    // Focus is on p2, but a new workspace must default to p1's directory.
    menu(cx, "tab", "down down down enter");
    assert_eq!(dialog(cx, "new-space")["folder"], json!(first));
    keys(cx, "escape");
    assert!(trace.lock().unwrap().is_empty());

    menu(cx, "tab", "down down enter");
    keys(cx, "down enter");
    check_write(cx, &["t1", "t2"]);
    view.read_with(cx, |this, _| {
        assert!(this.model.space("src").unwrap().tabs.is_empty());
        assert_eq!(this.model.active.as_deref(), Some("dst"));
        assert_eq!(this.model.active_tab().unwrap().id, "a");
    });

    menu(cx, "pane", "down down down down down enter");
    check_write(cx, &["t2"]);
    let detached = view.read_with(cx, |this, _| {
        let tab = this.model.active_tab().unwrap();
        assert_eq!(tab.focused.as_deref(), Some("p2"));
        assert_eq!(this.model.tab_of("p1").unwrap().id, "a");
        assert_eq!(this.model.space("dst").unwrap().tabs.len(), 3);
        tab.id.clone()
    });

    // Search by terminal to distinguish two same-named tabs.
    menu(cx, "pane", "down down down down enter");
    dialog(cx, "pane");
    keys(cx, "enter t 3 enter");
    check_write(cx, &["t2"]);
    view.read_with(cx, |this, _| {
        assert!(this.model.tab(&detached).is_none());
        assert_eq!(this.model.tab_of("p2").unwrap().id, "b");
        assert_eq!(this.model.tab_of("p3").unwrap().id, "b");
    });

    // Open a background tab's menu. Its first pane, the workspace and the
    // active pane all have different folders.
    menu(cx, "tab", "down down down enter");
    assert_eq!(dialog(cx, "new-space")["folder"], json!(first));
    keys(cx, "enter enter");
    check_write(cx, &["t1"]);
    view.read_with(cx, |this, _| {
        assert_eq!(this.model.spaces.len(), 3);
        assert_eq!(
            this.model.active_space().unwrap().folder,
            first.to_str().unwrap()
        );
        assert_eq!(this.model.active_tab().unwrap().id, "a");
        for (pane, terminal) in [("p1", "t1"), ("p2", "t2"), ("p3", "t3")] {
            assert_eq!(this.model.address_of(pane).as_deref(), Some(terminal));
        }
        assert!(this.pending_launches.is_empty() && this.closing_terminals.is_empty());
    });

    // A different workspace replacing the selected row must not inherit
    // selection, even if its name and position are identical.
    menu(cx, "tab", "down down enter");
    dialog(cx, "tab");
    keys(cx, "down");
    view.update_in(cx, |this, window, cx| {
        this.model.space_mut("dst").unwrap().id = "replacement".into();
        this.sync(window, cx);
    });
    paint(cx);
    keys(cx, "enter escape");
    view.update_in(cx, |this, window, cx| {
        assert!(this.workspace_move.is_none());
        assert!(this.model.space("replacement").unwrap().tab("a").is_none());
        assert_eq!(this.model.active_tab().unwrap().id, "a");
        this.model.space_mut("replacement").unwrap().id = "dst".into();
        this.sync(window, cx);
    });
    assert!(trace.lock().unwrap().is_empty());

    // A Core address can be reused without changing its tab or pane. The
    // process occupying that address now did not participate in the review.
    menu(cx, "tab", "down down enter");
    dialog(cx, "tab");
    view.update_in(cx, |this, _, _| {
        this.live.get_mut("t1").unwrap()["created_ms"] = json!(2);
    });
    keys(cx, "enter");
    view.read_with(cx, |this, _| {
        assert!(this.workspace_move.is_none());
        assert_eq!(
            this.model.active_space().unwrap().folder,
            first.to_str().unwrap()
        );
        assert_eq!(this.model.address_of("p1").as_deref(), Some("t1"));
        assert!(this.model.space("src").unwrap().tabs.is_empty());
    });
    assert!(trace.lock().unwrap().is_empty());

    // The other screen wins the CAS. Its directory tree includes a rename,
    // so reverting to the local pre-move snapshot would also fail this test.
    let (authority, version) = view.update_in(cx, |this, _, _| {
        this.live.get_mut("t1").unwrap()["created_ms"] = json!(1);
        let mut other = Model::default();
        Document::capture(&this.model, None).replace(&mut other, None);
        other.space_mut("src").unwrap().name = "Renamed elsewhere".into();
        (Document::capture(&other, None), this.documents[""].version)
    });
    menu(cx, "tab", "down down enter");
    dialog(cx, "tab");
    *competing_write.lock().unwrap() = Some(authority.clone());
    keys(cx, "enter");
    paint(cx);
    let calls = std::mem::take(&mut *trace.lock().unwrap());
    assert_eq!(
        calls.len(),
        1,
        "no relabel, relaunch, close or retry: {calls:?}"
    );
    assert_eq!(calls[0]["method"], "doc.set");
    assert_eq!(calls[0]["params"]["version"], version);
    view.read_with(cx, |this, _| {
        let slot = &this.documents[""];
        assert_eq!(slot.version, version + 1);
        assert_eq!(slot.document.as_ref(), Some(&authority));
        assert!(slot.pending.is_none());
        assert_eq!(Document::capture(&this.model, None), authority);
        assert_eq!(this.model.active_tab().unwrap().id, "a");
        assert_eq!(this.model.focused_pane().as_deref(), Some("p1"));
        assert!(this.pending_launches.is_empty() && this.closing_terminals.is_empty());
    });
    cn::shutdown();
}

#[test]
fn pane_move_popup_uses_the_clicked_terminal() {
    in_own_process("pane_move_right_click");
}

#[gpui::test]
fn pane_move_right_click(cx: &mut gpui::TestAppContext) {
    use crate::{layout::Axis, model::Tab};
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px, size};
    use serde_json::json;
    if !running_alone("pane_move_right_click") {
        return;
    }
    cx.update(gpui_base::init);
    let (view, cx) = open_window(
        cx,
        "unused",
        "export default () => null;",
        json!({
            "id":"main", "type":"block", "content":{"tab":"active", "pane":{
                "gap":1, "header":{"content":{"mod":"sheet-pane"},"height":32}
            }}
        }),
    );
    cx.simulate_resize(size(px(900.), px(500.)));
    cx.run_until_parked();
    view.update_in(cx, |this, window, cx| {
        this.model
            .add_space("s", "one", "/one", Tab::new("a", "", "p1", "t1"));
        assert!(this.model.split("p1", Axis::Row, "p2", "t2"));
        this.documents.entry(String::new()).or_default().available = true;
        for addr in ["t1", "t2"] {
            this.live.insert(
                addr.into(),
                json!({"address":addr,"created_ms":1,"state":"live"}),
            );
        }
        this.sync(window, cx);
    });
    let paint = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    paint(cx);
    let bounds = view.read_with(cx, |this, _| {
        assert_eq!(this.model.focused_pane().as_deref(), Some("p2"));
        this.bounds.borrow()["p1"]
    });
    for pos in [
        point(bounds.center().x, bounds.top() + px(8.)),
        bounds.center(),
    ] {
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
        paint(cx);
        view.read_with(cx, |this, _| {
            let popup = this.overlays.last().expect("pane context menu");
            let props = &this.copies[&popup.slot].inst.props;
            assert_eq!(props["target"]["pane"], "p1");
            assert_eq!(props["target"]["terminal"], "t1");
        });
        for key in ["down", "down", "down", "down", "enter"] {
            cx.simulate_keystrokes(key);
            paint(cx);
        }
        view.read_with(cx, |this, _| {
            let dialog = this.overlays.last().expect("destination picker");
            let inst = &this.copies[&dialog.slot].inst;
            assert_eq!(inst.name, "cn-move");
            assert_eq!(inst.props["source"]["pane"], "p1");
        });
        cx.simulate_keystrokes("escape");
        paint(cx);
        view.read_with(cx, |this, _| assert!(this.workspace_move.is_none()));
    }
}
