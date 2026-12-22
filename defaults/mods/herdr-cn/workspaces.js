import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { cn, panes, pickFolder, spaces } from "herdr";
import { button, column, label, text } from "./controls.js";
import { picker } from "./members.js";
import { closeSearch, current, searchMenu, startSearch } from "./search-picker.js";
import { resetLaunch } from "./launch-args.js";

const local = id => spaces().find(s=>s.id===id && !s.machine);

// The automatic workspace title can follow its first terminal. That pane's
// cwd is informational and must never replace the saved creation directory.
function firstTerminal(space) {
  if (!space?.tabs?.length) return;
  const byTab=new Map();
  for (const p of panes()) if (p.terminal && !byTab.has(p.tab)) byTab.set(p.tab,p);
  for (const tab of space.tabs) if (byTab.has(tab.id)) return byTab.get(tab.id).cwd;
}

// The origin is where the editor lives. The destination is the user's
// selection, which may be an inactive workspace with the same display name.
export function creationOrigin(view) {
  const {space,project} = view.scope, origin = view.options;
  const all = spaces(), target = all.find(s=>s.id===space && !s.machine);
  const home = all.find(s=>s.id===origin.space && !s.machine && s.active);
  const pane = view.view?.pane;
  if (!pane || !home || !target || !project || (target.folder ? target.folder!==project : view.oneOff!==view.scope) ||
      (home.folder || "")!==(origin.project || "")) return;
  if (cn({op:"team_views"}).some(v=>v.active && v.page==="create" && v.space===home.id &&
      v.pane===pane && (v.create_entry ?? 0)===(view.lastEntry ?? 0) && (v.project || "")===(origin.project || ""))) return pane;
}

export function readEntry(view) {
  const entry=view.view?.create_entry;
  if (entry && view.lastEntry!==entry) {
    view.lastEntry=entry;
    // Re-entering through New Team also discards a one-off folder choice in
    // a folderless space. Merely focusing a tab does not change create_entry.
    changeScope(view,view.options.space,view.options.project || "");
  }
  // A form can be open in A while targeting B. Editing B's folder won't
  // remount this pane or change the runtime revision. Rebind before reading
  // templates and permission memory, including when B has been removed.
  const target=local(view.scope.space);
  if (target && !target.folder && view.oneOff===view.scope) return;
  changeScope(view,view.scope.space,target?.folder || "");
}

function changeScope(view,space,project,oneOff=false) {
  if (space===view.scope.space && project===view.scope.project) return;
  resetLaunch(view);
  view.scope = {space,project};
  view.oneOff = oneOff ? view.scope : null;
  view.sourceChoices = view.review = view.search = view.menu = null;
  view.error = "";
}

export function workspacePicker(view,t) {
  const id="workspace", active=local(view.scope.space), open=view.menu===id;
  const {project} = view.scope;
  const title=t.en?"Workspace · Team start directory":"工作区 · 小队启动目录";
  const hint=t.en?"Search by workspace, path or ID":"搜索工作区名称、路径或 ID";
  const missing=t.l("The workspace is unavailable.");
  const directory=active && (active.folder || project);
  const valid=active && (!active.folder || active.folder===project);
  const cwd=valid && directory && firstTerminal(active);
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
  const tip=[title,caption,view.scope.space,valid?directory:missing,hint].filter(Boolean).join(" · ");
  const trigger=h_flex().w_full().min_w(0)
    .child(button(t,id,title,toggle,"icon","folder",tip).w_full().h(46).justify_start().px(10)
      .border_color(open?t.accent:t.input)
      .child(div().flex_1().min_w(0)
        .child(text(caption,t.foreground).font_medium().truncate())
        .child(label(t,valid ? directory || t.l("Choose a working directory first.") : missing)
          .truncate().text_ellipsis_middle().when(!valid,el=>el.text_color(t.blocked))))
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
          .child(label(t,path).truncate().text_ellipsis_middle()))
        .when(selected,el=>el.child(svg("mods/workspace-chrome/check.svg").size(14).flex_none().text_color(t.accent)));
    });
  };
  return column().gap(4).child(label(t,title))
    .child(picker(view,t,id,trigger,options))
    .when(cwd && cwd!==directory,el=>{
      const current=(t.en?"First terminal folder":"首个终端当前目录")+" · "+cwd;
      const hint=t.en?"Changing folders in a terminal does not change the team start directory.":
        "终端内切换目录不会修改上方的小队启动目录。";
      return el.child(label(t,current).truncate().text_ellipsis_middle().tooltip(current+"\n"+hint));
    })
    .when(active && !active.folder,el=>el.child(button(t,"folder",t.l("Choose folder"),cx=>cx.spawn(async cx=>{
      const previous=view.scope;
      try {
        const path=await pickFolder({prompt:t.l("Choose folder")});
        const target=local(previous.space);
        if (path && view.scope===previous && target && !target.folder) changeScope(view,target.id,path,true);
      } catch(e) { view.error=String(e.message ?? e); }
      cx.notify();
    }),"plain","folder").justify_start()));
}
