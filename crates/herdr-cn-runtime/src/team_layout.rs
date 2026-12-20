//! A tab tree references stable role IDs. Shell leaves are opaque presentation
//! slots, never terminal addresses or routes and never part of a template.
use crate::model::{Crew, Mission};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

fn defaults(crew: &Crew) -> Vec<Value> {
    crew.members.iter().map(|m| json!(m.id)).collect()
}

fn validate_tabs(crew: &Crew, tabs: &[Value], allow_shell: bool) -> Result<()> {
    fn visit<'a>(node: &'a Value, depth: usize, leaves: &mut HashSet<&'a str>) -> Result<()> {
        if let Some(id) = node.as_str() {
            ensure!(
                leaves.len() < 64 && leaves.insert(id),
                "最多 64 个窗格，每个位置必须唯一 / Duplicate pane or more than 64 panes"
            );
            return Ok(());
        }
        ensure!(depth < 8, "最多支持 8 层分屏 / Too many nested splits");
        ensure!(
            node.as_object().is_some_and(|obj| {
                obj.keys()
                    .all(|key| matches!(key.as_str(), "axis" | "a" | "b" | "ratio"))
            }) && matches!(node["axis"].as_str(), Some("row" | "column")),
            "分屏布局无效 / Invalid split"
        );
        // Keep implicit halves absent so legacy snapshots still match expected_layout.
        if let Some(ratio) = node.get("ratio") {
            ensure!(
                matches!(ratio.as_u64(), Some(10..=90)),
                "分屏比例必须为 10 至 90 的整数 / Split ratio must be an integer from 10 to 90"
            );
        }
        visit(&node["a"], depth + 1, leaves)?;
        visit(&node["b"], depth + 1, leaves)
    }
    let mut leaves = HashSet::new();
    for tab in tabs {
        visit(tab, 0, &mut leaves)?;
    }
    ensure!(
        crew.members
            .iter()
            .all(|member| leaves.remove(member.id.as_str())),
        "请为所有角色安排位置 / Missing roles in layout"
    );
    ensure!(
        leaves.iter().all(|id| allow_shell
            && id.strip_prefix("@shell-").is_some_and(
                |suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
            )),
        "布局中的角色或终端无效 / Invalid role or shell in layout"
    );
    Ok(())
}

pub fn valid_name(name: &str) -> bool {
    name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

fn names_ok(names: &[String], len: usize) -> bool {
    names.len() == len && names.iter().all(|name| valid_name(name))
}

pub fn validate_template(crew: &Crew) -> Result<()> {
    if !crew.layout.is_empty() {
        validate_tabs(crew, &crew.layout, false)?;
    }
    ensure!(
        crew.tab_names.is_empty() || names_ok(&crew.tab_names, crew.layout.len()),
        "请核对模板标签名称 / Invalid template tab names"
    );
    Ok(())
}

pub fn restore(m: &mut Mission) {
    // Reading alone never modifies legacy or damaged documents.
    if validate_tabs(&m.crew, &m.team_layout, true).is_err() {
        m.team_layout = defaults(&m.crew);
        m.tab_names.clear();
    }
    if !names_ok(&m.tab_names, m.team_layout.len()) {
        m.tab_names = vec![String::new(); m.team_layout.len()];
    }
}

fn assign(m: &mut Mission, req: &Value, tabs: Vec<Value>) -> Result<()> {
    validate_tabs(&m.crew, &tabs, true)?;
    let names: Vec<String> = match req.get("tab_names") {
        Some(value) => {
            serde_json::from_value(value.clone()).context("标签名称无效 / Invalid tab names")?
        }
        None if tabs == m.team_layout && !m.tab_names.is_empty() => {
            std::mem::take(&mut m.tab_names)
        }
        None => vec![String::new(); tabs.len()],
    };
    ensure!(
        names_ok(&names, tabs.len()),
        "标签名称与布局不匹配或超过 64 字符 / Check tab names and length"
    );
    m.team_layout = tabs;
    m.tab_names = names;
    Ok(())
}

fn tabs(value: &Value) -> Result<Vec<Value>> {
    value
        .as_array()
        .cloned()
        .context("小队布局无效 / Invalid team layout")
}

pub fn create(m: &mut Mission, req: &Value) -> Result<()> {
    // Snapshot members and the effective layout separately. The source
    // template's positions no longer constrain edits to this team.
    m.team_layout = std::mem::take(&mut m.crew.layout);
    m.tab_names = std::mem::take(&mut m.crew.tab_names);
    let layout = match req.get("layout") {
        Some(value) => tabs(value)?,
        None if m.team_layout.is_empty() => defaults(&m.crew),
        None => m.team_layout.clone(),
    };
    assign(m, req, layout)
}

pub fn check(m: &Mission, req: &Value) -> Result<()> {
    let names_match = match req.get("expected_tab_names") {
        Some(names) => *names == json!(m.tab_names),
        None => m.tab_names.iter().all(String::is_empty),
    };
    ensure!(
        req["expected_layout"].as_array() == Some(&m.team_layout) && names_match,
        "小队布局已变更，请重新打开 / Team layout changed"
    );
    Ok(())
}

pub fn update(m: &mut Mission, req: &Value, added: Option<&str>) -> Result<()> {
    if let Some(id) = added
        && [
            "layout",
            "expected_layout",
            "tab_names",
            "expected_tab_names",
        ]
        .iter()
        .all(|k| req.get(k).is_none())
    {
        m.team_layout.push(json!(id));
        m.tab_names.push(String::new());
        return validate_tabs(&m.crew, &m.team_layout, true);
    }
    check(m, req)?;
    ensure!(
        req.get("tab_names").is_some() || m.tab_names.iter().all(String::is_empty),
        "请保留标签名称 / Include current tab names"
    );
    assign(m, req, tabs(&req["layout"])?)
}

pub fn remove(m: &mut Mission, id: &str) -> Result<()> {
    fn prune(mut node: Value, id: &str) -> Option<Value> {
        if node.is_string() {
            return (node != id).then_some(node);
        }
        let a = prune(node["a"].take(), id);
        let b = prune(node["b"].take(), id);
        match (a, b) {
            (Some(a), Some(b)) => {
                node["a"] = a;
                node["b"] = b;
                Some(node)
            }
            (a, b) => a.or(b),
        }
    }
    (m.team_layout, m.tab_names) = std::mem::take(&mut m.team_layout)
        .into_iter()
        .zip(std::mem::take(&mut m.tab_names))
        .filter_map(|(tab, name)| prune(tab, id).map(|node| (node, name)))
        .unzip();
    validate_tabs(&m.crew, &m.team_layout, true)
}
