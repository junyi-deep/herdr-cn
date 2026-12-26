//! Preserve the file-drop protocol. Only Claude decides whether a path is
//! rendered as an image attachment. No Enter, synthetic placeholder or retry.
use super::{TerminalEvent, TerminalView, copied_files};
use crate::cn::claude_paste::Target;
use gpui::{ClipboardEntry, Context, Task, Window};
use serde_json::Value;
use std::{cell::Cell, sync::Arc};

#[derive(Default)]
pub(super) struct Queue {
    generation: Cell<u64>,
    pending: usize,
    bytes: usize,
    tail: Option<Task<()>>,
    #[cfg(test)]
    pub(super) sent: std::cell::RefCell<Vec<Vec<u8>>>,
}

impl Queue {
    pub(super) fn pending(&self) -> bool {
        self.pending != 0
    }

    pub(super) fn invalidate(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }
}

impl TerminalView {
    pub(crate) fn paste_claude(
        &mut self,
        name: &str,
        live: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = live.and_then(|r| Target::from_record(&self.address, r)) else {
            return false;
        };
        // AppWindow can resolve a fallback pane for commands. Never use
        // that fallback for a clipboard attachment.
        if !window.is_window_active() || !self.focus.is_focused(window) {
            return true;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        if copied_files(&item).is_some() || item.text().is_some() {
            if name == "terminal.paste" || cfg!(windows) {
                self.paste_item(item, cx);
                return true;
            }
            return false;
        }
        let Some(image) = item.into_entries().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        }) else {
            return false;
        };
        let (core, channel) = {
            let grid = self.grid.borrow();
            let Some(ch) = grid.channel else { return true };
            (grid.core.clone(), ch)
        };
        let bytes = image.bytes.len();
        let queue = &mut self.image_pastes;
        if queue.pending >= 4 || bytes > (128 << 20) - queue.bytes {
            cx.emit(TerminalEvent::Notice {
                title: "Claude Code".into(),
                body: "待粘贴的图片过多或过大 / Too many or oversized images pending".into(),
            });
            return true;
        }
        queue.pending += 1;
        queue.bytes += bytes;
        let generation = queue.generation.get();
        let previous = queue.tail.take();
        let dir = crate::mods::app_dir().join("clipboard-images");
        queue.tail = Some(cx.spawn_in(window, async move |this, cx| {
            // Order multiple pastes in the same pane even when the first
            // screenshot takes longer to encode than the following ones.
            if let Some(task) = previous {
                task.await;
            }
            let transport = core.clone();
            let result = cx
                .background_executor()
                .spawn(async move { target.prepare(&transport, &dir, image) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.image_pastes.pending -= 1;
                view.image_pastes.bytes -= bytes;
                let current = {
                    let g = view.grid.borrow();
                    g.channel == Some(channel) && Arc::ptr_eq(&core, &g.core)
                };
                if !current
                    || view.lost
                    || view.ended.is_some()
                    || !view.focus.is_focused(window)
                    || !window.is_window_active()
                    || view.image_pastes.generation.get() != generation
                {
                    return;
                }
                match result {
                    Ok(mut file) => {
                        view.paste_paths([std::mem::take(&mut file.text)]);
                        file.sent = true;
                    }
                    Err(body) => cx.emit(TerminalEvent::Notice {
                        title: "Claude Code".into(),
                        body,
                    }),
                }
            });
        }));
        true
    }
}

#[cfg(test)]
impl TerminalView {
    pub(crate) fn mock_paste_channel(
        &mut self,
        core: Arc<crate::hc::Core>,
        cx: &mut Context<Self>,
    ) {
        self.lost = false;
        self.ended = None;
        self.grid.borrow_mut().core = core;
        self.grid.borrow_mut().channel = Some(7);
        self.ingest_test_output(b"\x1b[?2004h", cx);
    }

    pub(crate) fn take_input_frames(&self) -> Vec<Vec<u8>> {
        self.image_pastes.sent.take()
    }
}
