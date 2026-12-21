import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState } from "gpui-base";
import { closeOverlay, cn, notify, openOverlay, setShared, shared, spaces } from "herdr";
import { contextMenu, teamButton, teamDialog } from "./teams.js";

// Categories affect sidebar presentation only. In particular, never change
// a workspace's name, folder, Core order or team bindings on assignment.
const categoryKey = "cn.workspace.categories";
const visibilityKey = "cn.workspace.showCategories";
export const categoriesVisible = () => shared(visibilityKey)!==false;
export const toggleCategories = () => setShared(visibilityKey,!categoriesVisible());
const spaceKey = w => JSON.stringify([w.machine ?? null, w.id]);
const categoryText = text => typeof cn === "function" ? cn({op:"translate", text}) : text;
const categoryIcon = (glyph,size=15) => svg("mods/workspace-chrome/"+glyph+".svg").size(size).flex_none();

function categoryList() {
  const value = shared(categoryKey);
  return Array.isArray(value) ? value.filter(c => typeof c?.id === "string" && c.id &&
    typeof c.name === "string" && c.name && Array.isArray(c.members)) : [];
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
      tip:"Review every workspace, team and session before deleting."},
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

  refresh() {
    this.visible = categoriesVisible();
    this.items = this.visible ? categoryList() : [];
    this.bySpace.clear();
    for (const category of this.items) for (const key of category.members) this.bySpace.set(key,category.id);
  }

  category(w) { return this.bySpace.get(spaceKey(w)) ?? ""; }

  beginDrag(w,category) {
    this.drag = {key:spaceKey(w),machine:w.machine ?? null,id:w.id,category,visible:this.visible};
  }

  // Workspace drags use a string ID. A header carries its own order snapshot
  // so dropping it on a workspace can never dispatch space.move or select it.
  beginSort(view,machine,id) {
    this.drag = null;
    view.pressed = {machine,id,order:this.items.map(c=>c.id)};
    view.over = null;
  }

  sort(drag,machine,id) {
    if (machine!==drag.machine || !id || drag.id===id || !categoriesVisible()) return;
    const items = categoryList();
    if (items.length!==drag.order.length || items.some((c,i)=>c.id!==drag.order[i]) ||
        new Set(drag.order).size!==items.length) return;
    const from = drag.order.indexOf(drag.id), to = drag.order.indexOf(id);
    if (from<0 || to<0) return;
    // Reorder the live entries, preserving concurrent name and membership edits.
    items.splice(to,0,items.splice(from,1)[0]);
    setShared(categoryKey,items);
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
    const destination = sorting && id && view.over===marker && sorting.id!==id;
    const label = categoryText(dragging ? "Move workspace to category" : closed ? "Expand category" : "Collapse category")+" · "+name;
    const empty = categoryText("Drop a workspace here")+" · "+name;
    const tip = (count ? label : categoryText("Edit category")+" · "+name) +
      (id && this.items.length>1 ? "\n"+categoryText("Drag onto another category to reorder.") : "");
    const header = count || id ? categoryAction(t,marker,tip,cx => {
      if (!count) return openCategories(undefined,category,"edit");
      if (closed) this.folded.delete(key); else this.folded.add(key);
      this.save("categories.folded",[...this.folded]);
      cx.notify();
    })
      : h_flex().id(marker).items_center().gap(8).min_w(0).flex_none().rounded(7)
        .accessibility_label(empty).tooltip(empty);
    if (id) contextMenu(header,{menu:"category",category});
    return header.relative().h(27).mt(4).px(7).text_size(11.5).text_color(count ? t.muted : t.dim)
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
        if (id && this.items.length>1) this.beginSort(view,machine,id);
      })
      .on_mouse_move((_e,cx) => {
        if (view.pressed === null) return;
        const valid = view.pressed.order ? id && view.pressed.machine===machine && view.pressed.id!==id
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
    if (!this.items.length || !list.length) return list;
    const groups = new Map();
    for (const row of list) {
      const id = this.category(row.w);
      if (!groups.has(id)) groups.set(id,[]);
      groups.get(id).push(row);
    }
    const machine = list[0].w.machine ?? null;
    return [...this.items,{id:"",name:categoryText("Uncategorized")}].flatMap(category => {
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
    closeOverlay(this.overlay);
  }

  begin(item) {
    this.draft = item ?? {id:"",name:"",members:this.target ? [this.target] : []};
    this.selected = new Set(this.draft.members);
    this.name.set_value(this.draft.name);
    this.name.focus();
    this.name.set_selected_range({start:0,end:this.draft.name.length});
    this.error = null;
  }

  commit(next,cx) {
    if (this.closed) return;
    if (JSON.stringify(this.items) !== JSON.stringify(categoryList()) ||
        (this.target && !spaces().some(w => spaceKey(w) === this.target))) {
      this.error = "Categories changed. Reopen this dialog and try again.";
      cx.notify();
      return;
    }
    setShared(categoryKey,next);
    this.close();
  }

  assign(id,cx) {
    this.commit(assignCategory(this.items,this.target,id),cx);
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
    this.commit(next,cx);
  }

  choice(t,id,label,detail,checked,action,edit=false) {
    const actionLabel = edit ? "Edit category" : detail ? "Choose workspaces" : "Set category…";
    const tip = [categoryText(actionLabel),label,detail].filter(Boolean).join(" · ");
    return categoryAction(t,id,tip,action).px(9).py(7)
      .when(checked,el => el.bg(t.selected).text_color(t.accent)).aria_selected(checked)
      .child(categoryIcon(edit ? "folder" : checked ? "circle-check" : "square"))
      .child(v_flex().min_w(0).flex_1().gap(2).child(categoryLine(label))
        .when(!!detail,el => el.child(categoryLine(detail,true).text_color(t.dim))))
      .when(edit,el => el.child(categoryIcon("square-pen").text_color(t.dim)));
  }

  content(t,body) {
    const title = text => div().font_semibold().text_size(16).child(text);
    const list = rows => v_flex().id("category-choices").gap(2).max_h(270).overflow_y_scrollbar().mode("hover").children(rows);
    const actions = () => h_flex().justify_end().items_center().gap(8).flex_wrap();
    const cancel = () => teamButton(t,"category-cancel","Cancel",() => this.close());
    if (!this.draft) {
      const target = spaces().find(w => spaceKey(w) === this.target);
      const assigned = this.items.find(c => c.members.includes(this.target));
      const rows = this.items.map(c => this.choice(t,"category-item-"+c.id,c.name,null,assigned === c,cx => {
        if (this.target) return this.assign(c.id,cx);
        this.begin(c);
        cx.notify();
      },!this.target));
      if (this.target) rows.push(this.choice(t,"category-unset",categoryText("Uncategorized"),null,!assigned,cx => this.assign(null,cx)));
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
    const rows = spaces().map(w => {
      const key = spaceKey(w);
      const detail = [current.get(key),w.machine,w.folder,w.id].filter(Boolean).join(" · ");
      return this.choice(t,"category-space-"+key,w.name,detail,this.selected.has(key),cx => {
        if (this.selected.has(key)) this.selected.delete(key); else this.selected.add(key);
        cx.notify();
      });
    });
    return body.child(title(editing ? "Edit category" : "New category"))
      .child(Input.new(this.name).accessibility_label("Category name").h(36).w_full().px(9).rounded(9)
        .border_1().border_color(t.input).focus(s => s.border_color(t.accent)))
      .child(div().font_medium().child("Choose workspaces"))
      .child(div().text_size(12).text_color(t.muted)
        .child("Each workspace belongs to one category. Selecting it here moves it from its current category."))
      .child(list(rows))
      .child(actions().when(editing,el => el.child(teamButton(t,"category-delete","Delete category",cx => {
        this.deleting = true; this.error = null; this.focus.focus(); cx.notify();
      },"danger")).child(div().flex_1())).child(cancel())
        .child(teamButton(t,"category-save",editing ? "Save" : "Create",cx => this.save(cx),"primary")));
  }

  render(t) {
    return teamDialog(t,"category-dialog",this.focus,() => this.close(),body => this.content(t,body)
      .when(!!this.error,el => el.child(div().text_color(t.blocked).child(this.error))));
  }
}
