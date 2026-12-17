import { focused, spaces, shared } from "herdr";
import { row, column, text, title, label, block, button, choices, fields, values, release, field, pathField } from "./controls.js";

// Immutable local keys keep input and dependency identity when an earlier row is removed.
function member(key, seed = {}) {
  return {
    key, agent: seed.agent ?? (key === 2 ? "claude" : "codex"),
    input: fields({
      id: seed.id ?? (key === 1 ? "dev" : key === 2 ? "review" : "agent" + key),
      role: seed.role, duty: seed.duty, prompt: seed.prompt, cwd: seed.cwd,
      worktree: seed.worktree, cli: seed.cli, args: (seed.args ?? []).join("\n"),
    }, ["prompt","args"]),
  };
}

function task(key, crew) {
  const member = crew.members[0].id;
  return {id:"T" + key, member, reviewer:"", depends:[], input:fields({title:"", timeout:3600}, ["title"])};
}

export function validGraph(tasks) {
  const byId = new Map(tasks.map(t => [t.id, t]));
  const path = new Set(), seen = new Set();
  function visit(id) {
    if (seen.has(id)) return true;
    if (path.has(id) || !byId.has(id)) return false;
    path.add(id);
    if (!byId.get(id).depends.every(visit)) return false;
    path.delete(id);
    seen.add(id);
    return true;
  }
  return tasks.every(t => visit(t.id));
}

export const forms = {
  releaseForm() {
    const f = this.form;
    if (!f) return;
    release(f.input);
    for (const item of f.rows ?? []) release(item.input);
    this.form = null;
  },

  editCrew(crew) {
    const rows = crew ? crew.members.map((m, i) => member(i+1, m)) : [member(1), member(2)];
    if (!crew) {
      rows[0].input.role.ref.set_value(this.t.l("Developer"));
      rows[1].input.role.ref.set_value(this.t.l("Reviewer"));
    }
    this.openForm({type:"crew", id:crew?.id, input:fields({name:crew?.name}), rows, count:rows.length, open:1});
  },

  newMission(crew) {
    const project = focused()?.cwd ?? spaces().find(s => s.active)?.folder ?? "";
    this.openForm({
      type:"mission", crew, rows:[task(1, crew)], count:1, open:"T1",
      input:fields({goal:"",context:"",criteria:"",project,limit:Math.min(2, crew.members.length)}, ["goal","context","criteria"]),
    });
  },

  openForm(form) {
    this.releaseForm();
    this.clear();
    this.form = form;
    this.scroll.scroll_to_item(0);
  },

  remove(item) {
    const f = this.form;
    release(item.input);
    f.rows = f.rows.filter(r => r !== item);
    if (f.type === "mission") for (const r of f.rows) r.depends = r.depends.filter(id => id !== item.id);
    f.open = f.rows[0].id ?? f.rows[0].key;
  },

  saveCrew() {
    const f = this.form;
    const {name} = values(f.input);
    if (!name) return this.fail("Enter a crew name.");
    const ids = new Set(["user","system"]);
    const members = [];
    for (const m of f.rows) {
      const {args, worktree, cli, ...value} = values(m.input);
      if (!/^[\p{L}\p{N}._-]{1,64}$/u.test(value.id) || ids.has(value.id)) {
        f.open = m.key;
        return this.fail("Use a unique member ID (1–64 letters, digits, dots, underscores or hyphens).");
      }
      if (!value.role) { f.open = m.key; return this.fail("Each member needs a role."); }
      ids.add(value.id);
      members.push({...value, agent:m.agent, args:args.split(/\r?\n/).filter(Boolean),
        ...(cli ? {cli} : {}), ...(worktree ? {worktree} : {})});
    }
    this.mutate({op:"save_crew", crew:{...(f.id ? {id:f.id} : {}), name, members}}, () => this.go("crews"));
  },

  createMission(paused = false) {
    const f = this.form;
    const crew = this.data.crews.find(c => c.id === f.crew.id);
    if (JSON.stringify(crew) !== JSON.stringify(f.crew)) return this.fail("The template has changed. Reopen the form before starting.");
    const {goal,context,criteria,project,limit} = values(f.input);
    if (!goal || !criteria || !project) return this.fail("Provide the goal, completion criteria and project path.");
    if (!Number.isInteger(+limit) || +limit < 1 || +limit > 32) return this.fail("Concurrency must be between 1 and 32.");
    if (!validGraph(f.rows)) return this.fail("Check the dependencies. A task cannot depend on itself, directly or indirectly.");
    const tasks = [];
    for (const task of f.rows) {
      const {title,timeout} = values(task.input);
      if (!title || !Number.isInteger(+timeout) || +timeout < 10 || +timeout > 604800) {
        f.open = task.id;
        return this.fail("Every task needs a title and a timeout of 10–604800 seconds.");
      }
      const {id,member,reviewer,depends} = task;
      tasks.push({id,title,member,depends,timeout:+timeout,...(reviewer ? {reviewer} : {})});
    }
    this.mutate({op:"create", paused, crew:crew.id, goal, context, criteria, limit:+limit, tasks, project, layout:shared("layout") ?? "main"},
      result => this.selectMission(result.id));
  },

  templates(t) {
    const {l} = t;
    return column()
      .child(row().justify_between().child(title(t,l("Crew templates")))
        .child(button(t,"new-crew",l("New crew"),() => this.editCrew(), "primary","plus")))
      .child(text(l("Use a crew to start a mission. Running missions keep the original roles and prompts."),t.muted))
      .children(this.data.crews.map(crew => block(t)
        .child(title(t,crew.name))
        .children(crew.members.map(m => row().child(text(m.id,t.foreground)).child(label(t,m.role + " · " + m.agent))))
        .child(row()
          .child(button(t,"create-" + crew.id,l("Start"),() => this.newMission(crew),"primary"))
          .child(button(t,"edit-" + crew.id,l("Edit"),() => this.editCrew(crew),"","square-pen"))
          .child(button(t,"copy-" + crew.id,l("Duplicate"),() => this.mutate({op:"copy_crew",crew:crew.id})))
          .child(button(t,"delete-" + crew.id,l("Delete"),() => this.ask(l("Delete this template? Existing missions keep their snapshots."),
            () => this.mutate({op:"delete_crew",crew:crew.id})), "danger")))))
      .when(!this.data.crews.length, el => el.child(text(l("No template yet."),t.dim)));
  },

  editor(t) {
    const f = this.form;
    const {l} = t;
    const crew = f.type === "crew";
    const name = crew ? l(f.id ? "Edit crew" : "New crew") : l("New mission") + " · " + f.crew.name;
    const save = crew ? () => this.saveCrew() : () => this.createMission();
    return column()
      .child(row().justify_between().child(title(t,name)).child(button(t,"form-back",l("Back"),() => this.back(),"plain","chevron-left")))
      .when(crew, el => el.child(field(t,f.input,"name",l("Crew name"))))
      .when(!crew, el => el
        .child(pathField(this,t,"project",f.input,"project",l("Project folder")))
        .child(field(t,f.input,"goal",l("Goal")))
        .child(field(t,f.input,"context",l("Context")))
        .child(field(t,f.input,"criteria",l("Completion criteria")))
        .child(field(t,f.input,"limit",l("Concurrency"), l("Independent tasks run in parallel, subject to the concurrency limit."))))
      .child(title(t,l(crew ? "Members" : "Tasks")))
      .children(f.rows.map(item => crew ? this.memberForm(t,item) : this.taskForm(t,item)))
      .child(row().justify_between()
        .when(f.rows.length < (crew ? 64 : 256), el => el.child(button(t,"form-add",l(crew ? "Add member" : "Add task"),() => {
          const item = crew ? member(++f.count) : task(++f.count,f.crew);
          f.rows.push(item);
          f.open = item.key ?? item.id;
        },"","plus")))
        .when(!crew, el => el.child(button(t,"form-paused",l("Create paused"),() => this.createMission(true),"",null,l("Link existing terminals before dispatch"))))
        .child(button(t,"form-save",l(crew ? "Save template" : "Start mission"),save,"primary","check")));
  },

  memberForm(t,m) {
    const {l} = t, f = this.form;
    const k = "member-" + m.key;
    const active = m.key === f.open;
    const name = m.input.id.ref.value() || String(m.key);
    const cli = this.preferences[m.agent];
    return block(t).child(row().justify_between()
      .child(button(t,k,name + " · " + m.agent,() => f.open = active ? null : m.key,"plain", active ? "chevron-down" : "chevron-right",
        l(active ? "Hide" : "Edit") + " · " + name))
      .when(f.rows.length > 1, el => el.child(button(t,k+"-remove",l("Remove member"),() => this.remove(m),"icon","x"))))
      .when(active, el => el
        .child(field(t,m.input,"id",l("Member ID")))
        .child(choices(t,k+"-agent",[["claude","Claude Code"],["codex","Codex CLI"]],m.agent,agent => m.agent=agent))
        .child(field(t,m.input,"role",l("Role")))
        .child(row().children(["Coordinator","Developer","Reviewer"].map((name,i) =>
          button(t,k+"-role-"+i,l(name),() => m.input.role.ref.set_value(l(name)),"plain"))))
        .child(field(t,m.input,"duty",l("Duties")))
        .child(field(t,m.input,"prompt",l("Prompt")))
        .child(pathField(this,t,k+"-cwd",m.input,"cwd",l("Working directory"),l("Use mission project")))
        .child(field(t,m.input,"worktree",l("Git worktree (optional)"),l("Absolute path for a separate checkout")))
        .child(pathField(this,t,k+"-cli",m.input,"cli",l("CLI executable"),cli ? l("Use global setting")+" · "+cli : l("Configure the CLI path in Settings or for this member.")))
        .child(field(t,m.input,"args",l("CLI arguments"),l("One argument per line. Never enter credentials."))));
  },

  taskForm(t,task) {
    const f = this.form, k = "task-" + task.id, {l} = t;
    const active = task.id === f.open;
    const options = f.crew.members.map(m => [m.id,m.id + " · " + m.role]);
    const other = f.rows.filter(r => r !== task);
    return block(t).child(row().justify_between()
      .child(button(t,k,task.id + " · " + task.member,() => f.open = active ? null : task.id,"plain", active ? "chevron-down" : "chevron-right",
        l(active ? "Hide" : "Edit") + " · " + task.id))
      .when(f.rows.length > 1, el => el.child(button(t,k+"-remove",l("Remove task"),() => this.remove(task),"icon","x"))))
      .when(!active, el => el.child(text(task.input.title.ref.value(),t.muted).truncate()))
      .when(active, el => el.child(field(t,task.input,"title",l("Task title")))
        .child(label(t,l("Owner"))).child(choices(t,k+"-owner",options,task.member,member => {
          task.member = member;
          if (task.reviewer === member) task.reviewer = "";
        }))
        .when(options.length > 1, el => el.child(label(t,l("Reviewer"))).child(choices(t,k+"-review",
          [["",l("No review")],...options.filter(([id]) => id !== task.member)],task.reviewer,id => task.reviewer=id)))
        .when(other.length, el => el.child(label(t,l("Depends on")))
          .child(row().children(other.map(r => {
            const on = task.depends.includes(r.id);
            return button(t,k+"-dep-"+r.id,r.id,() => {
              task.depends = on ? task.depends.filter(id => id !== r.id) : [...task.depends,r.id];
            },on ? "on" : "",on ? "check" : null, l("Depends on")+" · "+r.id+" "+r.input.title.ref.value().slice(0,70));
          }))))
        .child(field(t,task.input,"timeout",l("Time limit (seconds)"))));
  },
};
