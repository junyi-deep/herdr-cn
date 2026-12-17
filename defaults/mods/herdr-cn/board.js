import { cn, run, panes, props, closeOverlay } from "herdr";
import { row, column, text, title, label, block, line, button, badge, choices, fields, values, field, time } from "./controls.js";

const events = ["dispatch","progress","result","review","approve","changes","question","answer","message","received","processed","event","error"];
const closed = state => ["completed","cancelled","skipped"].includes(state);
const attention = state => ["failed","interrupted"].includes(state);
const identity = (t,id) => ["user","system"].includes(id) ? t.state(id) : id;
const retryWarning = "Inspect the terminal before retrying. An earlier attempt may already have changed files or submitted a commit.";

// References are untrusted reporter text. Show one relative path per line. Only a
// click reaches the host, which verifies containment and applies the file size limit.
function artifactPaths(refs) {
  const paths = refs.split(/\r?\n/).map(line => line.trim().replaceAll("\\","/").replace(/^\.\//,""));
  return [...new Set(paths.filter(path => path.length <= 512 && path.includes(".")
    && path.split("/").every(part => /^[\p{L}\p{N}_-][\p{L}\p{N}_. -]*$/u.test(part) && !/[. ]$/.test(part))))].slice(0,20);
}

export const board = {
  artifacts(t,m,task) {
    const {l} = t;
    const author = m.crew.members.find(member => member.id === task.member);
    const root = author?.worktree || author?.cwd || m.project;
    const paths = root ? artifactPaths(task.artifacts) : [];
    const preview = this.preview;
    return column().child(line(t,l("Artifacts"),task.artifacts))
      .child(row().child(button(t,"copy-artifacts",l("Copy"),cx => this.copy(cx,task.artifacts),"plain"))
        .children(paths.map((path,i) => button(t,"preview-"+i,path,() => {
          this.clear();
          this.preview = null;
          if (preview?.path === path) return;
          try {
            const body = cn({op:"artifact.read",root,path});
            if (typeof body !== "string" || body.includes("\0")) return this.fail("Cannot preview this text file.");
            this.preview = {path,body:body.slice(0,12000),truncated:body.length > 12000};
          } catch (e) { this.error = String(e.message ?? e); }
        },preview?.path === path ? "on" : "","file-text",
        l(preview?.path === path ? "Hide" : "Preview file")+" · "+path))))
      .when(!!preview && paths.includes(preview.path),el => el.child(column().bg(t.background).rounded(6).p(9)
        .child(label(t,preview.path))
        .child(text(preview.body,t.foreground))
        .when(preview.truncated,el => el.child(label(t,l("Preview truncated"))))));
  },

  history(t) {
    const {l} = t;
    return column()
      .child(row().justify_between().child(title(t,l("Mission history")))
        .child(button(t,"new",l("New mission"),() => this.go("crews"),"primary","plus")))
      .children(this.data.missions.map(m => block(t)
        .child(row().child(badge(t,m.state)).child(label(t,time(m.created)))
          .when(m.attention > 0, el => el.child(text(l("Needs attention")+" · "+m.attention,t.blocked))))
        .child(text(m.goal,t.foreground))
        .child(button(t,"mission-"+m.id,l("Tasks")+" · "+m.id.slice(0,8),() => this.selectMission(m.id),
          this.selected === m.id ? "on" : "", "chevron-right"))))
      .when(!this.data.missions.length, el => el.child(text(l("Select a mission or start a new one."), t.muted)));
  },

  summary(t,m) {
    const {l} = t;
    const items = this.data.tasks, done = items.filter(task => ["completed","skipped"].includes(task.state)).length;
    const paused = m.state === "paused";
    return block(t).pt(0)
      .child(row().child(badge(t,m.state)).child(label(t,m.crew.name)).child(label(t,done+" / "+items.length)))
      .child(title(t,m.goal))
      .child(row()
        .when(!closed(m.state), el => el
          .child(button(t,"pause",l(paused ? "Continue" : "Pause"),() => this.mutate({op:paused ? "resume" : "pause",mission:m.id})))
          .child(button(t,"cancel",l("Cancel"),() => this.ask(l("Stop scheduling this mission? Check any work still running in its terminals."),
            () => this.mutate({op:"cancel",mission:m.id})),"danger")))
        .child(button(t,"summary",l(this.details ? "Hide" : "Details"),() => this.details=!this.details,"plain",this.details ? "chevron-down":"chevron-right")))
      .when(this.details, el => el
        .child(line(t,l("Project"),m.project))
        .when(m.context, el => el.child(line(t,l("Context"),m.context)))
        .child(line(t,l("Completion criteria"),m.criteria))
        .child(label(t,l("Concurrency")+" · "+m.limit+"   "+m.layout))
        .child(label(t,m.id)));
  },

  tasks(t,m) {
    const {l} = t;
    const {tasks,questions,unresolved} = this.data;
    const selected = this.taskId && tasks.find(task => task.id === this.taskId);
    return column()
      .when(!selected, el => el.child(this.summary(t,m))
        .when(questions.length, el => el.child(title(t,l("Pending questions")))
          .children(questions.map(q => this.messageRow(t,q))))
        .when(unresolved.length, el => el.child(title(t,l("Delivery issues")))
          .children(unresolved.map(q => this.messageRow(t,q)))))
      .when(selected, el => el.child(button(t,"all-tasks",l("All tasks"),() => this.go("tasks"),"plain","chevron-left")))
      .children((selected ? [selected] : tasks).map(task => this.taskRow(t,m,task,!!selected)));
  },

  taskRow(t,m,task,expanded) {
    const {l} = t, {id,state,terminal} = task;
    const act = (op,extra={}) => this.mutate({op,mission:m.id,task:id,...extra});
    const active = task.active || task.member;
    const editable = !closed(m.state) && !closed(state);
    return block(t)
      .child(row().child(text(id,t.accent).font_semibold()).child(badge(t,state)).child(label(t,active))
        .when(task.stage === "review", el => el.child(label(t,l("Review"))))
        .when(!expanded && ["question","permission","blocked"].includes(task.status),
          el => el.child(badge(t,task.status === "question" ? "waiting_input" : task.status))))
      .child(title(t,task.title))
      .when(task.depends?.length, el => el.child(label(t,l("Depends on")+" · "+task.depends.join(", "))))
      .when(task.reason, el => el.child(text(task.reason,t.blocked)))
      .child(row()
        .when(!expanded, el => el.child(button(t,"detail-"+id,l("Details"),() => this.showTask(id),"","chevron-right")))
        .when(terminal, el => el.child(this.terminalButton(t,task,"task")))
        .child(button(t,"history-"+id,l("Task history"),() => this.showFeed(id),"plain","clock")))
      .when(expanded, el => el
        .child(label(t,l("Owner")+" · "+task.member+"   "+l("Attempt")+" · "+task.attempt))
        .when(task.reviewer, el => el.child(label(t,l("Reviewer")+" · "+task.reviewer)))
        .when(task.status, el => el.child(badge(t,task.status === "question" ? "waiting_input" : task.status)))
        .when(task.session, el => el.child(line(t,l("Session"),task.session)))
        .when(task.result, el => el.child(line(t,l("Result"),task.result)))
        .when(task.verification, el => el.child(line(t,l("Verification"),task.verification)))
        .when(task.artifacts, el => el.child(this.artifacts(t,m,task)))
        .when(!closed(m.state), el => el.child(row()
          .child(button(t,"message",l("New message"),() => this.compose(task),"","square-pen"))
          .when(editable, el => el
            .when(attention(state) || state === "queued", el => el.child(button(t,"bind",l("Link terminal"),() => this.openForm({type:"bind",task,input:fields({session:""})}))))
            .child(button(t,"skip",l("Skip"),() => this.ask(l("Skip the task and unblock its dependents?"),() => act("skip")),"danger"))))))
      .when(!closed(m.state) && attention(state), el => el.child(row()
        .child(button(t,"retry-"+id,l("Retry"),() => this.ask(l(retryWarning),() => act("retry"))))
        .child(button(t,"reconnect-"+id,l("Reconnect"),() => act("reconnect")))))
      .when(editable && (expanded || attention(state)), el => el.child(label(t,l("Change owner")))
        .child(row().children(m.crew.members.filter(p => p.id !== active && p.id !== (task.stage === "review" ? task.member : task.reviewer)).map(p =>
          button(t,"assign-"+id+"-"+p.id,p.id,() => this.ask(l("Reassign")+" · "+id+" → "+p.id+"\n"+l(retryWarning),() => act("reassign",{member:p.id})),
            "","chevron-right",l("Reassign")+" · "+p.id)))));
  },

  terminalButton(t,task,prefix) {
    const terminal = task.terminal;
    return button(t,prefix+"-terminal-"+task.id,terminal,() => {
      if (props()?.overlay) closeOverlay(props().overlay);
      if (panes().some(p => p.terminal === terminal)) run("pane.focus",{terminal});
      else run("terminal.peek",{terminal});
    },"","terminal",t.l("Open terminal")+" · "+terminal);
  },

  team(t,m) {
    const {l} = t;
    return column().child(title(t,m.crew.name)).child(label(t,m.project))
      .children(m.crew.members.map(person => {
        const tasks = this.data.tasks.filter(task => (task.active || task.member) === person.id);
        return block(t)
          .child(row().child(title(t,person.id)).child(label(t,person.role + " · " + person.agent)))
          .when(person.duty, el => el.child(text(person.duty,t.foreground)))
          .child(label(t,person.worktree || person.cwd || m.project))
          .when(!tasks.length, el => el.child(text(l("No active tasks"),t.dim)))
          .children(tasks.map(task => row()
            .child(button(t,"team-task-"+task.id,task.id,() => this.showTask(task.id),"plain","chevron-right",l("Open task")+" · "+task.title))
            .child(badge(t,task.state))
            .when(task.status, el => el.child(badge(t,task.status === "question" ? "waiting_input" : task.status)))
            .when(task.terminal, el => el.child(this.terminalButton(t,task,"team")))));
      }));
  },

  compose(task,message) {
    this.openForm({type:"message",task, message, recipient:message?.sender || task.active || task.member, input:fields({body:""},["body"])});
  },

  send() {
    const f = this.form;
    const {body} = values(f.input);
    if (!body) return this.fail("Enter a message.");
    const request = f.message ? {op:"answer",message:f.message.id,body} :
      {op:"send",mission:this.selected,task:f.task.id,recipient:f.recipient,body};
    this.mutate(request,() => this.showFeed(f.task.id));
  },

  messageForm(t) {
    const {l} = t, f = this.form;
    return column()
      .child(row().justify_between().child(title(t,l(f.message ? "Reply" : "New message")))
        .child(button(t,"msg-close",l("Back"),() => this.back(),"plain","chevron-left")))
      .child(text(f.task.id+" · "+f.task.title,t.foreground))
      .when(f.message, el => el.child(line(t,f.message.sender,f.message.body)))
      .when(!f.message, el => el.child(label(t,l("Recipient"))).child(choices(t,"recipient",
        [["*",l("Everyone")], ...this.data.mission.crew.members.map(m => [m.id,m.id])],f.recipient,id => f.recipient=id)))
      .child(field(t,f.input,"body",l(f.message ? "Write a reply":"Message")))
      .child(button(t,"msg-send",l("Send"),() => this.send(),"primary"));
  },

  bindForm(t) {
    const {l} = t, f = this.form;
    const local = panes().filter(p => p.terminal && !p.terminal.includes("/"));
    return column()
      .child(row().justify_between().child(title(t,l("Link terminal")+" · "+f.task.id))
        .child(button(t,"bind-back",l("Back"),() => this.back(),"plain","chevron-left")))
      .child(text(l("Select an existing agent. Verify the session and its current work before linking."),t.muted))
      .child(field(t,f.input,"session",l("Session ID (optional)")))
      .when(!local.length, el => el.child(text(l("No local terminals."),t.muted)))
      .children(local.map(p => block(t).child(label(t,p.cwd))
        .child(button(t,"link-"+p.terminal,p.terminal+" · "+(p.name || p.title || p.program?.name || ""),() =>
          this.ask(l("Link this task to the selected terminal? It will be queued again.")+" "+p.terminal, () => {
            const {session} = values(f.input);
            this.mutate({op:"bind",mission:this.selected,task:f.task.id,terminal:p.terminal,session},() => this.showTask(f.task.id));
          }),"","terminal"))));
  },

  messageRow(t,msg) {
    const {l} = t;
    const task = this.data.tasks.find(task => task.id === msg.task);
    const k = "msg-"+msg.id;
    const actors = [identity(t,msg.sender),identity(t,msg.recipient)].filter(Boolean).join(" → ");
    const expanded = this.expanded === msg.id;
    const retry = ["failed","uncertain"].includes(msg.state);
    return block(t)
      .child(row().child(label(t,time(msg.created))).child(text(t.state(msg.kind), t.foreground,12)).child(badge(t,msg.state)))
      .child(label(t,actors))
      .child(text(expanded ? msg.body : msg.body.slice(0,400) + (msg.body.length > 400 ? "…" : ""),t.foreground))
      .when(msg.error, el => el.child(text(msg.error,t.blocked)))
      .when(expanded, el => el
        .child(label(t,msg.id))
        .when(msg.reply_to, el => el.child(label(t,l("Related message")+" · "+msg.reply_to)))
        .child(label(t,l("Attempt")+" · "+msg.attempt)))
      .child(row()
        .when(task && msg.state === "open", el => el.child(button(t,k+"-reply",l("Reply"),() => this.compose(task,msg),"primary","square-pen")))
        .when(retry, el => el.child(button(t,k+"-retry",l("Retry delivery"),() => this.ask(l("A message may already have reached the agent. Verify before resending."),
          () => this.mutate({op:"retry_message",message:msg.id})),"danger")))
        .when(retry, el => el.child(button(t,k+"-dismiss",l("Resolve without resending"),() =>
          this.ask(l("End delivery without resending? The agent may still be working."),() => this.mutate({op:"dismiss_message",message:msg.id})))))
        .when(task, el => el.child(button(t,k+"-task",task.id,() => this.showTask(task.id),"","chevron-right",l("Open task")+" · "+task.title)))
        .when(msg.terminal || task?.terminal, el => el.child(this.terminalButton(t,{id:msg.task,terminal:msg.terminal || task?.terminal},k)))
        .child(button(t,k+"-more",l(expanded ? "Hide" : "Details"),() => this.expanded=expanded ? null : msg.id,"plain"))
        .when(expanded, el => el.child(button(t,k+"-copy",l("Copy"),cx => this.copy(cx,msg.body),"plain"))));
  },

  feed(t,m) {
    const {l} = t;
    const k = this.query;
    const task = this.data.tasks.find(task => task.id === k.task);
    return column()
      .child(row().child(button(t,"filter",l("Filter"),() => this.filter=!this.filter,this.filter?"on":"","layers"))
        .child(label(t,(k.task || l("All tasks"))+" · "+(t.state(k.kind) || l("All events"))))
        .when(task && !closed(m.state), el => el.child(button(t,"compose",l("New message"),() => this.compose(task),"","square-pen"))))
      .when(this.filter, el => el
        .child(choices(t,"feed-task",[["",l("All tasks")],...this.data.tasks.map(r=>[r.id,r.id])],k.task,id => this.filterBy({task:id})))
        .child(choices(t,"feed-kind",[["",l("All events")],...events.map(e=>[e,t.state(e)])],k.kind,kind => this.filterBy({kind}))))
      .child(row()
        .when(k.page > 0, el => el.child(button(t,"newer",l("Later"),() => this.filterBy({page:k.page-1}),"","chevron-left")))
        .child(label(t,String(k.page+1)))
        .when(this.data.more, el => el.child(button(t,"older",l("Earlier"),() => this.filterBy({page:k.page+1}),"","chevron-right"))))
      .when(!this.data.feed.length, el => el.child(text(l("No events match."),t.dim)))
      .children(this.data.feed.map(msg => this.messageRow(t,msg)));
  },
};
