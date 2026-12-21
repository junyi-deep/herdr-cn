import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, ScrollHandle } from "gpui-base";
import { cn, openOverlay, closeOverlay } from "herdr";
import { button, column, label, text, title, fields, release } from "./controls.js";
import { avatar, avatarPreset } from "./portraits.js";

const pending="@new";
const formId=m=>"@row-"+m.key;
const shell=id=>id.startsWith("@shell-");
const sides={left:["←","Left"],right:["→","Right"],top:["↑","Above"],bottom:["↓","Below"]};
// Ratios live only in the CN draft. Do not mutate the original tree: it is
// also used for reset and the runtime's optimistic concurrency check.
const gutter=10;
const share=node=>node.ratio ?? 50;
const validRatio=n=>n===undefined || (Number.isInteger(n) && n>=10 && n<=90);
function withRatio(node,path,ratio) {
  if (!path) {
    const next={...node,ratio};
    if (ratio===50) delete next.ratio;
    return next;
  }
  const child=path[0];
  return {...node,[child]:withRatio(node[child],path.slice(1),ratio)};
}

function adjust(d,handle,ratio,cx) {
  if (d.active!==handle.tab || !Number.isFinite(ratio)) return;
  const value=Math.max(handle.min,Math.min(handle.max,Math.round(ratio)));
  if (value===handle.value) return;
  handle.value=value;
  d.tree=d.tree.map((root,i)=>i===handle.tab ? withRatio(root,handle.path,value) : root);
  cx.notify();
}

function divider(view,t,d,tab,path,node,minA,minB) {
  const row=node.axis==="row", axis=row?"x":"y", id=tab+"-"+path;
  const active=d.resize?.id===id;
  const tip=t.l(row?"Resize columns":"Resize rows")+" · "+share(node)+"% / "+(100-share(node))+"%";
  const help=tip+"\n"+t.l("Drag or use arrow keys. Double-click to split equally.");
  const handle=()=>{
    // The event and on_size_change are both in window pixels. The gutter
    // and the minimum sizes are specified in design pixels.
    const span=d.spans.get(id)-gutter*t.zoom;
    const min=span>0 ? Math.max(10,Math.ceil(100*minA*t.zoom/span)) : 10;
    const max=span>0 ? Math.min(90,Math.floor(100*(1-minB*t.zoom/span))) : 90;
    return {id,tab,path,axis,span,value:share(node),min:Math.min(50,min),max:Math.max(50,max)};
  };
  const grip=h_flex().id("cn-layout-resize-"+id).role("splitter").tab_index(0)
    .accessibility_label(tip).tooltip(help).flex_none().items_center().justify_center().rounded(5)
    .when(row,el=>el.w(gutter).cursor_col_resize())
    .when(!row,el=>el.h(gutter).cursor_row_resize())
    .text_color(active?t.accent:t.dim)
    .hover(s=>s.bg(t.hover).text_color(t.accent))
    .focus(s=>s.bg(t.selected).text_color(t.accent))
    .on_mouse_down("left",(e,cx)=>{
      cx.stop_propagation();
      if (!view.commitName()) return;
      d.drag=d.resize=null;
      const h=handle();
      if (e.click_count===2) return adjust(d,h,50,cx);
      if (!(h.span>0) || !e.position) return;
      d.resize={...h,origin:e.position[axis],start:Math.min(h.max,Math.max(h.min,h.value))};
      cx.notify();
    })
    .on_key_down(({key},cx)=>{
      const change=(row?{left:-1,right:1}:{up:-1,down:1})[key];
      if (!change && key!=="enter") return;
      cx.stop_propagation();
      if (view.commitName()) adjust(d,handle(),change?share(node)+change:50,cx);
    })
    .child(div().rounded_full().bg(active?t.accent:t.input)
      .when(row,el=>el.w(3).h(30)).when(!row,el=>el.w(30).h(3)));
  return grip;
}

export const layoutOf = team => team.layout ?? team.crew.members.map(m=>m.id);
export const leaves = node => typeof node==="string" ? [node] : [...leaves(node.a),...leaves(node.b)];
const depth=n=>typeof n==="string" ? 0 : 1+Math.max(depth(n.a),depth(n.b));
const namesFor=(owner,tree)=>tree.map((_,i)=>owner?.tab_names?.[i] || "");
const draft=(tree,names)=>({tree,names:names || tree.map(()=>"")});
const expected=team=>({expected_layout:layoutOf(team),expected_tab_names:namesFor(team,layoutOf(team))});
const validName=s=>typeof s==="string" && [...s].length<=64 && !/[\u0000-\u001f\u007f-\u009f]/u.test(s);

// Use stable draft keys for template rows. An ID can be edited, or temporarily
// empty. Removing a leaf collapses its old split, preserving the surviving tab.
function mapTree(node,map) {
  if (typeof node==="string") return map(node);
  const a=mapTree(node.a,map), b=mapTree(node.b,map);
  return a==null || b==null ? a ?? b : {...node,a,b};
}
function remap(d,map,ids=[]) {
  const tree=[], names=[];
  d.tree.forEach((n,i)=>{
    const next=mapTree(n,map);
    if (next!=null) { tree.push(next); names.push(d.names[i]); }
  });
  const present=new Set(tree.flatMap(leaves));
  for (const id of ids) if (!present.has(id)) { tree.push(id); names.push(""); }
  return draft(tree,names);
}

function validLayout(original,{tree,names}) {
  if (!Array.isArray(tree) || !Array.isArray(names) ||
      tree.length!==names.length || !names.every(validName)) return false;
  const remaining=new Set(original.flatMap(leaves));
  const valid=(node,level)=>typeof node==="string" ? remaining.delete(node) :
    level<8 && ["row","column"].includes(node?.axis) && validRatio(node.ratio) && valid(node.a,level+1) && valid(node.b,level+1);
  return tree.every(n=>valid(n,0)) && !remaining.size;
}

// Read before previewing and before submission, even if the form hasn't
// rendered since Apply. Only the originating mod instance can take the reply.
function returned(d) {
  if (!d.token) return d;
  const reply=cn({op:"layout_draft.take",token:d.token});
  if (!reply) return d;
  d.token=null;
  if (validLayout(d.tree,reply)) Object.assign(d,reply,{applied:true});
  return d;
}

function moveTab(d,from,to,side) {
  const src=d.tree.findIndex(n=>leaves(n).includes(from));
  const dst=d.tree.findIndex(n=>leaves(n).includes(to));
  if (src<0 || (dst<0 && side!=="last") || (side==="join" && dst===src) ||
      (side!=="before" && to===from)) return;
  const tree=[...d.tree],names=[...d.names];
  const reduced=mapTree(tree[src],id=>id===from ? null:id);
  const name=reduced==null ? names[src] : "";
  if (reduced==null) { tree.splice(src,1); names.splice(src,1); }
  else tree[src]=reduced;
  const i=side==="last" ? tree.length : dst-(reduced==null && src<dst ? 1:0);
  if (side==="before" || side==="last") {
    tree.splice(i,0,from); names.splice(i,0,name);
  } else if (side==="join") tree[i]={axis:"row",a:tree[i],b:from};
  else {
    const first=side==="left" || side==="top";
    tree[i]=mapTree(tree[i],id=>id!==to ? id : {axis:["left","right"].includes(side)?"row":"column",
      a:first ? from:to,b:first ? to:from});
  }
  return {tree,names,index:i};
}

function edge({local_position:p,bounds:b}) {
  const x=p.x/b.width, y=p.y/b.height;
  return Math.min(x,1-x)<=Math.min(y,1-y) ? (x<.5?"left":"right") : (y<.5?"top":"bottom");
}
const inside=(p,b)=>b && p.x>=b.x && p.y>=b.y && p.x<b.x+b.width && p.y<b.y+b.height;
function open(props) {
  // Native overlay dimensions are fixed at open. Resize our own surface
  // within the transparent modal so the live draft and inputs stay mounted.
  openOverlay({mod:"herdr-cn",kind:"dialog",frame:"none",modal:true,width:1,height:1,props:{page:"layout-edit",...props}});
}

function previewIcon(t,tree) {
  return h_flex().w(48).h(34).flex_none().rounded(8).p(3).bg(t.surface).border_1().border_color(t.input)
    .child(mini(t,tree,40,26));
}
function mini(t,node,w,h) {
  // Give both axes a definite size. A centered flex child with no text has
  // zero intrinsic height in the native button, even when the row is tall.
  if (typeof node==="string" || (node.axis==="row" ? w:h)<6)
    return div().w(w).h(h).rounded(2).bg((shell(String(node))?t.dim:t.accent).slice(0,7)+"70");
  const row=node.axis==="row", span=(row?w:h)-2;
  const first=Math.max(2,Math.min(span-2,Math.round(span*share(node)/100)));
  const part=(child,size)=>mini(t,child,row?size:w,row?h:size);
  return (row?h_flex():v_flex()).w(w).h(h).flex_none().gap(2)
    .child(part(node.a,first)).child(part(node.b,span-first));
}
function profile(t,m) {
  return {id:m.id,name:m.display_name || "@"+m.id,avatar:m.avatar || "preset:"+avatarPreset(m)};
}
function formMember(t,m,id) {
  const value=key=>m.input[key].ref.value().trim();
  const member={id:value("id"),role:value("role"),avatar:m.avatar};
  return {id,display_name:value("display_name") || (member.id ? "@"+member.id : member.role || t.l("New role")),
    avatar:m.avatar || "preset:"+avatarPreset(member)};
}

export const teamLayout = {
  initPreview(crew) {
    const tree=crew?.layout ?? crew?.members.map(m=>m.id) ?? [];
    return draft(tree,namesFor(crew,tree));
  },

  creationLayoutArgs() {
    const d=returned(this.creationLayout);
    return {layout:d.tree,tab_names:d.names};
  },

  initFormLayout(f,crew) {
    if (f.target) {
      const tree=layoutOf(f.target);
      f.preview=draft([...tree,pending],[...namesFor(f.target,tree),""]);
    } else {
      const keys=new Map(crew?.members.map((m,i)=>[m.id,formId(f.rows[i])]));
      // Ordinary shells belong to the live team and cannot enter a template.
      f.preview=remap(this.initPreview(crew),id=>keys.get(id),f.rows.map(formId));
    }
  },

  templateLayoutArgs(f,members) {
    const ids=new Map(f.rows.map((m,i)=>[formId(m),members[i].id]));
    const d=remap(returned(f.preview),id=>ids.get(id),members.map(m=>m.id));
    return {layout:d.tree,tab_names:d.names};
  },

  addLayoutArgs(f,id) {
    const d=remap(returned(f.preview),key=>key===pending ? id:key);
    return {...expected(f.target),layout:d.tree,tab_names:d.names};
  },

  formLayoutPreview(t,f) {
    const members=f.target ? [...f.target.crew.members,formMember(t,f.rows[0],pending)]
      : f.rows.map(m=>formMember(t,m,formId(m)));
    if (!f.target) {
      const ids=new Set(members.map(m=>m.id));
      Object.assign(f.preview,remap(returned(f.preview),id=>ids.has(id)?id:null,ids));
    }
    const preview=this.layoutPreview(t,f.preview,members,!f.target);
    if (f.target || !f.preview.applied) return preview;
    // The header can be offscreen after editing a long list of members.
    return h_flex().w_full().min_w(0).gap(8).items_center()
      .child(div().flex_1().min_w(0).child(preview))
      .child(button(t,"layout-save-template",t.l("Save template"),()=>this.saveCrew(),"primary",
        this.smallRoles?null:"check").flex_none());
  },

  layoutPreview(t,preview,members,template=false) {
    const {l}=t,d=returned(preview);
    const openDraft=()=>{
      this.review=this.menu=null;
      if (this.form) this.form.menu=null;
      d.token=cn({op:"layout_draft.begin"});
      open({draft:{token:d.token,template,tree:d.tree,names:d.names,members:members.map(m=>profile(t,m))}});
    };
    const name=l(template ? (d.applied?"Layout draft":"Default layout") : "Session layout");
    const count=d.tree.length, thumbnails=this.narrowRoles?0:this.smallRoles?1:this.wide?5:2;
    return button(t,"layout-preview",name,openDraft,"icon","layout-grid",l("Edit layout")+" · "+name)
      .w_full().h(54).px(12).gap(8).rounded(12).border_color(t.border).bg(t.rail)
      .child(text(name,t.foreground,12.5).font_medium().truncate())
      .child(label(t,t.en?count+(count===1?" tab":" tabs"):count+" 页").flex_none())
      .child(div().flex_1())
      .when(thumbnails,el=>el.child(h_flex().gap(4).flex_none()
        .children(d.tree.slice(0,thumbnails).map(tree=>previewIcon(t,tree)))))
      .child(svg("mods/workspace-chrome/chevron-right.svg").size(14).flex_none());
  },

  openLayout(team) {
    this.review=this.menu=null;
    open({...this.scope,team:team.id,pane:this.view.pane});
  },

  initLayoutEditor() {
    try {
      const request=this.options.draft;
      const team=request ? null : this.dialogTeam()?.team;
      if (!request && !team) return this.fail("The workspace is unavailable.");
      const tree=request?.tree ?? layoutOf(team);
      const names=request?.names ?? namesFor(team,tree);
      const profiles=request?.members ?? team.crew.members.map(m=>profile(this.t,m));
      const members=new Map(profiles.map(m=>[m.id,m]));
      for (const id of tree.flatMap(leaves)) if (shell(id)) members.set(id,{id,name:this.t.l("Terminal"),shell:true});
      if (!tree.length || tree.flatMap(leaves).some(id=>!members.has(id)))
        return this.fail("The workspace is unavailable.");
      const active=Math.max(0,tree.findIndex(n=>leaves(n).includes(pending)));
      this.layoutEdit={team,members,initial:draft(tree,names),tree,names,active,
        selected:members.has(pending)?pending:null,spans:new Map(),widths:new Map(),scroll:ScrollHandle.new()};
    } catch(e) { this.error=String(e.message ?? e); }
  },

  closeLayout() {
    if (this.closed) return;
    const d=this.layoutEdit;
    if (d?.rename) { release(d.rename.input);d.rename=null;this.error="";return; }
    this.closed=true;
    closeOverlay(this.options.overlay);
  },

  saveLayout() {
    const d=this.layoutEdit;
    if (!d || this.closed || !this.commitName()) return;
    if (!d.team) {
      if (!validLayout(this.options.draft.tree,d)) return this.fail("Check the layout and try again.");
      try {
        cn({op:"layout_draft.apply",tree:d.tree,names:d.names});
      } catch(e) { this.error=String(e.message ?? e);return; }
      return this.closeLayout();
    }
    const team=d.team;
    if (!cn({op:"team_views"}).some(v=>v.active && v.page==="team" && v.pane===this.options.pane &&
        v.id===team.id && v.space===team.space && v.project===team.project))
      return this.fail("The workspace is unavailable.");
    this.mutate({op:"team_layout",...this.scope,id:team.id,expected_crew:team.crew,
      ...expected(team),layout:d.tree,tab_names:d.names},()=>this.closeLayout());
  },

  renameTab(i) {
    if (!this.commitName()) return;
    const d=this.layoutEdit;
    d.drag=null;
    d.active=i;
    const original=caption(d,i);
    const input=fields({name:validName(original)?original:""},[],{name:original});
    d.rename={input,i,original};
    input.name.ref.on("submit",(_e,cx)=>{this.commitName();cx.notify();});
    input.name.ref.focus();
    input.name.ref.set_selected_range({start:0,end:input.name.ref.value().length});
  },

  commitName() {
    const d=this.layoutEdit;
    if (!d.rename) return true;
    const {input,i,original}=d.rename;
    const name=input.name.ref.value().trim();
    if (!validName(name)) {
      this.fail("Use at most 64 characters without control characters.");
      input.name.ref.focus();
      return false;
    }
    if (name!==original) d.names=d.names.map((n,index)=>index===i ? name : n);
    release(input);
    d.rename=null;
    this.error="";
    return true;
  },

  layoutEditor(t) {
    const {l}=t,d=this.layoutEdit;
    const close=button(t,"layout-back",l("Close"),()=>{
      if (d?.rename) { release(d.rename.input);d.rename=null; }
      this.closeLayout();
    },"icon","x").flex_none();
    if (!d) return h_flex().w_full().min_w(0).items_start().gap(8).p(16)
      .child(text(this.error,t.blocked).flex_1()).child(close);
    const reset=()=>{
      if (d.rename) release(d.rename.input);
      Object.assign(d,d.initial,{selected:null,drag:null,resize:null,rename:null,active:0});
      d.scroll.scroll_to_item(0);
      this.error="";
    };
    const move=(from,to,side)=>{
      if (!this.commitName()) return;
      const result=moveTab(d,from,to,side);
      if (!result) return;
      if (result.tree.some(n=>depth(n)>8)) return this.fail("Use at most 8 nested splits.");
      d.tree=result.tree;
      d.names=result.names;
      d.active=result.index;
      d.selected=null;
      d.scroll.scroll_to_item(result.index);
      this.error="";
    };
    // A release outside the last measured target (even on a native terminal)
    // cancels. Switching the preview on hover never changes the actual draft.
    const resize=(position,cx,finish)=>{
      const h=d.resize;
      if (position && (h.moved || position[h.axis]!==h.origin)) {
        h.moved=true;
        adjust(d,h,h.start+100*(position[h.axis]-h.origin)/h.span,cx);
      }
      if (finish) { d.resize=null;cx.notify(); }
    };
    const end=({position},cx)=>{
      if (d.resize) return resize(position,cx,true);
      const drag=d.drag;
      if (!drag) return;
      d.drag=null;
      if (inside(position,drag.bounds)) move(drag.from,drag.to,drag.side);
      cx.notify();
    };
    const track=({position,pressed_button},cx)=>{
      if (d.resize) return resize(pressed_button==="left"?position:null,cx,pressed_button!=="left");
      if (!d.drag) return;
      if (pressed_button!=="left") { d.drag=null;cx.notify(); }
      else if (d.drag.bounds && !inside(position,d.drag.bounds)) {
        d.drag.bounds=d.drag.side=d.drag.to=null;
        cx.notify();
      }
    };
    const drop=(to,kind,tab)=>(e,cx)=>{
      const drag=d.drag;
      if (!drag || e.pressed_button!=="left") return;
      if (!kind && drag.from===to) return;
      const side=kind || edge(e);
      if (side==="join" && leaves(d.tree[tab]).includes(drag.from)) return;
      if (drag.to===to && drag.side===side) return;
      if (side==="join") drag.tab=tab;
      Object.assign(drag,{to,side,bounds:e.bounds});
      cx.notify();
    };
    const select=(id,source=false)=>{
      if (!this.commitName()) return;
      const side=d.press?.id===id ? d.press.side : "right";
      d.press=null;
      if (!source && d.selected && d.selected!==id) return move(d.selected,id,side);
      d.selected=d.selected===id ? null:id;
    };
    const start=id=>(e,cx)=>{
      cx.stop_propagation();
      if (this.commitName()) {
        d.resize=null;
        d.press=e.local_position && e.bounds ? {id,side:edge(e)} : null;
        d.drag={from:id};
        cx.notify();
      }
    };
    const active=d.drag?.tab ?? d.active;
    const moving=d.drag?.from || d.selected;
    const dragSide=d.drag?.side;
    const heading=(tree,i)=>{
      const captionText=caption(d,i),to=leaves(tree)[0];
      const hover=d.drag?.to===to && dragSide==="join";
      if (d.rename?.i===i) {
        const {ref}=d.rename.input.name;
        return h_flex().h(34).w(this.smallRoles?150:194).flex_none().items_center().rounded(8).border_1().border_color(t.accent).bg(t.surface)
          .child(Input.new(ref).accessibility_label(l("Tab name")).h(30).px(8).min_w(0).flex_1().text_size(13).text_color(t.foreground))
          .child(button(t,"layout-rename-ok",l("Confirm tab name"),()=>this.commitName(),"icon","check").flex_none().text_color(t.accent));
      }
      const tip=captionText+" · "+l("Double-click to rename");
      return control(t,"tab-"+i,tip,(e)=>{
        if (e.click_count===2) this.renameTab(i);
        else if (this.commitName()) d.active=i;
      }).h(34).px(10).gap(6).max_w(this.smallRoles?150:195).flex_none().aria_selected(i===active)
        .on_mouse_move(drop(to,"join",i))
        .when(i===active,el=>el.bg(t.surface).border_color(t.input))
        .when(hover,el=>el.bg(t.selected).border_color(t.accent))
        .child(svg("mods/herdr-cn/layout-grid.svg").size(15).text_color(i===active?t.foreground:t.muted).flex_none())
        .child(text(captionText,i===active?t.foreground:t.muted).font_medium().truncate());
    };
    const insert=(tree,i)=>{
      // Keep the same gap while dragging, but no empty tab stops before a
      // session is selected. A plus marks each actionable insertion point.
      if (!moving) return h_flex().w(18).h(34).flex_none().justify_center().items_center()
        .child(div().w(1).h(14).bg(t.border));
      const to=leaves(tree)[0],hot=d.drag?.to===to && dragSide==="before";
      return control(t,"before-"+i,l("Move to a new tab before")+" "+caption(d,i),
        ()=>move(moving,to,"before"))
        .h(34).w(18).flex_none().on_mouse_move(drop(to,"before",i))
        .child(hot ? div().w(4).h(28).rounded_full().bg(t.accent) :
          svg("mods/workspace-chrome/plus.svg").size(14).text_color(t.muted));
    };
    const tabBar=h_flex().w_full().min_w(0).h(44).flex_none().items_center().gap(6)
      .child(h_flex().id("cn-layout-tabs").min_w(0).flex_1().items_center()
        .overflow_x_scrollbar().mode("hover").track_scroll(d.scroll)
        .children(d.tree.map((tree,i)=>h_flex().items_center().flex_none().child(insert(tree,i)).child(heading(tree,i))))
        .when(moving,el=>el.child(control(t,"separate",l("Move to a separate tab"),()=>move(moving,null,"last"))
          .on_mouse_move(drop(null,"last")).h(34).ml(8).px(9).flex_none().gap(5).border_dashed()
          .border_color(dragSide==="last"?t.accent:t.input).text_color(t.muted)
          .when(dragSide==="last",el=>el.bg(t.selected))
          .child(svg("mods/workspace-chrome/plus.svg").size(14)).child(label(t,l("New tab"))))))
      .child(button(t,"layout-rename",l("Rename tab"),()=>this.renameTab(active),"icon","square-pen",
        l("Rename tab")+" · "+caption(d,active)).flex_none());
    const source=m=>control(t,"source-"+m.id,l("Move session")+" · "+m.name,()=>select(m.id,true))
      .w_full().h(40).px(8).justify_start().gap(8).cursor_grab().flex_none().aria_selected(moving===m.id)
      .on_mouse_down("left",start(m.id))
      .when(moving===m.id,el=>el.bg(t.selected).border_color(t.input))
      .child(face(t,m,26)).child(text(m.name,t.foreground).truncate().flex_1())
      .child(label(t,String(1+d.tree.findIndex(n=>leaves(n).includes(m.id)))).flex_none().min_w(16).text_center());
    // The scroller measures its immediate child. Carry both minimums up the
    // split tree so every tile is reachable even on a short, narrow preview.
    const tile=(node,path="")=>{
      if (typeof node!=="string") {
        const a=tile(node.a,path+"a"), b=tile(node.b,path+"b"), row=node.axis==="row";
        const width=row?a.width+gutter+b.width:Math.max(a.width,b.width);
        const height=row?Math.max(a.height,b.height):a.height+gutter+b.height;
        const id=active+"-"+path, size=row?"width":"height";
        // Weight an undecorated frame. Otherwise a leaf's padding and border
        // get added to its share while a nested container has neither.
        const part=(item,key,weight)=>h_flex().id("cn-layout-part-"+id+key)
          .min_w(item.width).min_h(item.height).items_stretch().flex_basis(0).flex_grow(weight)
          .child(item.el);
        const el=(row?h_flex():v_flex()).id("cn-layout-branch-"+id).min_w(width).min_h(height)
          .items_stretch().flex_1().on_size_change(bounds=>{ d.spans.set(id,bounds[size]); })
          .child(part(a,"a",share(node)))
          .child(divider(this,t,d,active,path,node,a[size],b[size]))
          .child(part(b,"b",100-share(node)));
        return {el,width,height};
      }
      const m=d.members.get(node), hot=d.drag?.to===node && sides[dragSide];
      const lines=wrappedName(m.name,d.widths.get(node) || 160);
      const width=112, height=106;
      const el=control(t,"cell-"+node,m.name+" · "+l("Move session"),()=>select(node))
        .relative().flex_1().min_w(width).min_h(height).flex_col().gap(6).p(9).rounded(12)
        .aria_selected(moving===node).overflow_hidden().cursor_grab().bg(t.surface)
        .border_color(hot?t.accent:moving===node?t.input:t.border)
        .when(moving===node,el=>el.bg(t.selected)).when(d.drag?.from===node,el=>el.opacity(0.62))
        .on_size_change(({width},cx)=>{
          const w=Math.round(width/t.zoom)-20;
          if (w>0 && w!==d.widths.get(node)) { d.widths.set(node,w);cx.notify(); }
        })
        .on_mouse_down("left",start(node)).on_mouse_move(drop(node))
        .on_key_down(({key},cx)=>{
          const side=({left:"left",right:"right",up:"top",down:"bottom"})[key];
          if (!side || !d.selected || d.selected===node) return;
          cx.stop_propagation();
          move(d.selected,node,side);
          cx.notify();
        })
        .child(face(t,m,38))
        .child(column().gap(0).children(lines.map(line=>text(line,t.foreground,13).w_full()
          .font_medium().text_center().line_height("18px").truncate())))
        .when(hot,el=>el.child(dropShade(t,dragSide)));
      return {el,width,height};
    };
    const canvas=tile(d.tree[active]);
    const hint=d.resize ? l(d.resize.axis==="x"?"Resize columns":"Resize rows")+"  "+d.resize.value+"% / "+(100-d.resize.value)+"%" :
      dragSide ? l(dragSide==="join"?"Move into tab":sides[dragSide]?.[1] || "New tab") :
      moving ? l("Select a session, then place it") : l("Drag a card to move it. Drag a divider to resize, or double-click it to split equally.");
    const compactHint=moving ? (t.en?"Pick a target edge":"点选目标边缘") : (t.en?"Drag dividers to resize":"拖动分隔线调整大小");
    const template=this.options.draft?.template;
    return v_flex().id("cn-layout-preview").size_full().min_w(0).min_h(0)
      .on_window_mouse_up("left",end).on_window_mouse_move(track)
      .child(h_flex().w_full().min_w(0).h(56).px(this.wide?18:10).gap(this.smallRoles?4:8).items_center()
        .flex_none().border_b(1).border_color(t.border)
        .when(!this.smallRoles,el=>el.child(svg("mods/herdr-cn/layout-grid.svg").size(18).flex_none().text_color(t.muted)))
        .child(title(t,l("Session layout")).text_size(this.smallRoles?15:17).line_height("24px")
          .flex_1().truncate().tooltip(l("Session layout")))
        .child(button(t,"layout-reset",l("Reset"),reset,"plain").flex_none().px(this.smallRoles?6:10))
        .child(button(t,"layout-save",l(template?"Apply to draft":"Apply layout"),()=>this.saveLayout(),"primary",
          null,template?l("Apply to the draft, then save the template to keep this layout."):undefined)
          .flex_none())
        .child(close))
      .when(!!this.error,el=>el.child(column().id("cn-layout-error").w_auto().mr(8).max_h(62).overflow_y_scrollbar().mode("hover")
        .child(text(this.error,t.blocked).px(16).py(5).flex_none())))
      .child(h_flex().w_full().min_w(0).items_stretch().flex_1().min_h(0).overflow_hidden()
        .when(this.wide,el=>el.child(v_flex().w(192).flex_none().min_h(0).p(10).gap(5).border_r(1).border_color(t.border)
          .child(label(t,l("Sessions")+" · "+d.members.size).px(9).py(6))
          .child(v_flex().id("cn-layout-roster").min_h(0).min_w(0).flex_1().gap(2).overflow_y_scrollbar().mode("hover")
            .children([...d.members.values()].map(source)))))
        .child(v_flex().flex_1().min_w(0).min_h(0).bg(t.rail).px(this.wide?14:10).pt(6).pb(12).gap(4)
          .child(tabBar)
          .child(div().id("cn-layout-canvas").flex_1().min_h(0).min_w(0).overflow_scrollbar().mode("hover")
            .child(h_flex().size_full().min_w(canvas.width).min_h(canvas.height).items_stretch().child(canvas.el)))))
      .child(h_flex().w_full().min_w(0).flex_none().items_center().gap(8).pl(this.wide?18:10).pr(38).py(9)
        .border_t(1).border_color(t.border)
        .child(label(t,this.wide || dragSide || d.resize?hint:compactHint)
          .flex_1().truncate().tooltip(hint).text_color(dragSide || d.resize?t.accent:t.muted)));
  },
};

function control(t,id,tip,action) {
  return h_flex().id("cn-layout-"+id).role("button").tab_index(0).accessibility_label(tip).tooltip(tip)
    .min_w(0).min_h(0).items_center().justify_center().rounded(8).cursor_pointer()
    .border_1().border_color("#00000000").focus(s=>s.border_color(t.accent)).hover(s=>s.bg(t.hover))
    .on_click((e,cx)=>{cx.stop_propagation();action(e);cx.notify();});
}
const caption=(d,i)=>d.names[i] || leaves(d.tree[i]).map(id=>d.members.get(id).name).join(" + ");
const face=(t,m,size)=>m.shell ? svg("mods/workspace-chrome/terminal.svg").size(size).text_color(t.muted).flex_none()
  : avatar(t,m,size);

function dropShade(t,side) {
  const color=t.accent.slice(0,7);
  return h_flex().absolute().rounded(10).bg(color+"22").border_1().border_color(color)
    .items_center().justify_center()
    .when(side==="left" || side==="right",el=>el.h_full().w("50%").top(0))
    .when(side==="top" || side==="bottom",el=>el.w_full().h("50%").left(0))
    .when(side==="left",el=>el.left(0)).when(side==="right",el=>el.right(0))
    .when(side==="top",el=>el.top(0)).when(side==="bottom",el=>el.bottom(0))
    .child(text(sides[side][0],t.accent,22).font_semibold());
}

// Use two separate, single-line GPUI labels. A long unbroken handle can
// wrap even without spaces, and the final line keeps native ellipsizing.
function wrappedName(name,width) {
  const chars=Array.from(name);
  let used=0;
  for (let i=0;i<chars.length;i++) {
    used+=/^[\x20-\x7e]$/.test(chars[i]) ? 8:14;
    if (used>width && i>0) return [chars.slice(0,i).join(""),chars.slice(i).join("")];
  }
  return [name];
}
