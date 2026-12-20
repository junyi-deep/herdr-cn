// Terminals pane header; props: { pane, terminal, teamSeat? }.

import { View, div, svg, image } from "gpui-kit";
import { h_flex } from "gpui-base";
import { panes, props, run, home } from "herdr";


function folder(cwd) {
  if (!cwd) return "";
  const h = home();
  return cwd === h ? "~" : cwd.startsWith(h + "/") ? "~" + cwd.slice(h.length) : cwd;
}

export default class TerminalsPane extends View {
  button(id, icon, command, args) {
    const label = {"split-right":"Split right","split-down":"Split down",zoom:"Zoom pane",unzoom:"Show all panes",close:"Close pane"}[icon];
    return div()
      .id(id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
      .flex_none()
      .p(4)
      .rounded(5)
      .text_color("#5d6168")
      .cursor_pointer()
      .hover((s) => s.bg("#ffffff0d").text_color("#d6d8db"))
      .focus((s) => s.bg("#ffffff1a").text_color("#d6d8db"))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        run(command, args);
      })
      .child(svg(`mods/pane/${icon}.svg`).size(15));
  }

  render() {
    const { pane, teamSeat } = props() ?? {};
    const p = panes().find(p => p.pane === pane);
    if (!p) return div();
    const g = p.program;
    const where = folder(p.cwd);
    // Shells often put the folder in their title already.
    const title = (teamSeat && p.name) || p.title || "shell";
    const dir = where && !title.includes(where) && !/^[~/]/.test(title) ? where : "";
    return h_flex()
      .id(`tm-head-${pane}`)
      .size_full()
      .pl(teamSeat ? 6 : 12)
      .pr(8)
      .gap(teamSeat ? 4 : 8)
      .items_center()
      .text_size(14)
      .when(teamSeat, el => el.tab_index(0).accessibility_label(title).tooltip(title).focus(s => s.bg("#ffffff0d")))
      .on_click(() => run("pane.focus", { pane }))
      .when(Boolean(g?.icon), (el) =>
        el.child(g.tint ? svg(g.icon).size(16).flex_none().text_color("#d6d8db") : image(g.icon).w(15).h(15).flex_none()),
      )
      .child(div().when(!teamSeat, el => el.flex_none()).when(teamSeat, el => el.min_w(0).flex_shrink(1))
        .max_w(320).truncate().font_semibold().text_color(p.focused ? "#e8e9eb" : "#a9adb3").child(title))
      .child(div().flex_1().min_w(0).truncate().text_color("#8b8f95").child(dir))
      .child(this.button(`th-r-${pane}`, "split-right", "pane.split", { direction: "right", pane }))
      .child(this.button(`th-d-${pane}`, "split-down", "pane.split", { direction: "down", pane }))
      .child(this.button(`th-z-${pane}`, p.zoomed ? "unzoom" : "zoom", "pane.zoom", { pane }))
      .child(this.button(`th-x-${pane}`, "close", "pane.close", { pane }));
  }
}
