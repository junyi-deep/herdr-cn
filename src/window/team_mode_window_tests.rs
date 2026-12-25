#[test]
fn team_mode_window_requires_confirmed_core_write_before_resume() {
    in_own_process("team_mode_window_interaction");
}

#[gpui::test]
fn team_mode_window_interaction(cx: &mut gpui::TestAppContext) {
    use crate::{cn, model::Tab, mods};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    if !running_alone("team_mode_window_interaction") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        crate::cn::team_mod::NAME,
        r#"import {View,div} from "gpui-kit"; export default class Team extends View {render(){return div();}}"#,
        json!({"id":"test","type":"row","children":[]}),
    );
    let live = Arc::new(Mutex::new(json!([])));
    let current = live.clone();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let log = trace.clone();
    let mut version = 0u64;
    let mut doc = Value::Null;
    let mut conflict = true;
    let mut core = crate::hc::with_test_rpc(move |r| {
        let method = r["method"].as_str().unwrap();
        log.lock().unwrap().push(method.to_string());
        let result = match method {
            "terminal.list" => json!({"terminals":current.lock().unwrap().clone()}),
            "doc.set" => {
                assert_eq!(r["params"]["version"], version);
                version += 1;
                if version == 2 && conflict {
                    conflict = false;
                    return Some(Err(json!({"message":"changed","data":{"kind":"conflict"}})));
                }
                doc = r["params"]["value"].clone();
                json!({"version":version})
            }
            "doc.get" => json!({"version":version,"value":doc}),
            _ => json!({}),
        };
        Some(Ok(result))
    });
    Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
    assert!(cn::start(core.clone()));
    let root = mods::app_dir();
    let key = format!("@shell-{:032x}", 10);
    let id = cn::call(
        json!({"op":"team_create","space":"s","project":root,"name":"Same","layout":[key]}),
        false,
    )
    .unwrap()["id"]
        .clone();
    let rec = json!({"address":"t2","state":"live","labels":{"herdr-cn.slot-team":id,
        "herdr-cn.slot-core":"c","herdr-cn.slot":key,"herdr-cn.slot-owner":key}});
    *live.lock().unwrap() = json!([rec]);
    let review = |action: &str, confirmed: bool| {
        mods::Request::Cn(mods::WindowAction::TeamMode(json!({
        "op":"team_mode_apply","expected":cn::team_mode().unwrap(),"action":action,"confirmed":confirmed})))
    };
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        let slot = this.documents.entry(String::new()).or_default();
        slot.available = true;
        slot.connected = true;
        this.model.add_space(
            "s",
            "Same",
            root.to_str().unwrap(),
            Tab::new("ta", "", "pa", "t1"),
        );
        this.live
            .insert("t1".into(), json!({"address":"t1","state":"live"}));
        this.live.insert("t2".into(), rec);
        let opened = this
            .open_mod_tab(
                &json!({"space":"s","props":{"page":"team","space":"s","project":root,"team":id}}),
                "Demo",
                crate::cn::team_mod::NAME.into(),
                true,
            )
            .unwrap();
        let pane = opened["pane"].as_str().unwrap();
        this.sync(window, cx);
        this.handle(review("keep", false), window, cx);
        assert!(cn::team_enabled());
        assert!(this.model.pane_of("t2").is_none());
        this.handle(review("keep", true), window, cx);
        assert!(!cn::team_enabled());
        assert!(cn::suspended_workspace("s"));
        assert_eq!(this.model.address_of(pane).as_deref(), Some("t2"));
        assert_eq!(this.model.all_addresses(), ["t1", "t2"]);
        assert!(this.team_views().as_array().unwrap().is_empty());
        assert!(
            this.run_as(
                "space.close",
                json!({"id":"s","confirmed":true}),
                false,
                window,
                cx
            )
            .get("error")
            .is_some()
        );
        assert!(
            this.run_as("mod.open", json!({"name":crate::cn::team_mod::NAME}), true, window, cx)
                .get("error")
                .is_some()
        );
        this.handle(review("restore", true), window, cx);
        assert!(!cn::team_enabled(), "a rejected CAS cannot enable dispatch");
        assert_eq!(this.model.address_of(pane).as_deref(), Some("t2"));
        this.handle(review("restore", true), window, cx);
        assert!(cn::team_enabled());
        assert!(!cn::suspended_workspace("s"));
        assert_eq!(this.team_views()[0]["id"], id);
        assert_eq!(this.team_views()[0]["pane"], pane);
        assert_eq!(this.model.all_addresses(), ["t1"]);
    });
    let trace = trace.lock().unwrap();
    assert_eq!(trace.iter().filter(|name| *name == "doc.set").count(), 3);
    assert!(!trace.iter().any(|name| matches!(
        name.as_str(),
        "terminal.run" | "terminal.kill" | "terminal.write" | "terminal.label"
    )));
    drop(trace);
    cn::shutdown();
}
