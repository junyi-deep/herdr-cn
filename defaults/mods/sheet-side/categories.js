import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState, ScrollHandle } from "gpui-base";
import { closeOverlay, cn, notify, openOverlay, run, setShared, shared, spaces, settings } from "herdr";
import { contextMenu, teamButton, teamDialog, teamsEnabled } from "./teams.js";

// Categories affect sidebar presentation only. In particular, never change
// a workspace's name, folder, Core order or team bindings on assignment.
const categoryKey = "cn.workspace.categories";
const beforeUncategorized = "cn.workspace.beforeUncategorized";
const visibilityKey = "cn.workspace.showCategories";
const selectionKey = "cn.workspace.selectedCategory";
export const categoriesVisible = () => shared(visibilityKey)!==false;
export function toggleCategories() {
  const show = !categoriesVisible();
  if (!show) setShared(selectionKey,null);
  setShared(visibilityKey,show);
}
const spaceKey = w => JSON.stringify([w.machine ?? null, w.id]);
const categoryText = text => typeof cn === "function" ? cn({op:"translate", text}) : text;
const categoryIcon = (glyph,size=15) => svg("mods/workspace-chrome/"+glyph+".svg").size(size).flex_none();

function categoryList() {
  const value = shared(categoryKey);
  return Array.isArray(value) ? value.filter(c => typeof c?.id === "string" && c.id &&
    typeof c.name === "string" && c.name && Array.isArray(c.members)) : [];
}

// The empty ID is a display-only heading. Store the IDs before it, so
// removing or renaming a category does not move it past surviving neighbors.
// Missing/null keeps the original default of placing it after all categories.
function categoryHeadings(items) {
  const saved=shared(beforeUncategorized);
  const before=Array.isArray(saved) ? new Set(saved) : null;
  const index=before ? items.filter(c=>before.has(c.id)).length : items.length;
  const headings=items.slice();
  headings.splice(index,0,{id:"",name:categoryText("Uncategorized")});
  return headings;
}

function selectedCategory(items,work) {
  const picked = shared(selectionKey);
  if (!items.length || !picked || !(picked.machine===null || typeof picked.machine==="string")) return;
  if (picked.machine && !(work ?? spaces()).some(w=>w.machine===picked.machine)) return;
  const name = picked.id==="" ? categoryText("Uncategorized") : items.find(c=>c.id===picked.id)?.name;
  if (name) return {...picked,name};
}

export function newSpaceButton(side,t,snapshot) {
  const current = () => categoriesVisible() && selectedCategory(categoryList());
  // Draw from the same category list as the headings. At activation, check
  // the identity again against live storage before starting a workspace.
  const picked = snapshot ? snapshot.picked : current();
  const label = picked ? [categoryText("New space"),picked.machine,picked.name].filter(Boolean).join(" · ") : "New space";
  return side.button(t,"sheet-new-space","plus",label,() => {
    const live = current();
    if (picked?.id!==live?.id || picked?.machine!==live?.machine) return;
    if (!live) return run("space.new");
    run("space.new",{machine:live.machine ?? ""});
  });
}

function assignCategory(items,key,id) {
  return items.map(c => {
    const members = c.members.filter(k => k !== key);
    if (c.id === id) members.push(key);
    return {...c,members};
  });
}

export function openCategories(target,category,action) {
  openOverlay({mod:"sheet-side",kind:"dialog",frame:"none",modal:true,width:464,
    props:{categories:true,target,...(category ? {category,action} : {})}});
}

const sameCategory = (items,category) => items.find(c => c.id===category?.id &&
  c.name===category.name && JSON.stringify(c.members)===JSON.stringify(category.members));

export function categoryMenuItems({category,overlay}) {
  let used=false;
  const act=action=>()=>{
    if (used) return;
    used=true;
    closeOverlay(overlay);
    const item=sameCategory(categoryList(),category);
    if (!item) return notify({level:"error",title:categoryText("Categories changed. Reopen this dialog and try again.")});
    if (action==="all" && item.members.length) return cn({op:"category_review"});
    openCategories(undefined,item,action==="all" ? "only" : action);
  };
  return [
    {label:"Edit category",icon:"square-pen",action:act("edit")},
    {label:"Delete category",icon:"trash",separated:true,danger:true,action:act("only"),
      tip:"Workspaces in this category will become uncategorized. Their sessions will be kept."},
    {label:"Delete category and all workspaces…",icon:"trash",danger:true,action:act("all"),
      tip:teamsEnabled() ? "Review every workspace, team and session before deleting." : "Review workspaces and sessions before deleting."},
  ];
}

export function categoryItem({space,machine,overlay}) {
  return {label:"Set category…", icon:"folder", action:() => {
    const w = spaces().find(w => w.id === space && (machine === undefined || (w.machine ?? null) === machine));
    closeOverlay(overlay);
    if (w) openCategories(spaceKey(w));
  }};
}

function categoryAction(t,id,label,click) {
  return h_flex().id(id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .items_center().gap(8).min_w(0).flex_none().rounded(7).cursor_pointer()
    .hover(s => s.bg(t.hover)).focus(s => s.bg(t.selected).text_color(t.accent))
    .on_click((_e,cx) => { cx.stop_propagation(); click(cx); });
}

// Reuse one lookup for all machines and drag targets in the current draw.
export class SpaceCategories {
  constructor(save) {
    this.save = save;
    this.visible = categoriesVisible();
    try { this.folded = new Set(JSON.parse(localStorage.getItem("categories.folded") ?? "[]")); }
    catch { this.folded = new Set(); }
    this.bySpace = new Map();
  }

  refresh(work) {
    this.visible = categoriesVisible();
    this.items = this.visible ? categoryList() : [];
    this.headings = this.items.length ? categoryHeadings(this.items) : [];
    this.picked = selectedCategory(this.items,work);
    if (this.picked?.created) this.folded.delete(JSON.stringify([this.picked.machine,this.picked.id]));
    this.bySpace.clear();
    for (const category of this.items) for (const key of category.members) this.bySpace.set(key,category.id);
  }

  category(w) { return this.bySpace.get(spaceKey(w)) ?? ""; }

  visibleSpaces(work) {
    if (!this.items.length || !this.folded.size) return work;
    return work.filter(w => !this.folded.has(JSON.stringify([w.machine ?? null,this.category(w)])));
  }

  beginDrag(w,category) {
    this.drag = {key:spaceKey(w),machine:w.machine ?? null,id:w.id,category,visible:this.visible};
  }

  // Workspace drags use a string ID. A header carries its own order snapshot
  // so dropping it on a workspace can never dispatch space.move or select it.
  beginSort(view,machine,id) {
    this.drag = null;
    view.pressed = {machine,id,order:this.headings.map(c=>c.id)};
    view.over = null;
  }

  sort(drag,machine,id) {
    if (machine!==drag.machine || drag.id===id || !categoriesVisible()) return;
    const items = categoryList();
    const headings=categoryHeadings(items);
    if (headings.length!==drag.order.length || headings.some((c,i)=>c.id!==drag.order[i]) ||
        new Set(drag.order).size!==headings.length) return;
    const from = drag.order.indexOf(drag.id), to = drag.order.indexOf(id);
    if (from<0 || to<0) return;
    // Reorder the live entries, preserving concurrent name and membership edits.
    headings.splice(to,0,headings.splice(from,1)[0]);
    const index=headings.findIndex(c=>c.id==="");
    const sorted=headings.filter(c=>c.id!=="");
    if (sorted.some((c,i)=>c.id!==items[i].id)) setShared(categoryKey,sorted);
    if (index!==drag.order.indexOf(""))
      setShared(beforeUncategorized,index===sorted.length ? null : sorted.slice(0,index).map(c=>c.id));
  }

  // A cross-category drop edits only shared sidebar metadata. Only a drop
  // on another row in the same category may return a Core reorder index.
  drop(from,machine,id,target) {
    const drag = this.drag;
    this.drag = null;
    if (!drag || drag.id !== from || drag.machine !== machine || drag.visible!==categoriesVisible()) return -1;
    const live = spaces();
    if (!live.some(w => spaceKey(w) === drag.key)) return -1;
    if (!drag.visible) return target ? live.findIndex(w=>spaceKey(w)===spaceKey(target)) : -1;
    const items = categoryList();
    const current = key => items.find(c => c.members.includes(key))?.id ?? "";
    if (drag.category !== current(drag.key) || (id && !items.some(c => c.id === id))) return -1;
    if (target) {
      const key = spaceKey(target);
      const index = live.findIndex(w => spaceKey(w) === key);
      if (index < 0 || current(key) !== id) return -1;
      if (drag.category === id) return index;
    }
    if (drag.category !== id) {
      setShared(categoryKey,assignCategory(items,drag.key,id));
      if (this.folded.delete(JSON.stringify([machine,id]))) this.save("categories.folded",[...this.folded]);
    }
    return -1;
  }

  dragHint(t,category,fromIndex,i) {
    if (this.drag?.category !== category)
      return div().absolute().inset_0().rounded(7).border_1().border_color(t.accent);
    return div().absolute().left(0).right(0).h(2).bg(t.accent)
      .when(fromIndex < i, line => line.bottom(0)).when(fromIndex > i, line => line.top(0));
  }

  header(t,view,machine,category,count) {
    const {id,name}=category;
    const key = JSON.stringify([machine,id]);
    const marker = "sheet-category-"+key;
    const closed = this.folded.has(key);
    const dragging = typeof view.pressed==="string" && this.drag?.machine === machine && this.drag.category !== id;
    const sorting = view.pressed?.machine===machine && view.pressed.order ? view.pressed : null;
    const destination = sorting && view.over===marker && sorting.id!==id;
    const label = categoryText(dragging ? "Move workspace to category" : closed ? "Expand category" : "Collapse category")+" · "+name;
    const picked = this.picked?.id===id && this.picked.machine===machine;
    const tip = (count ? label : categoryText("Drop a workspace here")+" · "+name) +
      "\n"+categoryText("New space there")+
      (this.headings.length>1 ? "\n"+categoryText("Drag onto another category to reorder.") : "");
    const header = categoryAction(t,marker,tip,cx => {
      if (!categoriesVisible() || (id && !categoryList().some(c=>c.id===id))) return;
      setShared(selectionKey,{machine,id});
      if (count) {
        if (closed) this.folded.delete(key); else this.folded.add(key);
        this.save("categories.folded",[...this.folded]);
      }
      cx.notify();
    });
    if (id) contextMenu(header,{menu:"category",category});
    return header.relative().h(27).mt(4).px(7).text_size(11.5).text_color(picked ? t.accent : count ? t.muted : t.dim)
      .aria_selected(picked).when(picked && !destination && !(dragging && view.over===marker),el=>el.bg(t.selected))
      .when(dragging && view.over === marker,el => el.bg(t.selected).border_1().border_color(t.accent))
      .when(sorting?.id===id && view.over!==null,el=>el.opacity(0.5))
      .when(!!destination,el=>el.bg(t.selected)
        .child(div().absolute().left(0).right(0).h(2).bg(t.accent)
          .when(sorting.order.indexOf(sorting.id)<sorting.order.indexOf(id),line=>line.bottom(0))
          .when(sorting.order.indexOf(sorting.id)>sorting.order.indexOf(id),line=>line.top(0))))
      .child(categoryIcon("folder",15).text_color(count && !closed ? t.muted : t.dim))
      .child(div().flex_1().min_w(0).truncate().font_medium().child(name))
      .child(div().text_color(t.dim).child(String(count)))
      .on_mouse_down("left",() => {
        if (this.headings.length>1) this.beginSort(view,machine,id);
      })
      .on_mouse_move((_e,cx) => {
        if (view.pressed === null) return;
        const valid = view.pressed.order ? view.pressed.machine===machine && view.pressed.id!==id
          : this.drag?.machine === machine && this.drag.category !== id;
        const over = valid ? marker : null;
        if (over !== view.over) { view.over = over; cx.notify(); }
      })
      .on_mouse_up("left",(_e,cx) => {
        if (view.pressed === null) return;
        const from = view.pressed;
        if (view.over === marker) {
          if (from.order) this.sort(from,machine,id);
          else this.drop(from,machine,id);
        }
        view.pressed = view.over = null;
        if (from.order && from.id===id && from.machine===machine) return;
        cx.stop_propagation();
        cx.notify();
      });
  }

  grouped(t,list,view) {
    if (!this.items.length) return list;
    const groups = new Map();
    for (const row of list) {
      const id = this.category(row.w);
      if (!groups.has(id)) groups.set(id,[]);
      groups.get(id).push(row);
    }
    const machine = list[0]?.w.machine ?? null;
    return this.headings.flatMap(category => {
      const {id}=category;
      // Keep empty targets in place while dragging, including Uncategorized.
      const rows = groups.get(id) ?? [];
      const header = this.header(t,view,machine,category,rows.length);
      if (!rows.length || this.folded.has(JSON.stringify([machine,id]))) return [{header}];
      // A worktree in a different category from its checkout is a root row.
      const mains = new Set(rows.filter(r => r.g && !r.g.linked).map(r => r.g.repo));
      return [{header}, ...rows.map(r => r.tree && !mains.has(r.g?.repo) ? {...r,tree:false} : r)];
    });
  }
}

// Keep each line's height when the containing scroll view measures a long
// unbroken path. The name and the end of the folder both need to be visible.
const categoryLine = (text,small=false) => div().min_w(0).w_full().flex_none()
  .text_size(small ? 11.5 : 13).line_height(small ? "18px" : "20px")
  .truncate().when(small,el=>el.text_ellipsis_middle()).child(text);

function categoryTarget(t,workspace) {
  const name = workspace.name || workspace.id;
  const detail = [workspace.machine,workspace.folder].filter(Boolean).join(" · ");
  const tip = [name,detail].filter(Boolean).join("\n");
  return v_flex().id("category-target").w_full().min_w(0).flex_none().gap(2)
    .tab_index(0).accessibility_label(tip).tooltip(tip).rounded(4).focus(s=>s.bg(t.selected))
    .child(categoryLine(name).font_medium())
    .when(!!detail,el=>el.child(categoryLine(detail,true).text_color(t.muted)));
}

export class CategoryDialog {
  constructor({overlay,target,category,action},cx) {
    this.overlay = overlay;
    this.target = target;
    this.items = categoryList();
    this.focus = cx.focus_handle();
    this.rowFocus = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    this.cursor = 0;
    cx.bind_keys?.([{keystroke:"down",context:"CategoryName > Input",action:"category_first"}]);
    this.focus.focus();
    this.name = InputState.new({value:"",placeholder:categoryText("Category name")});
    this.name.on("submit",(_e,cx) => this.save(cx));
    if (category) {
      const item=sameCategory(this.items,category);
      if (!item) this.error="Categories changed. Reopen this dialog and try again.";
      else {
        this.begin(item);
        if (action==="only") { this.deleting=true;this.direct=true;this.focus.focus(); }
      }
    } else if (!this.items.length) this.begin();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.name.release();
    this.scroll.release();
    this.rowFocus.release();
    closeOverlay(this.overlay);
  }

  begin(item) {
    this.cursor = 0;
    this.scroll.scroll_to_item(0);
    this.draft = item ?? {id:"",name:"",members:this.target ? [this.target] : []};
    this.selected = new Set(this.draft.members);
    this.name.set_value(this.draft.name);
    this.name.focus();
    this.name.set_selected_range({start:0,end:this.draft.name.length});
    this.error = null;
  }

  commit(next,cx,pick) {
    if (this.closed) return;
    if (JSON.stringify(this.items) !== JSON.stringify(categoryList()) ||
        (this.target && !spaces().some(w => spaceKey(w) === this.target))) {
      this.error = "Categories changed. Reopen this dialog and try again.";
      cx.notify();
      return;
    }
    setShared(categoryKey,next);
    if (pick!==undefined && categoriesVisible()) {
      const w = spaces().find(w=>this.target ? spaceKey(w)===this.target : w.active);
      setShared(selectionKey,{id:pick ?? "",machine:w?.machine ?? null});
    }
    this.close();
  }

  assign(id,cx) {
    this.commit(assignCategory(this.items,this.target,id),cx,id);
  }

  save(cx) {
    if (this.closed || !this.draft || this.deleting) return;
    const name = this.name.value().trim();
    const id = this.draft.id;
    if (!name || [...name].length > 64 || /[\u0000-\u001f\u007f-\u009f]/u.test(name) ||
        this.items.some(c => c.id !== id && c.name.toLowerCase() === name.toLowerCase())) {
      this.error = "Enter a unique category name with 1–64 characters.";
      this.name.focus();
      cx.notify();
      return;
    }
    const item = {id:id || Date.now()+"-"+Math.random().toString(36).slice(2),name,members:[...this.selected]};
    const next = this.items.map(c => c.id === id ? item :
      {...c,members:c.members.filter(k => !this.selected.has(k))});
    if (!id) next.push(item);
    this.commit(next,cx,id ? undefined : item.id);
  }

  move(index,cx) {
    if (this.closed || !this.count) return;
    this.cursor = Math.max(0,Math.min(index,this.count-1));
    this.scroll.scroll_to_item(this.cursor);
    this.rowFocus.focus();
    cx.notify();
  }

  choice(t,index,id,label,detail,checked,action,edit=false) {
    const actionLabel = edit ? "Edit category" : detail ? "Choose workspaces" : "Set category…";
    const tip = [categoryText(actionLabel),label,detail].filter(Boolean).join(" · ");
    const choose = cx => { this.move(index,cx); action(cx); };
    return categoryAction(t,id,tip,choose).px(9).h(detail ? 54 : 34)
      .tab_stop(this.cursor===index).when(this.cursor===index,el=>el.track_focus(this.rowFocus))
      .on_key_down(({key},cx)=>{
        const at = {up:index-1,down:index+1,home:0,end:this.count-1,pageup:index-this.page,pagedown:index+this.page}[key];
        if (key==="space" || key==="enter") choose(cx);
        else if (typeof at==="number") this.move(at,cx);
        else return;
        cx.stop_propagation();
      })
      .when(checked,el => el.bg(t.selected).text_color(t.accent)).aria_selected(checked)
      .child(categoryIcon(edit ? "folder" : checked ? "circle-check" : "square"))
      .child(v_flex().min_w(0).flex_1().gap(2).child(categoryLine(label))
        .when(!!detail,el => el.child(categoryLine(detail,true).text_color(t.dim))))
      .when(edit,el => el.child(categoryIcon("square-pen").text_color(t.dim)));
  }

  content(t,body,cap,compact) {
    const title = text => div().font_semibold().text_size(16).line_height("22px").flex_none().child(text);
    const list = rows => {
      const step = this.draft ? 56 : 36;
      const fixed = this.draft ? (compact ? 180 : 280) : (compact ? 110 : 144) + (this.target ? 52 : 0);
      const height = Math.min(rows.length*step-2,336,Math.max(step,cap-fixed-(this.error ? 44 : 0)));
      this.count = rows.length;
      this.page = Math.max(1,Math.floor(height/step));
      return v_flex().id("category-choices").w_full().min_w(0).min_h(0).flex_shrink(1).gap(2)
        .h(Math.max(0,height)).pr(12).overflow_y_scrollbar().mode("always").track_scroll(this.scroll).children(rows);
    };
    const actions = () => h_flex().justify_end().items_center().gap(8).flex_wrap().flex_none();
    const cancel = () => teamButton(t,"category-cancel","Cancel",() => this.close());
    if (!this.draft) {
      const target = spaces().find(w => spaceKey(w) === this.target);
      const assigned = this.items.find(c => c.members.includes(this.target));
      const choices=this.target ? categoryHeadings(this.items) : this.items;
      const rows = choices.map((c,i) => !c.id ?
        this.choice(t,i,"category-unset",c.name,null,!assigned,cx=>this.assign(null,cx)) :
        this.choice(t,i,"category-item-"+c.id,c.name,null,assigned === c,cx => {
        if (this.target) return this.assign(c.id,cx);
        this.begin(c);
        cx.notify();
      },!this.target));
      return body.child(title("Workspace categories"))
        .when(!!target,el => el.child(categoryTarget(t,target)))
        .when(!!rows.length,el => el.child(list(rows)))
        .child(actions().child(cancel()).child(teamButton(t,"category-new","New category",cx => {
          this.begin(); cx.notify();
        },"primary")));
    }
    if (this.deleting) return body.child(title("Delete category"))
      .child(categoryLine(this.draft.name).tooltip(this.draft.name))
      .child(div().text_color(t.muted).child("Workspaces in this category will become uncategorized. Their sessions will be kept."))
      .child(actions().child(this.direct ? cancel() : teamButton(t,"category-back","Back",cx => {
        this.deleting = false; this.name.focus(); cx.notify();
      })).child(teamButton(t,"category-confirm","Delete category",cx =>
        this.commit(this.items.filter(c => c.id !== this.draft.id),cx),"danger")));
    const editing = !!this.draft.id;
    const current = new Map();
    for (const c of this.items) for (const key of c.members) current.set(key,c.name);
    const rows = spaces().map((w,i) => {
      const key = spaceKey(w);
      const detail = [current.get(key),w.machine,w.folder,w.id].filter(Boolean).join(" · ");
      return this.choice(t,i,"category-space-"+key,w.name,detail,this.selected.has(key),cx => {
        if (this.selected.has(key)) this.selected.delete(key); else this.selected.add(key);
        cx.notify();
      });
    });
    const help = "Each workspace belongs to one category. Selecting it here moves it from its current category.";
    return body.child(title(editing ? "Edit category" : "New category"))
      .child(v_flex().key_context("CategoryName").flex_none()
        .on_action("category_first",(_e,cx)=>this.move(0,cx))
        .child(Input.new(this.name).accessibility_label("Category name").h(36).w_full().px(9).rounded(9)
          .border_1().border_color(t.input).focus(s => s.border_color(t.accent))))
      .child(div().font_medium().flex_none().tooltip(help).child(categoryText("Choose workspaces")+" · "+rows.length))
      .when(!compact,el=>el.child(div().text_size(12).text_color(t.muted).flex_none().child(help)))
      .child(list(rows))
      .child(actions().when(editing,el => el.child(teamButton(t,"category-delete","Delete category",cx => {
        this.deleting = true; this.error = null; this.focus.focus(); cx.notify();
      },"danger")).child(div().flex_1())).child(cancel())
        .child(teamButton(t,"category-save",editing ? "Save" : "Create",cx => this.save(cx),"primary")));
  }

  render(t) {
    // The overlay caps fitted dialogs at 85% of the viewport. Give the
    // choices a real height and a single scroll owner, keeping actions in view.
    const cap = Math.floor((globalThis.window?.viewport_size?.().height || 800)*0.85/(settings().zoom || 1));
    const compact = cap<412;
    const fixed = !this.deleting && cap>=240 && v_flex().min_h(0).flex_shrink(1).w_full()
      .p(compact ? 10 : 20).gap(compact ? 6 : 12);
    return teamDialog(t,"category-dialog",this.focus,() => this.close(),body => this.content(t,body,cap,compact)
      .when(!!this.error,el => el.child(div().flex_none().text_color(t.blocked).child(this.error))),fixed);
  }
}
