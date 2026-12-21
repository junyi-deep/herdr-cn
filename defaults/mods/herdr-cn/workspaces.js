import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { cn, pickFolder, spaces } from "herdr";
import { button, column, label, text } from "./controls.js";
import { picker } from "./members.js";
import { closeSearch, current, searchMenu, startSearch } from "./search-picker.js";

const local = id => spaces().find(s=>s.id===id && !s.machine);

// The origin is where the editor lives. The destination is the user's
// selection, which may be an inactive workspace with the same display name.
export function creationOrigin(view) {
  const {space,project} = view.scope, origin = view.options;
  const all = spaces(), target = all.find(s=>s.id===space && !s.machine);
  const home = all.find(s=>s.id===origin.space && !s.machine && s.active);
  const pane = view.view?.pane;
  if (!pane || !home || !target || !project || (target.folder && target.folder!==project) ||
      (home.folder || "")!==(origin.project || "")) return;
  if (cn({op:"team_views"}).some(v=>v.active && v.page==="create" && v.space===home.id &&
      v.pane===pane && (v.create_entry ?? 0)===(view.lastEntry ?? 0) && (v.project || "")===(origin.project || ""))) return pane;
}

export function readEntry(view) {
  const entry=view.view?.create_entry;
  if (!entry || view.lastEntry===entry) return;
  view.lastEntry=entry;
  if (view.scope.space!==view.options.space)
    changeScope(view,view.options.space,view.options.project || "");
}

function changeScope(view,space,project) {
  if (space===view.scope.space && project===view.scope.project) return;
  view.scope = {space,project};
  view.sourceChoices = view.review = view.search = view.menu = null;
  view.error = "";
}

export function workspacePicker(view,t) {
  const id="workspace", active=local(view.scope.space), open=view.menu===id;
  const {project} = view.scope;
  const title=t.en?"Workspace":"工作区";
  const hint=t.en?"Search by workspace, path or ID":"搜索工作区名称、路径或 ID";
  const missing=t.l("The workspace is unavailable.");
  const directory=active && (active.folder || project);
  const valid=active && (!active.folder || active.folder===project);
  const toggle=()=>{
    if (open) return closeSearch(view.search);
    const options=spaces().filter(s=>!s.machine).map((s,index)=>({
      id:s.id, name:s.name || s.id, project:s.folder || "", index,
      search:[s.name,s.id,s.folder].join("\n").toLowerCase(),
    }));
    const panel=startSearch(view,view,id,options,item=>{
      if (!current(panel) || !item.search.includes(panel.query)) return;
      const target=local(item.id);
      closeSearch(panel);
      if (!target || (target.folder || "")!==item.project) return view.fail("The workspace is unavailable.");
      if (view.scope.space!==item.id || item.project) changeScope(view,item.id,item.project);
    });
  };
  const caption=active?.name || active?.id || missing;
  const tip=[hint,caption,view.scope.space,valid?directory:missing].filter(Boolean).join(" · ");
  const trigger=h_flex().w_full().min_w(0)
    .child(button(t,id,title,toggle,"icon","folder",tip).w_full().h(46).justify_start().px(10)
      .border_color(open?t.accent:t.input)
      .child(div().flex_1().min_w(0)
        .child(text(caption,t.foreground).font_medium().truncate())
        .child(label(t,valid ? directory || t.l("Choose a working directory first.") : missing)
          .truncate().when(!valid,el=>el.text_color(t.blocked))))
      .child(svg("mods/workspace-chrome/chevron-down.svg").size(14).flex_none()));
  const options=()=>{
    const panel=view.search;
    return searchMenu(t,panel,hint,(item,focused)=>{
      const selected=item.id===view.scope.space;
      const path=item.project || t.l("Choose a working directory first.");
      return button(t,id+"-"+item.index,item.name,()=>panel.choose(item),"icon",null,
          [title,item.name,item.id,path].join(" · "))
        .w_full().aria_selected(selected).gap(6).px(8).justify_start()
        .when(focused,el=>el.bg(t.selected))
        .child(div().flex_1().min_w(0)
          .child(h_flex().items_center().gap(6).child(text(item.name,t.foreground).font_medium().truncate())
            .child(label(t,item.id).max_w("38%").truncate()))
          .child(label(t,path).truncate()))
        .when(selected,el=>el.child(svg("mods/workspace-chrome/check.svg").size(14).flex_none().text_color(t.accent)));
    });
  };
  return column().gap(4).child(label(t,title))
    .child(picker(view,t,id,trigger,options))
    .when(active && !active.folder,el=>el.child(button(t,"folder",t.l("Choose folder"),cx=>cx.spawn(async cx=>{
      const previous=view.scope;
      try {
        const path=await pickFolder({prompt:t.l("Choose folder")});
        const target=local(previous.space);
        if (path && view.scope===previous && target && !target.folder) changeScope(view,target.id,path);
      } catch(e) { view.error=String(e.message ?? e); }
      cx.notify();
    }),"plain","folder").justify_start()));
}
