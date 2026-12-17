import { div, svg } from "gpui-kit";
import { h_flex, v_flex, InputState, Input, TextareaState, Textarea } from "gpui-base";
import { pickFiles, pickFolder } from "herdr";

export const row = () => h_flex().items_center().gap(6).flex_wrap();
export const column = () => v_flex().w_full().min_w(0).flex_none().gap(9);
export const text = (value, color, size = 12.5) => div().min_w(0).text_size(size)
  .line_height(String(Math.ceil(size * 1.5)) + "px").text_color(color).child(String(value ?? ""));
export const title = (t, value) => text(value, t.foreground, 14).font_semibold();
export const label = (t, value) => text(value, t.muted, 11.5).font_medium();
export const block = t => column().py(12).border_b(1).border_color(t.border);
export const line = (t, key, value) => column().gap(3).child(label(t, key)).child(text(value, t.foreground));
export const time = seconds => {
  const d = new Date(seconds * 1000);
  const n = v => String(v).padStart(2, "0");
  return [d.getFullYear(), n(d.getMonth()+1), n(d.getDate())].join("-") + "  " + [n(d.getHours()), n(d.getMinutes()), n(d.getSeconds())].join(":");
};

// One path for tab order, accessible names, focus ring and native, overlay-layer tips.
export function button(t, id, name, click, kind = "", glyph, tip = name) {
  const active = kind === "on", primary = kind === "primary";
  const iconOnly = kind === "icon";
  return h_flex().id("cn-" + id).role("button").tab_index(0).accessibility_label(tip).tooltip(tip)
    .max_w_full().min_w(0).h(27).px(iconOnly ? 5 : 9).gap(5).items_center().justify_center().rounded(6)
    .border_1().border_color("#00000000")
    .text_size(12.5).font_medium().cursor_pointer()
    .bg(primary ? t.solid : active ? t.selected : kind === "plain" || iconOnly ? "#00000000" : t.hover)
    .text_color(primary ? t.solid_foreground : kind === "danger" ? t.blocked : active ? t.accent : t.foreground)
    .hover(s => primary ? s.opacity(0.85) : s.bg(t.selected).text_color(t.accent))
    .focus(s => s.border_color(t.accent))
    .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
    .on_click((_e, cx) => {
      cx.stop_propagation();
      click(cx);
      cx.notify();
    })
    .when(Boolean(glyph), el => el.child(svg("mods/workspace-chrome/" + glyph + ".svg").size(14).flex_none()))
    .when(!iconOnly, el => el.child(div().min_w(0).truncate().child(name)));
}

export function badge(t, state) {
  const color = ["failed", "uncertain", "interrupted", "waiting_user", "blocked", "open", "permission", "question"].includes(state) ? t.blocked
    : ["completed", "processed", "answered", "received"].includes(state) ? t.done
    : ["running", "waiting_review", "recovering", "delivering"].includes(state) ? t.working : t.muted;
  return text(t.state(state), color, 11).px(6).py(1).rounded(5).bg(color.slice(0,7) + "1a").font_medium();
}

export function choices(t, id, options, selected, choose) {
  return row().children(options.map(([key, name], i) =>
    button(t, id + "-" + i, name, () => choose(key), selected === key ? "on" : "", selected === key ? "check" : null)));
}

// Text state lives with the actual editor and is always allocated from an event, never render().
export function fields(values, multiline = []) {
  const entries = {};
  for (const [key, initial] of Object.entries(values)) {
    const multi = multiline.includes(key);
    const value = String(initial ?? "");
    const ref = multi ? TextareaState.new({value, rows:3}) : InputState.new({value});
    const field = entries[key] = {ref, multi, active:false};
    ref.on("focus", (_e, cx) => { field.active = true; cx.notify(); });
    ref.on("blur", (_e, cx) => { field.active = false; cx.notify(); });
  }
  return entries;
}

export const values = group => Object.fromEntries(Object.entries(group).map(([k, input]) => [k, input.ref.value().trim()]));
export function release(group) {
  if (group) for (const field of Object.values(group)) field.ref.release();
}

export function field(t, group, key, name, hint) {
  const {ref, multi, active} = group[key];
  const input = multi ? Textarea.new(ref).h(78).py(6) : Input.new(ref).h(32);
  return column().gap(4).child(label(t, name))
    .child(input.w_full().px(9).text_size(13).text_color(t.foreground)
      .accessibility_label(name).bg(t.background).border_1().border_color(active ? t.accent : t.input).rounded(6))
    .when(!!hint, el => el.child(text(hint, t.dim, 11.5)));
}

export const pathField = (view, t, id, group, key, name, hint) => {
  const file = key === "cli";
  const prompt = t.l(file ? "Choose file" : "Choose folder");
  const ref = group[key].ref;
  return h_flex().w_full().min_w(0).items_start().gap(5)
    .child(div().min_w(0).flex_1().child(field(t, group, key, name, hint)))
    .child(button(t, id + "-pick", prompt, cx => cx.spawn(async cx => {
      try {
        const path = file ? (await pickFiles({prompt}))?.[0] : await pickFolder({prompt});
        if (path) ref.set_value(path);
      } catch (e) { view.error = String(e.message ?? e); }
      cx.notify();
    }), "icon", file ? "file-text" : "folder", prompt + " · " + name).mt(24));
};
