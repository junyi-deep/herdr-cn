// Only exact, user-entered commands using separate @address tokens can be
// reviewed for native delivery. Do not reinterpret chat, filenames or replies.
import { cn, pickFiles } from "herdr";
import { h_flex } from "gpui-base";
import { column, label, button, text } from "./controls.js";
import { addresses } from "./mentions.js";

const commands=["/compact","/status"];
const content=body=>body.trim().split(/\s+/u).filter(w=>!/^[@＠][\p{L}\p{N}._-]+$/u.test(w)).join(" ");
const active=v=>v.view?.active && !v.view.terminal && v.view.id===v.data.team?.id && !v.form && !v.showPeople;
const ids=v=>({ ...v.scope,id:v.data.team?.id });
const handleList=to=>to.map(id=>"@"+id).join("  ");
const line=()=>h_flex().w_full().items_center().min_w(0).gap(6);
const full=v=>v.files.length>=8;
const limit=t=>t.en?"Up to 8 attachments":"最多添加 8 个附件";

export function initComposer(v,ref) {
  v.files=[];
  ref.on("paste_other",(_e,cx)=>{
    if (!active(v)) return;
    try {
      if (full(v)) throw Error(limit(v.t));
      const {path}=cn({op:"team_paste_image",...ids(v)});
      if (path) v.files.push({path,pasted:true});
      v.composeError=""; v.composerReview=null;
    } catch(e) { v.error=String(e.message ?? e); }
    cx.notify();
  });
}

function remove(v,file) {
  if (!v.files.includes(file)) return;
  if (file.pasted) {
    try { cn({op:"team_discard_image",...ids(v),path:file.path}); }
    catch(e) { v.error=String(e.message ?? e); return; }
  }
  v.files=v.files.filter(f=>f!==file);
  v.composerReview=null; v.composeError="";
}

function choose(v,cx) {
  if (!active(v) || v.pickingFiles) return;
  const origin=JSON.stringify(ids(v));
  v.pickingFiles=true;
  cx.spawn(async cx=>{
    try {
      const paths=await pickFiles({multiple:true,prompt:v.t.en?"Attach files":"选择附件"});
      if (!paths?.length || !active(v) || origin!==JSON.stringify(ids(v))) return;
      const files=[...new Set(paths)].filter(p=>!v.files.some(f=>f.path===p));
      if (v.files.length+files.length>8) throw Error(limit(v.t));
      v.files.push(...files.map(path=>({path})));
      v.composerReview=null; v.composeError=""; v.chat.body.ref.focus();
    } catch(e) {v.error=String(e.message ?? e);}
    finally {v.pickingFiles=false;cx.notify();}
  });
}

export function special(v,body) {
  return !!v.files.length || commands.includes(content(body));
}

function request(v) {
  const team=v.data.team, t=v.t, body=v.chat.body.ref.value().trim();
  const {selected,invalid,tokens}=addresses(body,team.crew.members);
  const recipients=[...selected];
  if (!active(v) || invalid || !recipients.length) {
    v.composeError=t.en?"Choose specific roles":"请明确选择角色";
    return;
  }
  const command=content(body), native=commands.includes(command);
  // A file path or email in the visible message must not silently add a role.
  if (tokens.some(m=>(m.index>0 && !/\s/u.test(body[m.index-1])) ||
      /\S/u.test(body[m.index+m[0].length] || ""))) {
    v.error=t.en?"Separate each @role with spaces.":"请用空格分隔每个 @角色，避免误选收件人。"; return;
  }
  if (native && v.files.length) {
    v.error=t.en?"Send commands separately from files.":"请将命令和附件分开发送。"; return;
  }
  if (!native && !v.files.length) return;
  const reviewed_routes=[];
  for (const member of recipients) {
    const r=v.role(member), person=team.crew.members.find(p=>p.id===member);
    if (!r.owner || !r.terminal || r.closed || !["claude","codex"].includes(person?.agent) ||
        (native && !["idle","done"].includes(r.status))) {
      v.error="@"+member+(t.en?" · Wait for an available role.":" · 请等待角色连接并空闲。"); return;
    }
    reviewed_routes.push({member,owner:r.owner,terminal:r.terminal});
  }
  return {op:"team_chat",...ids(v),expected_crew:team.crew,recipients,reviewed_routes,confirmed:true,
    ...(native?{native_command:command}:{body,attachments:v.files.map(f=>f.path)})};
}

export function review(v) {
  v.error=v.composeError=""; v.commandList=false;
  const req=request(v);
  v.composerReview=req && {intent:JSON.stringify(req),req};
}

function confirm(v,reviewed) {
  if (!reviewed || v.composerReview!==reviewed) return;
  const req=request(v);
  v.composerReview=null;
  if (!req || reviewed.intent!==JSON.stringify(req)) {
    v.error=v.t.en?"Draft or role changed. Review again.":"草稿或角色会话已变更，请重新核对。"; return;
  }
  v.mutate(req,()=>{
    v.files=[]; v.requireRecipient=false; v.chat.body.ref.set_value("");
    v.sent=true; v.offset=0; v.chat.body.ref.focus();
  });
}

function insert(v,command) {
  const ref=v.chat.body.ref, body=ref.value(), t=v.t;
  const prior=content(body);
  if (v.files.length || (prior && !commands.includes(prior)) || addresses(body,v.data.team.crew.members).invalid) {
    v.error=t.en?"Send or clear the draft first.":"请先发送或清空当前草稿。";return;
  }
  const to=[...addresses(body,v.data.team.crew.members).selected];
  const next=(to.length?handleList(to)+" ":"")+command;
  v.commandList=false; v.requireRecipient=true; ref.set_value(next);
  ref.set_selected_range({start:next.length,end:next.length});ref.focus();
  if (!to.length) {v.menu="recipients"; v.recipientScroll.scroll_to_item(0);}
}

export function tools(v,t,el) {
  const attach=t.en?"Attach local files · Paste a screenshot into the message":"添加本机文件 · 可在输入框粘贴截图";
  const title=t.en?"CLI commands":"公共命令";
  return el.child(button(t,"attach",attach,cx=>choose(v,cx),"icon","file-text").flex_none())
    .child(button(t,"commands",title,()=>{v.commandList=!v.commandList;v.composerReview=null;v.menu=null;},
      "icon","terminal",title+" · /compact · /status").flex_none());
}

export function extras(v,t,el) {
  const reviewed=v.composerReview, req=reviewed?.req;
  if (v.commandList) el.child((v.chatWidth<300?column().gap(4):line()).children(commands.map((cmd,i)=>button(t,"insert-"+cmd.slice(1),
    cmd+" · "+(t.en?["Compact context","Show status"]:["压缩上下文","查看状态"])[i],
    ()=>insert(v,cmd),"","terminal").when(!(v.chatWidth<300),b=>b.flex_1()))));
  if (v.files.length) el.child(column().id("cn-attachments").max_h(86).overflow_y_scrollbar().gap(3)
    .children(v.files.map((f,i)=>{
      const removeTip=(t.en?"Remove attachment":"移除附件")+" · "+f.path;
      return line().flex_none()
        .child(label(t,f.path.split(/[\\/]/).pop()).flex_1().truncate().tooltip(f.path))
        .child(button(t,"detach-"+i,removeTip,()=>remove(v,f),"icon","x").size(24).px(3).flex_none());
    })));
  if (req) {
    const action=req.native_command || (t.en?"Send local paths":"发送本机路径");
    const to=handleList(req.recipients);
    const tip=action+" → "+to;
    el.child(column().gap(5).p(8).rounded(8).bg(t.hover)
      .child(column().id("cn-review-recipients").max_h(64).overflow_y_scrollbar()
        .child(text(tip,t.foreground,13).flex_none().max_w_full().whitespace_normal().tooltip(tip)))
      .child(label(t,req.native_command
        ? (t.en?"Runs in each selected CLI. Open its terminal to see results.":"命令在各角色的 CLI 内执行，结果请到对应终端查看。")
        : (t.en?"Paths will appear in team history. Pasted images stay on this device.":"路径会写入小队历史，已发送的截图保留在本机。")).max_w_full().whitespace_normal())
      .child(line().flex_wrap().justify_end()
        .child(button(t,"cancel-send",t.en?"Cancel":"取消",()=>v.composerReview=null,"plain","x"))
        .child(button(t,"confirm-send",t.en?"Confirm":"确认发送",()=>confirm(v,reviewed),"primary","check",tip))));
  }
  return el;
}
