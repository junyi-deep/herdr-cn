import { h_flex } from "gpui-base";
import { run } from "herdr";
import { row, column, text, title, label, block, button, fields, agentIcon, templateField } from "./controls.js";
import { avatar } from "./avatars.js";
import { roleLabel } from "./members.js";
import { searchCrews, pageWindow } from "./list-model.js";
import { pager } from "./pagination.js";

const perPage=6, previewLimit=8;

export function initLibrary(view) {
  view.library={query:fields({query:""},[],{query:view.t.l("Search team templates")}).query};
  view.library.query.ref.on("change",(_e,cx)=>{
    view.library.cursor=0;
    view.library.expanded=null;
    view.scroll.scroll_to_item(0);
    cx.notify();
  });
}

function profile(t,m) {
  const name=m.display_name || m.id;
  return h_flex().items_center().gap(6).max_w_full().min_w(0)
    .child(avatar(t,m,24))
    .child(text(name,t.foreground,12.5).truncate().tooltip(name+" · @"+m.id))
    .when(m.role!==name,el=>el.child(roleLabel(t,m.role).tooltip(m.role)))
    .child(agentIcon(m.agent));
}

function templateRow(view,t,crew) {
  const {l}=t, {library}=view;
  const expanded=library.expanded===crew.id, members=crew.members;
  const visible=expanded ? members : members.slice(0,previewLimit);
  const toggle=expanded ? l("Hide") : "+"+(members.length-previewLimit);
  const toggleTip=expanded ? l("Hide") : t.en?"Show all roles":"显示全部角色";
  const data=view.data;
  const action=(id,name,glyph,click)=>button(t,id+"-"+crew.id,l(name),()=>{
    if (!view.form && view.data===data) click();
  },"icon",glyph,l(name)+" · "+crew.name);
  return block(t).gap(7)
    .child(h_flex().w_full().min_w(0).items_center().gap(8)
      .child(title(t,crew.name).flex_1().truncate().tooltip(crew.name))
      .child(h_flex().gap(2).flex_none()
        .child(action("edit","Edit","square-pen",()=>view.editCrew(crew)))
        .child(action("copy","Duplicate","files",()=>view.mutate({op:"copy_crew",crew:crew.id})))
        .child(action("delete","Delete template","trash",()=>view.mutate({op:"delete_crew",crew:crew.id})))))
    .child(row().w_full().min_w(0).gap(12).children(visible.map(m=>profile(t,m)))
      .when(members.length>previewLimit,r=>r.child(button(t,"members-"+crew.id,toggle,
        ()=>library.expanded=expanded ? null : crew.id,"plain",expanded?"chevron-down":"chevron-right",toggleTip+" · "+crew.name))));
}

export function templateLibrary(view,t) {
  const {l}=t, {library}=view;
  const crews=view.data.crews, empty=!crews.length;
  const query=library.query.ref.value().trim().toLowerCase();
  const results=searchCrews(crews,query);
  const page=pageWindow(results.length,library.cursor || 0,perPage);
  const compact=!empty && view.smallRoles;
  const create=()=>button(t,"new-crew",l("New template"),()=>view.editCrew(),compact?"icon":"primary","plus")
    .flex_none().when(compact,el=>el.bg(t.hover));
  return column().gap(12)
    .child(h_flex().w_full().min_w(0).items_center().gap(8)
      .child(title(t,l("Team templates")).text_size(17).line_height("24px").flex_1().truncate().tooltip(l("Team templates")))
      .when(!empty,el=>el.child(create()))
      .when(!!view.options.overlay,el=>el.child(button(t,"close",l("Close"),()=>view.back(),"icon","x").flex_none())))
    .when(empty,el=>el.child(column().gap(12).py(14).border_b(1).border_color(t.border)
      .child(column().gap(5)
        .child(title(t,t.en?"Create your first template":"创建第一个小队模板"))
        .child(text(t.en?"Set up roles, prompts and pane layouts once. Choose this template when you create a team.":
          "设置角色、提示词和分屏布局。新建小队时选择模板，即可复用这些设置。",t.muted).whitespace_normal()))
      .child(row().child(create()))))
    .when(!empty,el=>el.child(column().gap(0)
      .when(crews.length>perPage || !!query,box=>box.child(templateField(t,library.query,l("Search team templates"))))
      .when(!results.length,box=>box.child(label(t,l("No matches")).py(14)))
      .children(results.slice(page.start,page.end).map(crew=>templateRow(view,t,crew)))
      .when(results.length>perPage,box=>box.child(pager(t,"library",page,index=>{
        library.cursor=index;
        library.expanded=null;
        view.scroll.scroll_to_item(0);
      }).pt(8)))))
    .child(row().w_full().gap(4)
      .child(button(t,"agent-settings",l("Agent settings"),()=>run("app.settings",{section:"look"}),"plain","settings"))
      .child(button(t,"backup",l("Database backup"),()=>view.mutate({op:"backup"},r=>view.notice=r.path),"plain","archive")));
}
