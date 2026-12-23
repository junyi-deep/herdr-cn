use super::{
    Destination::{self, NewSpace, NewTab, Space},
    apply,
};
use crate::{
    layout::{Axis, Content, Node, Size},
    mirror::{Document, View},
    model::{Model, Tab},
};
use serde_json::json;

// Deliberately use identical display names. The destination precedes the
// source, so global pane lookup would find a prematurely inserted copy.
fn fixture() -> Model {
    let mut m = Model::default();
    m.add_space("dst", "project", "/two", Tab::new("b", "shell", "p2", "t2"));
    m.add_space("src", "project", "/one", Tab::new("a", "shell", "p1", "t1"));
    m
}

fn target_tab<'a>(space: &'a str, tab: &'a str) -> Destination<'a> {
    Destination::Tab { space, tab }
}

fn round_trip(m: &Model) -> Model {
    let mut reboot = Model::default();
    let doc = Document::capture(m, None);
    doc.replace(&mut reboot, None);
    View::capture(m).apply(&mut reboot);
    assert_eq!(doc, Document::capture(&reboot, None));
    reboot
}

#[test]
fn moving_the_last_tab_keeps_its_tree_and_the_empty_source_workspace() {
    let mut m = fixture();
    m.split("p1", Axis::Column, "p3", "t3");
    m.toggle_zoom("p3");
    m.tab_mut("a")
        .unwrap()
        .rest
        .insert("future".into(), json!(3));
    let root = m.tab("a").unwrap().root.clone();
    assert!(apply(&mut m, "src", "a", None, Space("dst")));
    let mut m = round_trip(&m);
    let src = m.space("src").unwrap();
    assert!(src.active.is_none() && src.tabs.is_empty());
    assert_eq!(src.folder, "/one");
    assert!(m.recent.is_empty());
    assert_eq!(m.active.as_deref(), Some("dst"));
    let tab = m.active_tab().unwrap();
    assert_eq!(tab.root, root);
    assert_eq!(tab.name, "shell");
    assert_eq!(tab.rest["future"], 3);
    assert_eq!(tab.before, ["p1"]);
    assert_eq!(tab.zoomed.as_deref(), Some("p3"));
    assert_eq!(m.all_addresses(), ["t2", "t1", "t3"]);
    assert!(apply(&mut m, "dst", "a", None, Space("src")));
    assert_eq!(m.active_tab().unwrap().root, root);
}

#[test]
fn moving_a_tab_to_a_new_workspace_keeps_terminal_directories_and_selects_a_visible_neighbor() {
    let mut m = fixture();
    m.add_tab("src", Tab::new("c", "away", "p3", "t3"));
    m.add_tab("src", Tab::new("d", "shown", "p4", "t4"));
    m.settle("c", 13);
    m.select_tab("a");
    m.pane_folders.insert("p1".into(), "/one/sub".into());
    let dest = NewSpace {
        id: "new",
        name: "chosen",
        folder: "/elsewhere",
    };
    assert!(apply(&mut m, "src", "a", None, dest));
    assert_eq!(m.pane_folders["p1"], "/one/sub");
    assert_eq!(m.space("src").unwrap().active.as_deref(), Some("d"));
    assert_eq!(m.active_space().unwrap().folder, "/elsewhere");
    assert_eq!(m.active_space().unwrap().name, "chosen");
    assert_eq!(m.active_tab().unwrap().id, "a");
    assert_eq!(m.address_of("p1").as_deref(), Some("t1"));
}

#[test]
fn moving_one_nested_pane_restores_source_focus_and_splits_the_right_destination_leaf() {
    let mut m = fixture();
    m.split("p2", Axis::Column, "p4", "t4");
    m.toggle_zoom("p4");
    m.split("p1", Axis::Row, "p3", "t3");
    m.split("p3", Axis::Column, "p5", "t5");
    m.toggle_zoom("p5");
    let node = m.tab_mut("a").unwrap().root.find_mut("p5").unwrap();
    node.size = Some(Size::Px { px: 150. });
    node.title = Some("custom".into());
    let dest = target_tab("dst", "b");
    assert!(apply(&mut m, "src", "a", Some("p5"), dest));
    let m = round_trip(&m);
    let src = m.tab("a").unwrap();
    assert_eq!(src.focused.as_deref(), Some("p3"));
    assert_eq!(src.before, ["p1"]);
    assert_eq!(src.zoomed, None);
    let dst = m.active_tab().unwrap();
    assert_eq!(dst.id, "b");
    assert_eq!(dst.focused.as_deref(), Some("p5"));
    assert_eq!(dst.zoomed, None);
    let row = dst.root.parent_of("p5").unwrap();
    assert_eq!(row.axis(), Some(Axis::Row));
    assert_eq!(row.children()[0].id, "p4");
    assert_eq!(row.children()[1].title.as_deref(), Some("custom"));
    assert_eq!(row.children()[1].size, None);
    assert_eq!(m.all_addresses(), ["t2", "t4", "t5", "t1", "t3"]);
}

#[test]
fn last_pane_closes_only_its_tab_even_when_it_was_the_last_tab() {
    for target in ["src", "dst"] {
        let mut m = fixture();
        if target == "src" {
            m.add_tab("src", Tab::new("c", "", "p3", "t3"));
        }
        let id = if target == "src" { "c" } else { "b" };
        m.select_tab("a");
        assert!(apply(
            &mut m,
            "src",
            "a",
            Some("p1"),
            target_tab(target, id)
        ));
        let m = round_trip(&m);
        assert!(m.tab("a").is_none());
        assert_eq!(
            m.space("src").unwrap().tabs.len(),
            usize::from(target == "src")
        );
        assert_eq!(m.active_tab().unwrap().id, id);
        assert_eq!(m.focused_pane().as_deref(), Some("p1"));
        assert_eq!(m.address_of("p1").as_deref(), Some("t1"));
    }
}

#[test]
fn moving_a_nonfocused_pane_to_a_new_tab_keeps_original_identity_and_mod_props() {
    let mut m = fixture();
    let viewer = Node::block(
        "view",
        Content::Mod {
            name: "sample".into(),
            props: json!({"key":"test"}),
        },
    );
    m.split_with("p1", Axis::Row, viewer);
    m.focus_pane("p1");
    m.toggle_zoom("p1");
    assert!(apply(
        &mut m,
        "src",
        "a",
        Some("view"),
        NewTab { id: "new" }
    ));
    let m = round_trip(&m);
    assert_eq!(m.active.as_deref(), Some("src"));
    assert_eq!(m.active_tab().unwrap().id, "new");
    assert_eq!(m.focused_pane().as_deref(), Some("view"));
    assert!(
        matches!(m.active_tab().unwrap().root.find("view").unwrap().content(),
        Some(Content::Mod { name, props }) if name == "sample" && props["key"] == "test")
    );
    assert_eq!(m.tab("a").unwrap().focused.as_deref(), Some("p1"));
    assert_eq!(m.tab("a").unwrap().zoomed, None);
    assert_eq!(m.all_addresses(), ["t2", "t1"]);
}

#[test]
fn invalid_moves_do_not_change_document_or_view() {
    let mut m = fixture();
    let doc = Document::capture(&m, None);
    let view = json!(View::capture(&m));
    for (space, tab, pane, dest) in [
        ("src", "a", None, Space("src")),
        ("src", "a", None, Space("gone")),
        (
            "src",
            "a",
            None,
            NewSpace {
                id: "dst",
                name: "x",
                folder: "/new",
            },
        ),
        ("dst", "a", None, Space("src")),
        ("src", "a", Some("p1"), NewTab { id: "new" }),
        ("src", "a", Some("p1"), Space("dst")),
        ("src", "a", Some("p1"), target_tab("src", "a")),
        ("src", "a", Some("p1"), target_tab("src", "b")),
        ("src", "a", Some("p2"), target_tab("dst", "b")),
        ("src", "a", Some("a"), target_tab("dst", "b")),
        ("src", "a", None, target_tab("dst", "b")),
    ] {
        assert!(!apply(&mut m, space, tab, pane, dest));
        assert_eq!(doc, Document::capture(&m, None));
        assert_eq!(view, json!(View::capture(&m)));
    }
}

#[test]
fn remote_moves_require_one_machine_and_qualified_new_ids() {
    let mut m = fixture();
    Document::capture(&m, None).replace(&mut m, Some("r"));
    m.split("r/p1", Axis::Row, "r/p3", "r/t3");
    assert!(!apply(&mut m, "r/src", "r/a", None, Space("dst")));
    assert!(!apply(
        &mut m,
        "r/src",
        "r/a",
        Some("r/p1"),
        target_tab("dst", "b")
    ));
    for id in ["n", "other/n", "r/b", "r/p1", "r/src"] {
        assert!(!apply(&mut m, "r/src", "r/a", Some("r/p1"), NewTab { id }));
    }
    assert!(apply(
        &mut m,
        "r/src",
        "r/a",
        Some("r/p1"),
        NewTab { id: "r/n" }
    ));
    assert!(apply(&mut m, "r/src", "r/n", None, Space("r/dst")));
    assert!(apply(
        &mut m,
        "r/dst",
        "r/n",
        Some("r/p1"),
        target_tab("r/src", "r/a")
    ));
    assert_eq!(m.pane_of("r/t1").as_deref(), Some("r/p1"));
    assert_eq!(m.tab_of("r/p1").unwrap().id, "r/a");
    let doc = Document::capture(&m, Some("r"));
    let mut standalone = Model::default();
    doc.replace(&mut standalone, None);
    assert_eq!(standalone.address_of("p1").as_deref(), Some("t1"));
}
