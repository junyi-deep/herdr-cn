import { increments, pageSize, pageWindow, searchItems } from "./list-model.js";
import { pager } from "./pagination.js";
import { Input, ScrollHandle } from "gpui-base";
import { column, fields, label } from "./controls.js";

// Keep one native editor per workbench, outside render. A popup owns a
// short-lived search, never the next role's query or its async callbacks.
const keys=[...Object.keys(increments),"escape"];
export function initSearch(view,cx) {
  const {search} = fields({search:""},[],{search:view.t.en?"Search name or ID":"搜索名称或 ID"});
  view.filter = search;
  view.filterScroll = ScrollHandle.new();
  cx.bind_keys?.(keys.map(key=>({
    keystroke:key, action:"herdr_search_"+key, context:"HerdrSearch > Input",
  })));
  search.ref.on("change",(_e,cx)=>{
    const panel = view.search;
    if (!current(panel)) return;
    panel.query = search.ref.value().trim().toLowerCase();
    panel.detail = null;
    panel.changed?.(cx);
    resetCursor(panel);
    cx.notify();
  });
  // Native submit lets IMEs commit a candidate without selecting a row.
  search.ref.on("submit",(e,cx)=>{
    const panel = view.search;
    if (!current(panel)) return;
    const item = matches(panel)[panel.cursor];
    if (item) panel.choose(item,!!e.shift,cx);
    cx.notify();
  });
}

export function current(panel) {
  return panel && panel.view.search===panel && panel.draft.menu===panel.id &&
    (panel.draft===panel.view || panel.draft===panel.view.form);
}

export function startSearch(view,draft,id,items,choose) {
  view.search = null;
  view.filter.ref.set_value("");
  draft.menu = id;
  const panel = view.search = {view,draft,id,items,choose,query:"",cursor:0};
  view.filterScroll.scroll_to_item(0);
  view.filter.ref.focus();
  return panel;
}

export function closeSearch(panel) {
  if (!current(panel)) return;
  panel.draft.menu = null;
  const view = panel.view;
  view.search = null;
  if (view.entry) (view.choice===undefined ? view.entry.query : view.entry.name).ref.focus();
  else view.handle.focus();
}

function matches(panel) {
  return searchItems(panel.items,panel.query);
}

// Enter must act on the session whose details the user just opened.
export function toggleDetail(panel,item) {
  if (!current(panel)) return;
  const index=matches(panel).indexOf(item);
  if (index<0) return;
  panel.cursor=index;
  panel.detail=panel.detail===item ? null : item;
  panel.view.filter.ref.focus();
}

function move(panel,to) {
  panel.detail=null;
  panel.cursor = Math.max(0,Math.min(to,matches(panel).length-1));
  panel.view.filterScroll.scroll_to_item(panel.cursor % pageSize);
}

export function resetCursor(panel) {
  const first=panel.unavailable ? matches(panel).findIndex(item=>!panel.unavailable(item)) : 0;
  move(panel,Math.max(0,first));
}

// Bound the number of native controls materialized per frame. Arrow keys
// traverse page boundaries, and filtering always covers every result.
export function searchMenu(t,panel,prompt,row,{before,after,height=48}={}) {
  const {id,view,cursor} = panel, results = matches(panel);
  const page=pageWindow(results.length,cursor);
  const {start,end}=page;
  const visible=results.slice(start,end);
  const jump = to => {
    if (!current(panel)) return;
    move(panel,to);
    view.filter.ref.focus();
  };
  const key = (key,cx)=>{
    if (!current(panel) || !keys.includes(key)) return;
    if (key==="escape" && panel.detail) panel.detail=null;
    else if (key==="escape") closeSearch(panel);
    else jump(panel.cursor+increments[key]);
    cx.stop_propagation();
    cx.notify();
  };
  const viewport = globalThis.window?.viewport_size?.();
  const room = viewport?.height ? viewport.height/(t.zoom||1)-202 : 4*height;
  let filter = column().key_context("HerdrSearch").on_key_down((e,cx)=>key(e.key,cx));
  for (const k of keys) filter=filter.on_action("herdr_search_"+k,(_e,cx)=>key(k,cx));
  const menu = column().gap(4)
    .child(filter.child(Input.new(view.filter.ref).w_full().h(32).min_w(0).px(9)
      .text_size(12.5).text_color(t.foreground).accessibility_label(prompt)
      .border_1().border_color(view.filter.active?t.accent:t.input).rounded(8)))
    .when(!!before,el=>el.child(before))
    .when(!panel.detail && !!visible.length,el=>el.child(column().id("cn-"+id+"-items").gap(0)
      .h(Math.min(Math.max(height,room),Math.min(visible.length,4)*height))
      .overflow_y_scrollbar().mode("hover").track_scroll(view.filterScroll)
      .children(visible.map((item,i)=>row(item,start+i===cursor).h(height).flex_none()))))
    .when(!visible.length && !!panel.items.length,el=>el.child(label(t,t.l("No matches")).px(8).py(5)))
    .when(!panel.detail && results.length>pageSize,el=>el.child(pager(t,id,page,jump)))
    .when(!!after,el=>el.child(after));
  return menu;
}
