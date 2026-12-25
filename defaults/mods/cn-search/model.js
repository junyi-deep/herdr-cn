// Build transient targets from the window's read-only projections. Titles are
// for display/search only. No terminal output, prompts or history are read.
const id = (...parts) => JSON.stringify(parts);
const clean = s => typeof s==="string" ? s.replace(/[\u0000-\u001f\u007f-\u009f]/g," ").trim() : "";
const parts = (...values) => [...new Set(values.map(clean).filter(Boolean))].join(" · ");
const suffix = value => String(value).slice(-6);
const lower = value => value.toLowerCase().replace(/\s+/g," ").trim();
const agentName = key => ({claude:"Claude Code",codex:"Codex"})[key] || clean(key);
const kinds = {space:"工作区 workspace space",team:"小队 team",role:"角色 成员 role",session:"会话 终端 session terminal"};

export function build({spaces=[],panes=[],teams=[],views=[],terminals=[],history={},en=false}) {
  const result = [], used = new Set(), byTab = new Map(), teamTabs = new Set();
  const live = new Map(terminals.filter(t=>t.state==="live").map(t=>[t.address,t]));
  const work = new Map(spaces.filter(w=>!w.machine).map(w=>[w.id,w]));
  const shellName = en ? "Shell" : "命令行";
  const attached = new Set(panes.map(p=>p.terminal).filter(Boolean));
  const roots = new Map();
  const teamViews = new Map(), bySpace = new Map(), claimed = new Set();
  for (const p of panes) {
    if (!byTab.has(p.tab)) byTab.set(p.tab,[]);
    byTab.get(p.tab).push(p);
  }
  for (const v of views) {
    if (v.page!=="team") continue;
    teamTabs.add(id(v.space,v.tab,v.pane));
    teamViews.set(id(v.space,v.id,v.project),v);
  }
  for (const team of teams) {
    const workspace=work.get(team.space);
    if (!workspace || !team.id || !team.project) continue;
    // The host keeps the previous projects of this exact workspace. A
    // terminal's cwd or another workspace with the same name is not proof.
    const previous=history[workspace.id];
    if (workspace.folder && workspace.folder!==team.project &&
        !(Array.isArray(previous) && previous.includes(team.project))) continue;
    if (!bySpace.has(team.space)) bySpace.set(team.space,[]);
    bySpace.get(team.space).push(team);
    for (const r of team.roles || []) {
      if (r.terminal && r.verified_terminal) {
        claimed.add(id(team.space,r.terminal));
        attached.add(r.terminal);
      }
    }
  }
  for (const view of teamViews.values()) {
    for (const slot of Object.values(view.shells||{})) if (slot?.terminal) attached.add(slot.terminal);
  }
  // Subagents without a model pane can only be previewed. Resolve a real,
  // live parent. Missing or circular parents never become guessed targets.
  for (const rec of live.values()) {
    if (!rec.parent || attached.has(rec.address)) continue;
    const chain=[rec.address];
    let current=rec;
    while (current?.parent && !chain.includes(current.parent) && chain.length<32) {
      current=live.get(current.parent);
      if (!current) break;
      chain.push(current.address);
      if (!attached.has(current.address)) continue;
      if (!roots.has(current.address)) roots.set(current.address,[]);
      roots.get(current.address).push({rec,chain});
      break;
    }
  }
  for (const w of spaces) {
    const name = clean(w.name) || w.id;
    const location = parts(w.machine,w.folder);
    const add = (kind,identity,title,detail,aliases,command,args,tag="") => {
      const key = id(kind,w.machine ?? null,w.id,...identity);
      if (used.has(key)) return;
      used.add(key);
      result.push({kind,key,title,detail,tag,command,args,current:!!w.active,
        match:lower(parts(kinds[kind],name,location,detail,tag,...aliases)),label:lower(title)});
    };
    const children=(addr,parent,identity)=>{
      for (const {rec,chain} of roots.get(addr)||[]) {
        const title=clean(rec.name)||clean(rec.title)||clean(rec.template)||clean(rec.program?.name)||rec.address;
        add("session",["child",...identity,chain],title,parts(name,parent,rec.address,location),
          [rec.title,rec.program?.name,"子智能体 subagent"],"terminal.peek",{terminal:rec.address},en?"Preview":"预览");
      }
    };
    add("space",[],name,location||(en?"Local":"本机"),[w.branch],"space.select",{id:w.id},w.active?(en?"Current":"当前"):"");
    if (!w.machine) for (const team of bySpace.get(w.id) || []) {
      const group = clean(team.name)||(en?"Untitled team":"未命名小队");
      const view = teamViews.get(id(w.id,team.id,team.project));
      const scope = [team.id,team.project];
      const open = target => ({name:team.name,space:w.id,mod:"herdr-team",
        props:{page:"team",space:w.id,project:team.project,team:team.id,team_target:target}});
      const count = team.roles?.length||0;
      const replacements = view?.shells ? new Map() : null;
      add("team",scope,group,parts(name,team.project),[],"tab.new",open("feed"),
        count+(en?(count===1?" role":" roles"):" 人"));
      for (const r of team.roles || []) {
        if (!r.member) continue;
        if (replacements && r.owner && !r.closed && (r.status === "exited" || r.status === "offline"))
          replacements.set(r.member,r.owner);
        const online = !!(r.verified_terminal && r.terminal && live.has(r.terminal) && r.owner && !r.closed &&
          !["closed","offline","failed","exited"].includes(r.status));
        const rec = online ? live.get(r.terminal) : undefined;
        const target = online ? {member:r.member,owner:r.owner,terminal:r.terminal} : "feed";
        const who = clean(r.display_name) || clean(r.member);
        const caption = parts(rec?.name,rec?.title);
        if (online) children(r.terminal,parts(group,who),[...scope,r.member,r.owner]);
        const tag = online ? agentName(r.agent)||(en?"Online":"在线") : (en?"Team feed":"打开小队动态");
        add("role",[...scope,r.member,r.owner,r.terminal,online],who,
          parts(name,group,caption,team.project),[r.member,"@"+r.member,r.role,r.agent,agentName(r.agent),
            online ? "会话 session" : "无可用终端",caption],"tab.new",open(target),tag);
      }
      // A replacement shell is distinct from the stopped role's own session.
      for (const [member,shell] of Object.entries(view?.shells||{})) {
        if (!shell?.owner || !shell.terminal || !live.has(shell.terminal)) continue;
        const extra = /^@shell-[a-f0-9]{32}$/i.test(member);
        if (extra ? shell.owner!==member : replacements.get(member)!==shell.owner) continue;
        const term = live.get(shell.terminal);
        const caption = clean(term.name)||clean(term.title)||clean(term.program?.name)||shellName;
        const target = {member,owner:shell.owner,terminal:shell.terminal};
        claimed.add(id(w.id,shell.terminal));
        children(shell.terminal,group,[...scope,member,shell.owner]);
        add("session",[...scope,member,shell.owner,shell.terminal],caption,
          parts(name,group,extra?(en?"Extra terminal":"额外终端"):parts(member,shellName),shell.terminal,team.project),
          [term.title,term.program?.name],"tab.new",open(target),shellName);
      }
    }
    for (const tab of w.tabs || []) {
      for (const p of byTab.get(tab.id)||[]) {
        if (!p.pane || teamTabs.has(id(w.id,tab.id,p.pane))) continue;
        if (!p.terminal || claimed.has(id(w.id,p.terminal))) continue;
        const rec = live.get(p.terminal);
        const tabTitle = tab.named || !/^\d+$/.test(tab.name) ? clean(tab.name) : "";
        const program = clean(p.program?.name) || clean(rec?.program?.name);
        const caption = p.program?.shell || /^(?:zsh|fish|bash|sh|pwsh|cmd|powershell)(?:\.exe)?$/i.test(program)
          ? "" : clean(p.title)||clean(rec?.title);
        const title = clean(p.name)||tabTitle||clean(rec?.name)||caption||program||shellName;
        const detail = parts(name,tabTitle!==title?tabTitle:"",caption!==title?caption:"",p.terminal,location);
        children(p.terminal,title,[tab.id,p.pane]);
        add("session",[tab.id,p.pane,p.terminal],title,detail,[tab.name,p.title,p.cwd,rec?.title,rec?.name,p.app,program],
          "pane.focus",{pane:p.pane},program);
      }
    }
  }
  // Store only the first row until an actual collision, not an array for
  // every distinct caption. The marker never participates in route identity.
  const seen = new Map();
  const mark = (row,n) => {
    const a=row.args;
    const key=a.id || a.props?.team || a.pane || a.terminal;
    const marker=parts("#"+n,suffix(key),a.props?.team_target?.member);
    row.detail += " · "+marker;
    row.match += " "+lower(marker);
  };
  for (const row of result) {
    const k = id(row.kind,row.title,row.detail);
    const prior = seen.get(k);
    if (!prior) { seen.set(k,row); continue; }
    const n = typeof prior === "number" ? prior+1 : 2;
    if (n === 2) mark(prior,1);
    mark(row,n);
    seen.set(k,n);
  }
  return result;
}

export function search(rows,query) {
  const text = lower(query);
  if (!text) return rows.slice().sort((a,b)=>Number(b.current)-Number(a.current));
  const tokens = text.split(" ");
  const ranks = [];
  for (const row of rows) {
    let score = row.current ? 1 : 0;
    for (const token of tokens) {
      const i = row.label.indexOf(token);
      if (i===-1 && !row.match.includes(token)) {score=-1;break;}
      score += i===-1 ? 1 : row.label===token ? 60 : i===0 ? 35 : 20;
    }
    if (score>=0) ranks.push({row,score:score+(row.label===text?100:0)});
  }
  return ranks.sort((a,b)=>b.score-a.score).map(r=>r.row);
}
