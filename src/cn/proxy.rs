//! Settings-only adapter for the existing update transport. Publish probe
//! completion to subscribed panels without coupling it to updater state.
use herdr_cn_update as network;
use std::sync::Mutex;

/// The UI must not block on proxy authentication or a large package probe.
#[derive(Default)]
struct Probe {
    testing: bool,
    result: Option<String>,
}
static PROBE: Mutex<Probe> = Mutex::new(Probe {
    testing: false,
    result: None,
});

pub(super) fn invoke(request: serde_json::Value) -> Result<serde_json::Value, String> {
    let dir = crate::mods::app_dir();
    let mut probe = PROBE.lock().unwrap();
    let settings = match request["op"].as_str() {
        Some("proxy.get") => network::read(&dir)?,
        Some("proxy.set") if !probe.testing => {
            probe.result = None;
            network::save(&dir, request)?
        }
        Some("proxy.test") if !probe.testing => {
            let config = network::read(&dir)?;
            probe.testing = true;
            probe.result = None;
            std::thread::spawn(move || {
                let result = network::test_connection(&dir);
                let mut probe = PROBE.lock().unwrap();
                probe.testing = false;
                probe.result = Some(result.err().unwrap_or_else(|| "ok".into()));
                drop(probe);
                super::changed();
            });
            config
        }
        _ => {
            return Err("未知操作或连接测试正在进行 / Unknown operation or test in progress".into());
        }
    };
    let mut value = settings.public();
    value["testing"] = serde_json::json!(probe.testing);
    value["test"] = serde_json::json!(probe.result);
    Ok(value)
}
