//! Offline repair diagnostics. Retrying revalidates the bundled pair only.
use crate::{
    cn::tr,
    core_bin,
    hc::Core,
    mods::Request,
    settings::{self, color as c},
};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use std::sync::Arc;

pub fn connect() -> Result<Arc<Core>, String> {
    core_bin::validate(&core_bin::bundled())?;
    crate::update::restart_bundled()?;
    let core = Core::connect().map_err(|e| format!("{} · {e:#}", tr("Core connection failed")))?;
    let pin = core_bin::PIN;
    if core.hello["version"] != pin {
        return Err(format!(
            "{} · {} / {pin}",
            tr("Incompatible running Core"),
            core.hello["version"]
        ));
    }
    crate::hc::check(&core.hello).map_err(|e| format!("{} · {e:?}", tr("Incompatible Core protocol")))?;
    Ok(core)
}

struct Setup {
    reason: String,
    busy: bool,
    requests: Option<async_channel::Receiver<Request>>,
}

pub fn open(reason: String, requests: async_channel::Receiver<Request>, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(640.0), px(460.0)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Herdr CN".into()),
            ..Default::default()
        }),
        app_id: Some("herdr-cn".into()),
        ..Default::default()
    };
    cx.open_window(options, |_, cx| {
        cx.new(|_| Setup {
            reason,
            busy: false,
            requests: Some(requests),
        })
    })
    .expect("cannot open repair window");
    cx.activate(true);
}

impl Setup {
    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async { connect() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(core) => {
                        let Some(requests) = this.requests.take() else {
                            return;
                        };
                        crate::open_main(core, requests, cx);
                        window.remove_window();
                    }
                    Err(reason) => {
                        this.reason = reason;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

fn button(id: &'static str, label: String, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(38.0))
        .px(px(18.0))
        .flex()
        .items_center()
        .rounded(px(9.0))
        .cursor_pointer()
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .when(primary, |d| {
            d.bg(c("accent"))
                .text_color(c("accent_foreground"))
                .hover(|s| s.opacity(0.9))
        })
        .when(!primary, |d| {
            d.border_1()
                .border_color(c("border"))
                .text_color(c("foreground"))
                .hover(|s| s.bg(c("raised")))
        })
        .child(label)
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().items_center().justify_center()
            .bg(c("background")).text_color(c("foreground"))
            .font_family(settings::get().ui_font_family.clone())
            .child(div().w(px(528.)).flex().flex_col().gap(px(18.))
                .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(tr("Repair Herdr CN")))
                .child(div().text_size(px(14.)).line_height(px(21.)).text_color(c("blocked")).child(self.reason.clone()))
                .child(div().text_size(px(14.)).line_height(px(21.)).text_color(c("muted")).child(tr("Check permissions and reinstall the full package. Your projects and history are stored separately.")))
                .child(div().flex().gap(px(10.))
                    .child(button("retry",tr(if self.busy {"Connecting…"} else {"Retry"}), true)
                        .when(!self.busy, |d| d.on_click(cx.listener(|this, _, w, cx| this.retry(w, cx)))))
                    .child(button("release",tr("Download installer"),false).on_click(|_, _, cx| cx.open_url("https://github.com/junyi-deep/herdr-cn/releases/latest")))
                    .child(button("quit",tr("Quit"),false).on_click(|_, _, cx| cx.quit()))))
    }
}
