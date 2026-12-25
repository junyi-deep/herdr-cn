// Work only with argv, never a shell. A role may already have unrelated CLI
// options. Keep those tokens in place and out of the display and tooltips.
const specs = {
  claude: {values:["--settings","--model","--effort","--agent"], switches:["--verbose"],
    protected:["--name","-n","--permission-mode","--agents","--append-system-prompt","--system-prompt"]},
  codex: {values:["--profile","--model"], switches:["--no-daemon","--no-alt-screen","--search"],
    protected:["--config","-c","--sandbox","-s","--ask-for-approval","-a","--add-dir","--enable","--disable"]},
};
const canonical = (agent,key) => agent==="codex" && key==="-p" ? "--profile"
  : agent==="codex" && key==="-m" ? "--model" : key;
export const same = (a,b) => JSON.stringify(a)===JSON.stringify(b);

function split(text) {
  const result=[];
  let quote="", token="", started=false;
  for (const ch of text) {
    if (quote) {
      if (ch===quote) quote="";
      else token+=ch;
    } else if (ch==='"' || ch==="'") {quote=ch;started=true;}
    else if (/\s/.test(ch)) {
      if (token || started) result.push(token);
      token="";started=false;
    } else token+=ch;
  }
  if (quote) throw Error("quote");
  if (token || started) result.push(token);
  return result;
}

function validValue(key,value) {
  if (!value?.trim() || value.length>4096 || /^(-|sk-)/.test(value) ||
    /[\u0000-\u001f\u007f-\u009f]/.test(value) || value.includes("://")) return false;
  if (key==="--settings") return /\.json$/i.test(value) && !/^(?:\{|\[|~(?![\\/])|\/\/|\\\\)/.test(value);
  if (key==="--profile" && (/[\/:]/.test(value) || value==="." || value==="..")) return false;
  return /^[\p{L}\p{N}._:/+@\[\]-]+$/u.test(value);
}

function read(agent,args,strict) {
  const {values,switches,protected:locked}=specs[agent];
  const options=[], seen=new Set();
  for (let i=0;i<args.length;) {
    const start=i, token=args[i++], eq=token.indexOf("=");
    const key=canonical(agent,eq<0?token:token.slice(0,eq));
    const takesValue=values.includes(key);
    if (!takesValue && !switches.includes(key)) {
      if (strict) throw Error("flag");
      if (eq<0 && locked.includes(key)) i++;
      options.push({tokens:args.slice(start,i)});
      continue;
    }
    const value=takesValue ? (eq<0 ? args[i++] : token.slice(eq+1)) : "";
    const tokens=args.slice(start,i);
    // Legacy inline JSON may contain credentials. It must not be displayed
    // or replaced by applying a settings file to all roles.
    const hidden=takesValue ? !validValue(key,value) : eq>=0;
    if (strict && (hidden || seen.has(key))) throw Error("value");
    seen.add(key);
    options.push(hidden ? {tokens,locked:key} : {tokens,key,value});
  }
  return options;
}

export function parseLaunch(agent,text) {
  const tokens=split(text);
  if (tokens[0]===agent) tokens.shift();
  if (text.trim() && !tokens.length) throw Error("value");
  return read(agent,tokens,true);
}

export function launchOptions(member) {
  return read(member.agent,member.args || [],false);
}

function quoted(value) {
  if (!/[\s"']/.test(value)) return value;
  return '"'+value.split('"').join('"\'"\'"')+'"';
}

export function launchText(options) {
  return options.filter(item=>item.key).map(item=>item.key+(item.value?" "+quoted(item.value):"")).join(" ");
}

// A bulk change is a patch, a per-role change replaces only the editable
// subset. Preserve the exact encoding of unchanged flags (including aliases).
export function mergeLaunch(member,patch,bulk) {
  const after=new Map(patch.map(item=>[item.key,item]));
  const args=[];
  for (const old of launchOptions(member)) {
    if (old.locked && after.has(old.locked)) throw Error("locked");
    const update=after.get(old.key);
    if (update) {
      args.push(...(old.value===update.value?old.tokens:update.tokens));
      after.delete(old.key);
    } else if (!old.key || (bulk && !patch.some(item=>item.key===old.key))) {
      args.push(...old.tokens);
    }
  }
  for (const item of after.values()) args.push(...item.tokens);
  return {...member,args};
}

// The legacy advanced editor stores one literal argument per line. Also
// accept a pasted line of supported options without splitting path-only rows.
export function formArgs(agent,raw,existing) {
  if (existing?.agent===agent && existing.args?.join("\n")===raw) return existing.args;
  const options=specs[agent];
  const lines=raw.split(/\r?\n/).filter(Boolean);
  if (!options) return lines;
  return lines.flatMap(line=>{
    const [flag]=line.trim().split(/[\s=]/);
    const first=canonical(agent,flag);
    if (!(first===agent || options.values.includes(first) || options.switches.includes(first))) return [line];
    // Keep a literal --settings=path with spaces as one argument. Split
    // quoted forms and multi-option lines as in the team editor.
    const rest=line.trim().slice(flag.length);
    if (!rest || (rest.startsWith("=") && !/^=["']|\s+-/.test(rest))) return [line];
    return parseLaunch(agent,line).flatMap(item=>item.tokens);
  });
}
