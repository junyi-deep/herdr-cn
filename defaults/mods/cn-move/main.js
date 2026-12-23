import { View, div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState, ScrollHandle } from "gpui-base";
import { cn, closeOverlay, panes, pickFolder, props, settings, spaces, theme } from "herdr";
import { choices } from "./model.js";

const arrows = ["up", "down", "pageup", "pagedown"];
const rowHeight = 48;
const glyph = name => svg("mods/workspace-chrome/"+name+".svg").size(16).flex_none();
const line = text => div().min_w(0).truncate().tooltip(text).child(text);

function button(t, id, label, action) {
  return h_flex().id("move-"+id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .min_w(0).flex_none().rounded(8).items_center().justify_center().cursor_pointer()
    .border_1().border_color("#00000000").focus(s => s.border_color(t.accent))
    .hover(s => s.opacity(0.82)).on_click((_e, cx) => { cx.stop_propagation(); action(cx); });
}

export default class Move extends View {
  init(_props, cx) {
    this.spec = props() ?? {};
    this.en = cn({op:"preferences"}).locale === "en";
    this.focus = cx.focus_handle();
    this.newSpace = this.spec.kind === "new-space";
    this.keys = this.newSpace ? ["escape"] : ["escape", ...arrows];
    cx.bind_keys?.(this.keys.map(key => ({keystroke:key, context:"MoveCN > Input", action:"move_cn_"+key})));
    if (this.newSpace) {
      this.name = InputState.new({placeholder:this.l("留空自动命名", "Automatic if empty")});
      this.folder = InputState.new({value:this.spec.folder || ""});
      for (const input of [this.name, this.folder]) input.on("change", (_e, cx) => {
        this.error = "";
        cx.notify();
      });
      this.name.on("submit", () => this.folder.focus());
      this.folder.on("submit", (_e, cx) => this.create(cx));
      this.name.focus();
      return;
    }
    this.scroll = ScrollHandle.new();
    this.spaces = this.search(this.l("搜索工作区名称或目录", "Search workspaces or folders"));
    this.tabs = this.search(this.l("搜索标签页或分屏", "Search tabs or panes"));
    this.spaces.focus();
  }

  l(zh, en) { return this.en ? en : zh; }
  get input() { return this.parent ? this.tabs : this.spaces; }
  get next() { return this.spec.kind === "pane" && !this.parent; }
  get busy() { return this.closed || this.submitted || this.picking; }
  snapshot() { return choices(this.spec, spaces(), panes(), this.parent, this.input?.value() ?? ""); }

  search(placeholder) {
    const input = InputState.new({placeholder});
    input.on("change", (_e, cx) => {
      if (this.input !== input) return;
      this.selected = null;
      this.error = "";
      this.scroll.scroll_to_item(0);
      cx.notify();
    });
    // Let the native editor commit IME candidates before interpreting Enter.
    input.on("submit", (_e, cx) => {
      if (this.input === input) this.choose(this.parent, this.selected, cx);
    });
    return input;
  }

  close() {
    if (this.closed || this.submitted) return;
    this.closed = true;
    closeOverlay(this.spec.overlay);
  }

  submit(destination, cx) {
    this.submitted = true;
    try {
      // The host binds the source to this modal and closes it on success.
      cn({op:"workspace_move", destination});
    } catch (e) {
      this.submitted = false;
      this.error = String(e.message ?? e);
    }
    cx.notify();
  }

  create(cx) {
    const folder = this.folder.value();
    if (this.busy || !folder.trim() || !this.snapshot()) return;
    this.submit({name:this.name.value().trim(), folder}, cx);
  }

  browse(prompt, cx) {
    if (this.busy) return;
    this.picking = true;
    cx.notify();
    cx.spawn(async cx => {
      try {
        const path = await pickFolder({prompt});
        if (!this.closed && path) this.folder.set_value(path);
      } catch (e) {
        this.error = String(e.message ?? e);
      } finally {
        this.picking = false;
        cx.notify();
      }
    });
  }

  back(cx) {
    if (this.busy || !this.parent) return;
    this.selected = this.parent;
    this.parent = null;
    this.error = "";
    const at = this.snapshot()?.results.findIndex(r => r.id === this.selected);
    if (at >= 0) this.scroll.scroll_to_item(at);
    this.spaces.focus();
    cx.notify();
  }

  choose(parent, id, cx, click = false) {
    if (this.busy || !id || parent !== this.parent) return;
    const row = this.snapshot()?.results.find(r => r.id === id);
    if (!row) {
      this.selected = id;
      this.error = this.l("目标已变化，请重新选择。", "Destination changed. Select again.");
    }
    else if (this.next) {
      this.parent = row.id;
      this.selected = null;
      this.error = "";
      this.tabs.set_value("");
      this.scroll.scroll_to_item(0);
      this.tabs.focus();
    } else if (click) {
      this.selected = row.id;
      this.error = "";
      this.input.focus();
    } else if (this.selected === row.id) {
      this.submit(parent ? {space:parent, tab:row.id} : {space:row.id}, cx);
      return;
    }
    cx.notify();
  }

  key(key, cx) {
    if (key === "escape") {
      cx.stop_propagation();
      this.close();
      return;
    }
    if (this.newSpace || this.busy || !arrows.includes(key)) return;
    cx.stop_propagation();
    const list = this.snapshot()?.results;
    if (!list?.length) return;
    const at = list.findIndex(r => r.id === this.selected);
    const delta = (key.endsWith("up") ? -1 : 1) * (key.startsWith("page") ? this.page : 1);
    const index = Math.max(0, Math.min(list.length-1, at+delta));
    this.selected = list[index].id;
    this.scroll.scroll_to_item(index);
    this.error = "";
    cx.notify();
  }

  row(t, row) {
    const parent = this.parent, active = row.id === this.selected;
    const label = this.next ? this.l("选择工作区并查看标签页", "View tabs in workspace") :
      parent ? this.l("选择目标标签页", "Choose destination tab") : this.l("选择目标工作区", "Choose destination workspace");
    const tip = [label, "#"+row.index, row.title, row.detail].join(" · ");
    return button(t, "choice-"+row.id, tip, cx => this.choose(parent, row.id, cx, true))
      .h(rowHeight).w_full().px(9).gap(9).aria_selected(active).tab_stop(active)
      .when(active, el => el.bg(t.selected).text_color(t.accent))
      .when(!active, el => el.hover(s => s.bg(t.hover)))
      .child(glyph(parent ? "monitor" : "folder"))
      .child(v_flex().min_w(0).flex_1()
        .child(div().truncate().text_size(13).font_medium().line_height("19px").child(row.title))
        .child(div().truncate().text_ellipsis_middle().text_size(11.5).text_color(t.muted).line_height("17px").child(row.detail)))
      .child(div().text_color(t.muted).text_size(11).flex_none().child("#"+row.index))
      .child(glyph(this.next ? "chevron-right" : "check").opacity(this.next || active ? 1 : 0));
  }

  picker(t, body, model, cap, compact) {
    const list = model?.results ?? [];
    if (!this.selected) this.selected = list[0]?.id;
    const available = cap-(compact ? 164 : 214)-(this.error ? 28 : 0);
    this.page = Math.min(6, model?.total || 1, Math.max(1, Math.floor(available/rowHeight)));
    const empty = this.input.value().trim() ? this.l("没有匹配的结果", "No matches") :
      this.spec.kind === "pane" ? this.l("没有可移入的标签页", "No available destination tabs") :
      this.l("没有其他可移入的工作区", "No other available workspaces");
    const prompt = this.parent ? this.l("搜索标签页或分屏", "Search tabs or panes") :
      this.l("搜索工作区名称或目录", "Search workspaces or folders");
    return body.child(h_flex().items_center().gap(8).flex_none().h(34).px(9)
      .bg(t.background).rounded(8).border_1().border_color(t.input)
      .child(glyph("search").text_color(t.muted))
      .child(Input.new(this.input).accessibility_label(prompt).text_size(13).min_w(0).flex_1().h_full()))
      .child(v_flex().id("move-destinations").min_h(0).min_w(0).h(this.page*rowHeight).w_full().pr(12)
        .overflow_y_scrollbar().mode("always").track_scroll(this.scroll)
        .children(list.map(r => this.row(t, r)))
        .when(!list.length, el => el.child(line(empty).p(12).text_color(t.muted))));
  }

  form(t, body, compact) {
    const label = this.l("工作区名称", "Workspace name"), path = this.l("工作区目录", "Workspace folder");
    const prompt = this.l("选择工作区目录", "Choose workspace folder");
    const field = (input, title) => Input.new(input).accessibility_label(title).min_w(0).h(34)
      .px(10).text_size(13).bg(t.background).border_1().border_color(t.input).rounded(8).focus(s => s.border_color(t.accent));
    return body.child(div().child(label)).child(field(this.name, label).w_full())
      .child(div().child(path)).child(h_flex().items_center().w_full().min_w(0).gap(7)
        .child(field(this.folder, path).flex_1())
        .child(button(t,"browse",prompt,cx => this.browse(prompt, cx)).size(34).bg(t.hover).child(glyph("folder"))))
      .when(!compact, el => el.child(div().text_color(t.muted).text_size(12).whitespace_normal()
        .child(this.l("已有终端继续在原目录运行。", "Running terminals keep their current folders."))));
  }

  render() {
    const t = theme(), model = this.snapshot();
    const cap = Math.floor((globalThis.window?.viewport_size?.().height || 800)*0.85/(settings().zoom || 1));
    const compact = cap < 390;
    const back = this.l("返回工作区列表", "Back to workspaces");
    const title = this.newSpace ? this.l("移动标签页到新工作区", "Move tab to a new workspace") :
      this.parent ? this.l("选择标签页", "Choose tab") : this.next ? this.l("移动分屏到工作区", "Move pane to workspace") :
      this.l("移动标签页到工作区", "Move tab to workspace");
    const subtitle = this.parent ? [model?.parent?.title, model?.parent?.detail].filter(Boolean).join(" · ") : model?.title;
    const head = h_flex().items_center().gap(8).w_full().min_w(0).flex_none()
      .when(!!this.parent, el => el.child(button(t,"back",back,cx => this.back(cx)).size(30).child(glyph("chevron-left"))))
      .child(v_flex().flex_1().min_w(0)
        .child(line(title).text_size(16).font_semibold().line_height("22px"))
        .when(!!subtitle, el => el.child(line(subtitle).text_ellipsis_middle().line_height("18px").text_color(t.muted).text_size(12))));
    let body = v_flex().min_w(0).min_h(0).w_full().p(compact ? 10 : 17).gap(compact ? 6 : 10).child(head);
    body = this.newSpace ? this.form(t, body, compact) : this.picker(t, body, model, cap, compact);
    const parent = this.parent, id = this.selected;
    const index = model?.results.findIndex(r => r.id === id) ?? -1;
    const missing = !model || (parent && !model.parent) || (id && index < 0);
    const error = missing ? this.l("来源或目标已变化，请重新选择。", "Source or destination changed. Select again.") : this.error;
    const enabled = !this.busy && !missing && (this.newSpace ? !!this.folder.value().trim() : !!id);
    const apply = this.newSpace ? this.l("创建并移动", "Create and move") :
      this.next ? this.l("下一步", "Next") : this.l("移动", "Move");
    const cancel = this.l("取消", "Cancel");
    body = body.when(!!error, el => el.child(line(error).text_color(t.blocked).line_height("19px").flex_none()))
      .child(h_flex().w_full().justify_end().gap(7).flex_none().items_center()
        .when(index >= 0, el => el.child(div().min_w(0).flex_1().truncate().text_color(t.muted).text_size(11.5)
          .child((index+1)+" / "+model.results.length+(compact ? "" : this.l("    ↑ ↓ 选择   Enter 确认", "    ↑ ↓ Select   Enter Confirm")))))
        .child(button(t,"cancel",cancel,() => this.close()).h(33).px(12).bg(t.hover).child(cancel))
        .child(button(t,"apply",apply,cx => {
          if (!enabled) return;
          if (this.newSpace) this.create(cx);
          else this.choose(parent, id, cx);
        }).h(33).px(13).bg(t.solid).text_color(t.solid_foreground)
          .disabled(!enabled).when(!enabled, el => el.opacity(0.45).cursor_default()).child(apply)));
    let root = v_flex().id("move-dialog").key_context("MoveCN")
      .track_focus(this.focus).min_w(0).min_h(0).max_h_full().m(8)
      .rounded(14).shadow_sm().overflow_hidden().bg(t.surface).border_1().border_color(t.border)
      .text_size(13).text_color(t.foreground).on_key_down((e,cx) => this.key(e.key,cx));
    for (const key of this.keys) root = root.on_action("move_cn_"+key, (_e,cx) => this.key(key,cx));
    if (this.newSpace || cap < 215) {
      return root.child(v_flex().id("move-scroll").w_full().min_h(0).overflow_y_scrollbar().mode("hover").child(body.flex_none()));
    }
    return root.child(body);
  }
}
