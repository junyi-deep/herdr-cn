import { teamAssets } from "./identity.js";
import { div, svg, image } from "gpui-kit";
import { h_flex, v_flex, InputState, Input, TextareaState, Textarea } from "gpui-base";
import { pickFiles, pickFolder } from "herdr";

export const row = () => h_flex().items_center().gap(6).flex_wrap();
export const column = () => v_flex().w_full().min_w(0).flex_none().gap(9);
export const text = (value, color, size = 12.5) => div().min_w(0).text_size(size)
  .line_height(String(Math.ceil(size * 1.5)) + "px").text_color(color).child(String(value ?? ""));
export const title = (t, value) => text(value, t.foreground, 14).font_semibold();
export const label = (t, value) => text(value, t.muted, 11.5).font_medium();
export const block = t => column().py(14).gap(7).border_b(1).border_color(t.border);
export const time = seconds => {
  const d = new Date(seconds * 1000);
  const n = v => String(v).padStart(2, "0");
  return [d.getFullYear(), n(d.getMonth()+1), n(d.getDate())].join("-") + "  " + [n(d.getHours()), n(d.getMinutes()), n(d.getSeconds())].join(":");
};

// One path for tab order, accessible names, focus ring and native, overlay-layer tips.
export function button(t, id, name, click, kind = "", glyph, tip = name, iconColor) {
  const active = kind === "on", primary = kind === "primary" || kind === "confirm";
  const destructive = kind === "danger";
  const wrap = destructive || kind === "confirm";
  const iconOnly = kind === "icon";
  const agent = glyph === "codex" || glyph === "claude";
  const local = ["trash","play","power","reply","corner-down-left","shield","shield-check","shield-alert","layout-grid"].includes(glyph);
  return h_flex().id("cn-" + id).role("button").tab_index(0).accessibility_label(tip).tooltip(tip)
    .max_w_full().min_w(0).px(iconOnly ? 7 : wrap ? 14 : 11).gap(6).items_center().justify_center()
    .when(wrap, el => el.min_h(33).py(6)).when(!wrap, el => el.h(30))
    .rounded(iconOnly ? 8 : 10)
    .border_1().border_color("#00000000")
    .text_size(12.5).font_medium().cursor_pointer()
    .bg(primary ? t.solid : destructive ? t.blocked.slice(0,7)+"16" : active ? t.selected : kind === "plain" || iconOnly ? "#00000000" : t.hover)
    .text_color(primary ? t.solid_foreground : destructive ? t.blocked : iconOnly ? t.muted : t.foreground)
    .hover(s => primary ? s.opacity(0.86) : destructive || glyph === "trash"
      ? s.bg(t.blocked.slice(0,7)+"24").text_color(t.blocked) : s.bg(t.selected).text_color(t.foreground))
    .focus(s => s.border_color(t.accent))
    .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
    .on_click((_e, cx) => {
      cx.stop_propagation();
      click(cx);
      cx.notify();
    })
    .when(agent, el => el.child(image("icons/"+glyph+".svg").size(16).flex_none()))
    .when(glyph && !agent, el => el.child(svg((local ? teamAssets : "mods/workspace-chrome/") + glyph + ".svg")
      .size(15).flex_none().when(!!iconColor, icon => icon.text_color(iconColor))))
    .when(!iconOnly, el => el.child(div().min_w(0).when(kind==="option",s=>s.whitespace_normal().flex_1())
      .when(wrap,s=>s.whitespace_normal().line_height("18px"))
      .when(kind!=="option" && !wrap,s=>s.truncate()).child(name)))
    .when(active && agent, el => el.child(svg("mods/workspace-chrome/check.svg").size(13).flex_none()));
}

// The native overlay is deliberately bare. Paint exactly one silhouette and
// let short dialogs take their intrinsic height, up to the host viewport cap.
export const dialogSurface = (el,t,fit) => el.rounded(16).border_1().border_color(t.border)
  .bg(t.surface).overflow_hidden()
  // Keep shadow falloff inside the bare native overlay's rectangular clip.
  .when(fit, box => box.w_auto().m(9).shadow_sm());

export const actions = () => row().w_full().justify_end().items_center().gap(8).pt(5);
export const agents = [["codex","Codex CLI"],["claude","Claude Code"]];
export const agentName = id => agents.find(([key]) => key === id)?.[1] ?? id;
export const agentIcon = id => agents.some(([key]) => key === id)
  ? div().flex_none().tooltip(agentName(id)).accessibility_label(agentName(id)).child(image("icons/"+id+".svg").size(16))
  : div().child(id);

export function agentButtons(t, id, selected, choose) {
  return row().children(agents.map(([key,name]) =>
    button(t,id+"-"+key,name,() => choose(key),selected === key ? "on" : "",key)));
}

export function stateColor(t, state) {
  return ["failed","init_failed","uncertain","interrupted","waiting_input","waiting_permission","waiting_auth","blocked","open","permission","question","error","exited","disconnected"].includes(state) ? t.blocked
    : ["processed","answered","received","ready","done"].includes(state) ? t.done
    : ["new","starting","initializing","running","working","recovering","delivering","waiting_startup"].includes(state) ? t.working : t.muted;
}

export function badge(t, state) {
  const color = stateColor(t,state);
  return h_flex().items_center().gap(5)
    .child(div().size(7).rounded_full().border_1().border_color(color).when(state !== "idle", el => el.bg(color)))
    .child(text(t.state(state),color,11.5).font_medium().truncate());
}

// Text state lives with the actual editor and is always allocated from an event, never render().
export function fields(values, multiline = [], placeholders = {}) {
  const entries = {};
  for (const [key, initial] of Object.entries(values)) {
    const multi = multiline.includes(key);
    const value = String(initial ?? "");
    const placeholder = placeholders[key] ?? "";
    const ref = multi ? TextareaState.new({value, placeholder, rows:3}) : InputState.new({value, placeholder});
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
  const input = multi ? Textarea.new(ref).h(t.shortEditor?52:74).py(t.shortEditor?5:8) : Input.new(ref).h(34);
  return column().gap(4).child(label(t, name))
    .child(input.w_full().px(11).text_size(13).text_color(t.foreground)
      .accessibility_label(name).bg(t.surface).border_1().border_color(active ? t.accent : t.input).rounded(10))
    .when(!!hint, el => el.child(text(hint, t.dim, 11.5)));
}

export const pathField = (view, t, id, group, key, name, hint) => {
  const file = key === "cli";
  const prompt = t.l(file ? "Choose file" : "Choose folder");
  const ref = group[key].ref, form = view.form;
  return h_flex().w_full().min_w(0).items_start().gap(5)
    .child(div().min_w(0).flex_1().child(field(t, group, key, name, hint)))
    .child(button(t, id + "-pick", prompt, cx => cx.spawn(async cx => {
      try {
        const path = file ? (await pickFiles({prompt}))?.[0] : await pickFolder({prompt});
        if (path && view.form === form && form.rows.some(row => row.input === group)) ref.set_value(path);
      } catch (e) { view.error = String(e.message ?? e); }
      cx.notify();
    }), "icon", file ? "file-text" : "folder", prompt + " · " + name).mt(24));
};

// Share geometry and focus cues between template search and the team name editor.
export function templateField(t,input,prompt,naming=false) {
  return h_flex().w_full().min_w(0).h(46).flex_none().pl(12).pr(naming?7:12).items_center().gap(8).rounded(12).bg(t.surface)
    .border_1().border_color(input.active ? t.accent : t.input)
    .when(!naming,el=>el.child(svg("mods/workspace-chrome/search.svg").size(16).flex_none().text_color(t.muted)))
    .child(Input.new(input.ref).flex_1().h(36).min_w(0).text_size(14).text_color(t.foreground).accessibility_label(prompt));
}
