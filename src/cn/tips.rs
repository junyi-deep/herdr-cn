//! Native controls outside the mod renderer use GPUI's window-level tooltip.
use crate::settings::{color, z};
use gpui::*;
use std::time::Duration;

pub fn control(id: impl Into<ElementId>, action: &str) -> Stateful<Div> {
    let name = super::tr(action);
    div()
        .id(id)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(name.clone())
        .focus_visible(|style| style.border_1().border_color(color("accent")))
        .tooltip_show_delay(Duration::from_millis(220))
        .tooltip(move |_, cx| cx.new(|_| Tip(name.clone())).into())
}

struct Tip(String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(color("popover"))
            .text_color(color("foreground"))
            .text_size(z(13.0))
            .max_w(z(300.0))
            .px(z(9.0))
            .py(z(5.0))
            .rounded(z(6.0))
            .border_1()
            .border_color(color("border"))
            .child(self.0.clone())
    }
}
