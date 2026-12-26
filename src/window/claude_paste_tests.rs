#[gpui::test]
fn claude_image_keys(cx: &mut gpui::TestAppContext) {
    use crate::layout::{Axis, Content, Node};
    use crate::model::Tab;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    if !running_alone("claude_image_keys") {
        return;
    }
    let screenshot = |width| {
        let mut output = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(width, 32)
            .write_to(&mut output, image::ImageFormat::Bmp)
            .unwrap();
        gpui::ClipboardItem::from(gpui::Image {
            bytes: output.into_inner(),
            format: gpui::ImageFormat::Bmp,
            id: width as u64,
        })
    };
    let row = json!({"address":"t1","created_ms":10,"state":"live","pid":std::process::id(),
        "foreground":{"pid":std::process::id(),"name":"claude.exe","argv":["claude"]}});
    let snapshot = Arc::new(Mutex::new(row.clone()));
    let current = snapshot.clone();
    let core = crate::hc::with_test_rpc(move |req| {
        assert_eq!(req["method"], "terminal.get");
        assert_eq!(req["params"]["terminal"], "t1");
        Some(Ok(current.lock().unwrap().clone()))
    });
    cx.update(gpui_base::init);
    let bindings = cx
        .read(|app| crate::keys::parse(crate::keys::DEFAULTS, app))
        .unwrap();
    cx.update(|app| crate::keys::install(bindings, app));
    let (view, cx) = open_window(
        cx,
        "unused",
        "",
        json!({"id":"root","type":"block","content":{"tab":"active"}}),
    );
    let terminal = view.update_in(cx, |app, window, cx| {
        window.activate_window();
        app.model
            .add_space("s", "one", "/one", Tab::new("a", "", "pa", "t1"));
        let other = Node::block(
            "pb",
            Content::Terminal {
                terminal: "t2".into(),
            },
        );
        assert!(app.model.split_with("pa", Axis::Row, other));
        app.live
            .insert("t2".into(), json!({"state":"live","address":"t2"}));
        app.live.insert("t1".into(), row);
        app.sync(window, cx);
        app.run("pane.focus", json!({"pane":"pa"}), window, cx);
        app.terms["pa"].view.clone()
    });
    cx.run_until_parked();
    terminal.update(cx, |t, cx| t.mock_paste_channel(core, cx));
    cx.update(|window, app| {
        assert!(window.is_window_active());
        assert!(view.read(app).terms["pa"].focus.is_focused(window));
    });
    let keys: &[&str] = if cfg!(target_os = "macos") {
        &["cmd-v", "ctrl-v"]
    } else {
        &["ctrl-v", "shift-insert", "ctrl-shift-v"]
    };
    for (i, key) in keys.iter().enumerate() {
        cx.update(|_, app| app.write_to_clipboard(screenshot(32 + i as u32)));
        cx.simulate_keystrokes(key);
    }
    cx.run_until_parked();
    let frames = terminal.read_with(cx, |t, _| t.take_input_frames());
    assert_eq!(frames.len(), keys.len(), "{frames:?}");
    let dir = crate::mods::app_dir().join("clipboard-images");
    let image_path = |frame: &[u8]| {
        let frame = std::str::from_utf8(frame).unwrap();
        let path = frame
            .strip_prefix("\x1b[200~")
            .unwrap()
            .strip_suffix(" \x1b[201~")
            .unwrap()
            .trim_matches('\'');
        assert_eq!(std::path::Path::new(path).parent(), Some(dir.as_path()));
        assert!(!frame.contains(['\r', '\n']));
        std::path::PathBuf::from(path)
    };
    for (i, frame) in frames.iter().enumerate() {
        let path = image_path(frame);
        assert_eq!(image::image_dimensions(path).unwrap(), (32 + i as u32, 32));
    }
    cx.update(|_, app| app.write_to_clipboard(gpui::ClipboardItem::new_string("draft".into())));
    cx.simulate_keystrokes(keys[0]);
    cx.run_until_parked();
    assert_eq!(
        terminal.read_with(cx, |t, _| t.take_input_frames()),
        [b"\x1b[200~draft\x1b[201~".to_vec()]
    );

    // Two back-to-back commands before the first background decode completes.
    view.update_in(cx, |app, window, cx| {
        for width in [96, 64] {
            cx.write_to_clipboard(screenshot(width));
            app.run("terminal.paste", json!({}), window, cx);
        }
    });
    cx.run_until_parked();
    let queued = terminal.read_with(cx, |t, _| t.take_input_frames());
    assert_eq!(queued.len(), 2);
    for (frame, width) in queued.iter().zip([96, 64]) {
        let path = image_path(frame);
        assert_eq!(image::image_dimensions(path).unwrap(), (width, 32));
    }

    // The old foreground record in the window must not leak the image to a replacement process.
    snapshot.lock().unwrap()["foreground"]["pid"] = json!(std::process::id() + 1);
    cx.update(|_, app| app.write_to_clipboard(screenshot(40)));
    cx.simulate_keystrokes(keys[0]);
    cx.run_until_parked();
    assert!(
        terminal
            .read_with(cx, |t, _| t.take_input_frames())
            .is_empty()
    );
    snapshot.lock().unwrap()["foreground"]["pid"] = json!(std::process::id());
    // A user pressing Enter while an image is being prepared must not leave
    // the attachment in a subsequent prompt.
    view.update_in(cx, |app, window, cx| {
        app.run("terminal.paste", json!({}), window, cx);
        terminal.update(cx, |t, cx| t.send_key("enter", cx).unwrap());
    });
    cx.run_until_parked();
    assert_eq!(
        terminal.read_with(cx, |t, _| t.take_input_frames()),
        [b"\r".to_vec()]
    );
    view.update_in(cx, |app, window, cx| {
        app.run("terminal.paste", json!({}), window, cx);
        app.run("pane.focus", json!({"pane":"pb"}), window, cx);
        assert!(app.terms["pb"].focus.is_focused(window));
    });
    cx.run_until_parked();
    assert!(
        terminal
            .read_with(cx, |t, _| t.take_input_frames())
            .is_empty()
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), keys.len() + 2);
}
