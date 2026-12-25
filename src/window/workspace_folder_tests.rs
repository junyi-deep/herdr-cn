#[test]
fn workspace_folder_picker_updates_new_team_and_tab_but_not_existing_cwd() {
    in_own_process("workspace_folder_interaction");
}

#[gpui::test]
fn workspace_folder_interaction(cx: &mut gpui::TestAppContext) {
    use crate::layout::{Content, Node};
    use crate::model::Tab;
    use serde_json::json;
    if !running_alone("workspace_folder_interaction") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        "sheet-side",
        r#"import {View,div} from "gpui-kit";
           import {props} from "herdr";
           import {folderItems} from "./folder-menu.js";
           export default class Menu extends View {
             init(){ folderItems(props())[0].action(); }
             render(){ return div(); }
           }"#,
        json!({"id":"main","type":"block","content":{"tab":"active"}}),
    );
    let root = crate::mods::app_dir();
    let old = root.join("before");
    let new = root.join("改目录 after");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    let from = old.to_str().unwrap();
    let to = new.to_str().unwrap();
    view.update_in(cx, |this, window, cx| {
        this.documents.entry(String::new()).or_default().available = true;
        this.model
            .add_space("a", "same", from, Tab::new("one", "", "first", "t1"));
        this.model
            .add_space("b", "same", from, Tab::new("two", "", "second", "t2"));
        this.cwds.insert("t1".into(), "unchanged-cwd".into());
        this.cwds.insert("t2".into(), "other-cwd".into());
        let mut create = Tab::new("form", "", "draft", "");
        create.root = Node::block(
            "draft",
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props: json!({"page":"create","space":"a","project":from}),
            },
        );
        this.model.add_tab_unselected("a", create);
        this.sync(window, cx);
    });
    let prompt = |cx: &mut gpui::VisualTestContext, answer: Option<std::path::PathBuf>| {
        view.update_in(cx, |this, window, cx| {
            this.open_overlay(
                crate::mods::new_overlay_id(),
                json!({"kind":"popup","mod":"sheet-side","props":{
                    "menu":"space","space":"a","machine":null,"project":from
                }}),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        assert!(cx.cx.did_prompt_for_paths());
        cx.cx.simulate_path_prompt_response(|opts| {
            assert!(opts.directories && !opts.files && !opts.multiple);
            answer.map(|p| vec![p])
        });
        cx.run_until_parked();
    };
    prompt(cx, None);
    view.read_with(cx, |this, _| {
        assert_eq!(this.model.space("a").unwrap().folder, from);
        assert!(super::workspace_folder::tab_root(this.model.space("a").unwrap()).is_none());
    });
    prompt(cx, Some(new.clone()));
    view.update_in(cx, |this, window, cx| {
        assert_eq!(this.model.space("a").unwrap().folder, to);
        assert_eq!(this.model.space("b").unwrap().folder, from);
        assert_eq!(this.model.active.as_deref(), Some("b"));
        assert_eq!(this.model.address_of("first").as_deref(), Some("t1"));
        assert_eq!(&this.cwds["t1"], "unchanged-cwd");
        assert_eq!(this.team_views()[0]["project"], to);
        let launch = this
            .prepare_tab(Some("a".into()), "", None, None, None, true, window)
            .unwrap();
        assert_eq!(launch.cwd, to);
        assert!(!launch.follow);
        let explicit = this
            .prepare_tab(
                Some("a".into()),
                "",
                Some(from.into()),
                None,
                None,
                true,
                window,
            )
            .unwrap();
        assert_eq!(explicit.cwd, from);
        let other = this
            .prepare_tab(Some("b".into()), "", None, None, None, true, window)
            .unwrap();
        assert_eq!(other.cwd, "other-cwd");
        assert!(other.follow);
        assert!(
            this.apply_workspace_folder("a", from, from.into(), window, cx)
                .is_err()
        );
        let doc = crate::mirror::Document::capture(&this.model, None);
        let saved = serde_json::to_vec(&doc).unwrap();
        let mut restored = crate::model::Model::default();
        serde_json::from_slice::<crate::mirror::Document>(&saved)
            .unwrap()
            .replace(&mut restored, None);
        let a = restored.space("a").unwrap();
        assert_eq!(super::workspace_folder::tab_root(a).as_deref(), Some(to));
        assert_eq!(restored.space("b").unwrap().folder, from);
        this.documents.get_mut("").unwrap().available = false;
        assert!(
            this.apply_workspace_folder("a", to, from.into(), window, cx)
                .is_err()
        );
    });
}
