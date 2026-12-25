//! Identity of the shipped team surface. This is not the application name,
//! a Core label prefix or an MCP server identifier. Resolve old references
//! before loading code, never by granting a second VM the same capabilities.
use crate::layout::{Content, Node};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

pub(crate) const NAME: &str = "herdr-team";
pub(crate) const LEGACY: &str = "herdr-cn";

/// Resolve shortcuts across layout generations. A real user-defined child
/// always wins and an unrelated block with the other ID is never selected.
pub(crate) fn panel<'a>(root: &Node, stack: &str, id: &'a str) -> &'a str {
    let alternate = match (stack, id) {
        ("panel-body", LEGACY) => NAME,
        ("panel-body", NAME) => LEGACY,
        _ => return id,
    };
    let children = root.find(stack).map(Node::children).unwrap_or_default();
    if !children.iter().any(|n| n.id == id)
        && children.iter().any(|n| {
            n.id == alternate && matches!(n.content(), Some(Content::Mod{name,..}) if name == NAME)
        })
    {
        return alternate;
    }
    id
}

/// Old documents may be shared with the Core or loaded from custom layouts.
/// Resolve only typed mod references, not arbitrary names, labels or props.
pub(crate) fn read_name<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let name = String::deserialize(input)?;
    Ok(if name == LEGACY {
        NAME.to_owned()
    } else {
        name
    })
}

/// Called after shorthand expansion. Do not rewrite a user-owned block ID,
/// a terminal command, a destination name or a nested overlay payload.
pub(crate) fn command(op: &str, args: &mut Value) {
    let key = match op {
        "mod.open" | "mod.clone" => "name",
        "tab.new" | "pane.split" => "mod",
        _ => return,
    };
    if args.get(key).and_then(Value::as_str) == Some(LEGACY) {
        args[key] = Value::from(NAME);
    }
}

pub(crate) fn overlay(spec: &mut Value) -> &str {
    if spec["mod"] == LEGACY {
        spec["mod"] = Value::from(NAME);
    }
    spec["mod"].as_str().unwrap_or_default()
}

/// Local storage is keyed by (namespace, props hash). Keep all existing
/// per-instance stores in place, including the role list and composer size.
pub(crate) fn storage(name: &str) -> &str {
    if name == NAME { LEGACY } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::HeaderContent;
    use serde_json::json;

    #[gpui::test]
    fn both_keymap_sections_match_the_shipped_instance(cx: &mut gpui::TestAppContext) {
        for (section, expected) in [
            ("mod:herdr-cn", NAME),
            ("mod:herdr-team", NAME),
            ("mod:herdr-cn-edited", "herdr-cn-edited"),
        ] {
            let keys = json!({(section): {"f6": "app.help"}}).to_string();
            let bindings = cx.read(|cx| crate::keys::parse(&keys, cx)).unwrap();
            let predicate = gpui::KeyBindingContextPredicate::Equal("mod".into(), expected.into());
            assert_eq!(bindings[0].predicate().as_deref(), Some(&predicate));
        }
    }

    #[test]
    fn old_shortcuts_and_old_stacks_work_without_renaming_custom_blocks() {
        let block = |id: &str, name: &str| json!({"id":id,"type":"block","content":{"mod":name}});
        let stack = |children: Vec<Value>| {
            serde_json::from_value::<Node>(json!({
                "id":"panel-body","type":"stack","children":children
            }))
            .unwrap()
        };
        for (current, alias) in [(LEGACY, NAME), (NAME, LEGACY)] {
            assert_eq!(
                panel(&stack(vec![block(current, current)]), "panel-body", alias),
                current
            );
            assert_eq!(
                panel(&stack(vec![block(current, "files")]), "panel-body", alias),
                alias
            );
            assert_eq!(
                panel(
                    &stack(vec![block(current, current), block(alias, "files")]),
                    "panel-body",
                    alias
                ),
                alias
            );
        }
    }

    #[test]
    fn old_layout_routes_to_one_real_module_and_retains_the_exact_pane() {
        let props = json!({"team":"herdr-cn","name":"herdr-cn","nested":{"mod":"herdr-cn"}});
        for name in [NAME, LEGACY] {
            let content = json!({"mod":name,"props":props});
            let n: Node = serde_json::from_value(json!({
                "id":LEGACY,"type":"block","content":content
            }))
            .unwrap();
            assert_eq!(n.id, LEGACY);
            assert!(
                matches!(n.content(), Some(Content::Mod{name,props:p}) if name==NAME && *p==props)
            );
            let header: HeaderContent = serde_json::from_value(content).unwrap();
            assert!(matches!(header, HeaderContent::Mod{name,props:p} if name==NAME && p==props));
            let stored = serde_json::to_value(n).unwrap();
            assert_eq!(stored["content"]["mod"], NAME);
            assert_eq!(stored["content"]["props"], props);
        }
        let other: Content = serde_json::from_value(json!({"mod":"herdr-cn-edited"})).unwrap();
        assert!(matches!(other, Content::Mod{name,..} if name=="herdr-cn-edited"));
        assert_eq!(storage(NAME), LEGACY);
        assert_eq!(storage("herdr-team-copy"), "herdr-team-copy");
    }

    #[test]
    fn commands_translate_only_module_references() {
        for op in [
            "mod.open",
            "mod.clone",
            "tab.new",
            "pane.split",
            "tab.rename",
            "space.new",
        ] {
            let mut args = json!({"mod":LEGACY,"name":LEGACY,"as":LEGACY,"props":{"mod":LEGACY}});
            command(op, &mut args);
            assert_eq!(args["mod"] == NAME, matches!(op, "tab.new" | "pane.split"));
            assert_eq!(args["name"] == NAME, matches!(op, "mod.open" | "mod.clone"));
            assert_eq!(args["as"], LEGACY);
            assert_eq!(args["props"]["mod"], LEGACY);
        }
        let mut spec = json!({"mod":LEGACY,"props":{"mod":LEGACY}});
        assert_eq!(overlay(&mut spec), NAME);
        assert_eq!(spec["props"]["mod"], LEGACY);
        assert!(crate::mods::shipped(NAME));
        assert!(!crate::mods::shipped(LEGACY));
    }
}
