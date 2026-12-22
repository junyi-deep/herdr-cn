import {View,div,svg} from "gpui-kit";
import {h_flex,v_flex,Input,InputState} from "gpui-base";
import {cn,checking,spaces,panes,terminals,theme,settings,props,run,closeOverlay} from "herdr";
import {build,search} from "./model.js";

const zh = {all:"全部",space:"工作区",team:"小队",role:"角色",session:"会话"};
const en = {all:"All",space:"Workspaces",team:"Teams",role:"Roles",session:"Sessions"};
const icons = {space:"folder",team:"team",role:"monitor",session:"terminal"};
const glyph = (name,size,color)=>svg("mods/workspace-chrome/"+name+".svg").size(size).flex_none().text_color(color);
const rowHeight = 50;
const nav = ["up","down","pageup","pagedown","escape"];
const belongs = (row,filter)=>filter==="all" || row.kind===filter ||
  (filter==="session" && row.kind==="role" && row.args.props.team_target!=="feed");
function button(t,id,label,action) {
  return h_flex().id(id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .rounded(7).items_center().min_w(0).cursor_pointer().hover(s=>s.bg(t.hover))
    .focus(s=>s.bg(t.selected).text_color(t.accent))
    .on_click((_e,cx)=>{cx.stop_propagation();action(cx);});
}

export default class Jump extends View {
  init(_props,cx) {
    this.en=cn({op:"preferences"}).locale==="en";
    this.tabs=this.en?en:zh;
    this.hint=this.en?"Search by name, folder or session":"搜索名称、目录或会话";
    this.stale=this.en?"Target changed. Select again.":"目标已变化，请重新选择";
    this.filter="all";
    this.query="";
    this.offset=0;
    this.focus=cx.focus_handle();
    this.input=InputState.new({placeholder:this.hint});
    cx.bind_keys?.(nav.map(key=>({keystroke:key,context:"SearchCN > Input",action:"search_cn_"+key})));
    this.input.on("change",(_e,cx)=>this.changed(cx));
    // Native submit lets an IME commit its candidate before activating a result.
    this.input.on("submit",(_e,cx)=>{if (!this.note) this.go(this.selected,cx);});
    this.input.focus();
  }

  changed(cx) {
    this.query=this.input.value();
    this.selected=null;
    this.note="";
    this.offset=0;
    cx.notify();
  }

  snapshot(force=false) {
    const work=spaces();
    const enabled=checking() || cn({op:"team_enabled"})?.enabled!==false;
    const rev=cn({op:"revision",roles:true});
    const ids=JSON.stringify(work.map(w=>[w.machine,w.id,w.folder]));
    if (force || !this.cache || rev!==this.cache.rev || ids!==this.cache.ids || enabled!==this.cache.enabled) {
      const teams=[];
      let failed=false, needsHistory=false;
      for (const w of enabled ? work : []) {
        if (w.machine) continue;
        try {
          const data=cn({op:"teams",space:w.id,roles:true});
          for (const team of data.teams) {
            if (team.space!==w.id) continue;
            if (w.folder && w.folder!==team.project) needsHistory=true;
            teams.push(team);
          }
        } catch { failed=true; }
      }
      this.cache={teams,failed,rev,ids,needsHistory,enabled};
    }
    // Only this popup may ask the host about previous workspace roots.
    // Standalone mod checks and docked copies use current roots only.
    const history=this.cache.needsHistory && typeof props().overlay==="string"
      ? cn({op:"workspace_folders"}) : {};
    return build({spaces:work,teams:this.cache.teams,views:enabled?cn({op:"team_views"}):[],
      history,panes:panes(),terminals:terminals(),en:this.en});
  }

  close() {
    if (this.closed) return;
    this.closed=true;
    closeOverlay(props().overlay);
  }

  go(key,cx) {
    if (!key || this.closed || this.query!==this.input.value()) return;
    // Re-resolve the exact identity, never the old result index or a title.
    const target=search(this.snapshot(true),this.query).find(r=>r.key===key && belongs(r,this.filter));
    if (!target) {
      this.note=this.stale;
      this.selected=null;
      cx.notify();
      return;
    }
    this.close();
    run(target.command,target.args);
  }

  key(k,cx) {
    if (!nav.includes(k)) return;
    cx.stop_propagation();
    if (k==="escape") return this.close();
    if (!this.list?.length) return;
    const delta=(k.endsWith("up")?-1:1)*(k.startsWith("page")?this.limit:1);
    const i=this.note ? this.at : Math.max(0,Math.min(this.list.length-1,this.at+delta));
    this.selected=this.list[i].key;
    this.note="";
    cx.notify();
  }

  line(t,r,i) {
    const on=!this.note && r.key===this.selected;
    const label=this.tabs[r.kind];
    const subtitle=[label,r.tag,r.title,r.detail].filter(Boolean).join(" · ");
    const tip=(r.command==="terminal.peek" ? (this.en?"Preview subagent session":"预览子智能体会话")
      : r.kind==="role" && r.args.props.team_target==="feed" ? (this.en?"No live session. Open team feed.":"没有在线角色会话，打开小队动态")
      : this.en?"Go to selected result":"跳转到"+label)
      +"\n"+subtitle;
    return button(t,"jump-result-"+i,tip,cx=>this.go(r.key,cx)).h(rowHeight).w_full().flex_none().px(10).gap(11)
      .aria_selected(on).when(on,e=>e.bg(t.selected))
      .child(glyph(icons[r.kind],17,on?t.accent:t.muted))
      .child(v_flex().flex_1().min_w(0).gap(1)
        .child(div().truncate().text_size(13).line_height("19px").font_medium().text_color(t.foreground).child(r.title))
        .child(div().truncate().text_ellipsis_middle().text_size(11.5).line_height("17px").text_color(t.muted).child(r.detail)))
      .child(div().min_w(0).max_w("28%").truncate().text_color(on?t.accent:t.dim).text_size(11.5)
        .child([label,r.tag].filter(Boolean).join(" · ")));
  }

  render() {
    const t=theme(), tabs=this.tabs;
    const rows=search(this.snapshot(),this.query);
    const groups=this.cache.enabled ? Object.keys(tabs) : ["all","space","session"];
    if (!groups.includes(this.filter)) this.filter="all";
    const list=rows.filter(r=>belongs(r,this.filter));
    this.list=list;
    const at=list.findIndex(r=>r.key===this.selected);
    if (at<0 && this.selected) this.note=this.stale;
    this.at=Math.max(0,at);
    this.selected=list[this.at]?.key;
    const vh=(globalThis.window?.viewport_size?.().height||740)/(settings().zoom||1);
    this.limit=Math.max(1,Math.min(7,Math.floor((vh*0.79-156)/rowHeight)));
    this.offset=Math.max(0,Math.min(this.offset,this.at,Math.max(0,list.length-this.limit)));
    if (this.at>=this.offset+this.limit) this.offset=this.at-this.limit+1;
    let root=v_flex().id("cn-search").key_context("SearchCN").track_focus(this.focus).min_h(0)
      .w_full().p(14).gap(9).bg(t.popover).text_size(12).text_color(t.foreground)
      .on_key_down((e,cx)=>this.key(e.key,cx));
    for (const key of nav) root=root.on_action("search_cn_"+key,(_e,cx)=>this.key(key,cx));
    const group=(k)=>{
      const n=rows.filter(r=>belongs(r,k)).length;
      const active=this.filter===k;
      return button(t,"jump-kind-"+k,(this.en?"Show ":"筛选")+tabs[k]+" · "+n,cx=>{
        this.filter=k;this.changed(cx);this.input.focus();
      }).h(27).px(8).gap(5).aria_selected(active)
        .when(active,e=>e.bg(t.selected).text_color(t.accent))
        .when(!active,e=>e.text_color(t.muted))
        .child(div().truncate().child(tabs[k]))
        .when(vh>430,e=>e.child(div().text_size(11).child(String(n))));
    };
    const display=list.slice(this.offset,this.offset+this.limit);
    const note=this.note || (this.cache.failed?(this.en?"Some teams are unavailable":"部分小队暂时不可用"):"");
    const empty=rows.length ? (this.en?"No results in this filter. Try All.":"此类型下没有匹配项，可切换到全部")
      : !this.cache.enabled ? (this.en?"No results. Try a workspace or terminal title.":"没有匹配项，试试工作区名称或终端标题")
      : (this.en?"No results. Try a workspace, role or terminal title.":"没有匹配项，试试工作区名称、角色或终端标题");
    return root
      .child(h_flex().h(39).flex_none().px(11).items_center().gap(9).rounded(9)
        .bg(t.background).border_1().border_color(t.accent).child(glyph("search",16,t.muted))
        .child(Input.new(this.input).accessibility_label(this.hint).h_full().min_w(0).flex_1()
          .text_size(13.5).text_color(t.foreground))
        .child(button(t,"jump-close",this.en?"Close search":"关闭搜索",()=>this.close()).h(23).px(5).text_color(t.dim).child("Esc")))
      .child(h_flex().w_full().flex_none().flex_wrap().gap(3).children(groups.map(group)))
      .child(v_flex().id("jump-results").w_full().min_h(0).overflow_hidden()
        .on_scroll_wheel((e,cx)=>{
          if (!e.delta.y || list.length<=this.limit) return;
          const amount=Math.sign(e.delta.y)*Math.max(1,Math.round(Math.abs(e.delta.y)/rowHeight));
          this.offset=Math.max(0,Math.min(list.length-this.limit,this.offset-amount));
          const i=Math.max(this.offset,Math.min(this.offset+this.limit-1,this.at));
          this.selected=list[i].key;
          cx.stop_propagation();cx.notify();
        })
        .children(display.map((r,i)=>this.line(t,r,i+this.offset)))
        .when(!list.length,e=>e.child(div().p(20).text_color(t.muted).child(empty))))
      .child(h_flex().flex_none().pt(8).px(3).border_t(1).border_color(t.border).items_center().gap(12)
        .child(div().text_size(11.5).text_color(t.dim).child(list.length?(this.at+1)+" / "+list.length:"0"))
        .child(div().flex_1().min_w(0).truncate().text_size(11.5).text_color(note?t.blocked:t.muted)
          .child(note||(this.en?"↑ ↓ Select    Enter Open    Esc Close":"↑ ↓ 选择    Enter 跳转    Esc 关闭")))
        .child(button(t,"jump-commands",this.en?"Open command palette":"打开命令面板",()=>{
          if (this.closed) return;
          this.close();
          run("app.palette");
        }).px(7).h(23).text_color(t.muted).child(this.en?"Commands":"命令面板")));
  }
}
