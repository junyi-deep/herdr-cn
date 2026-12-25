// The two isolated mod roots cannot import each other. Keep this renderer
// identical in herdr-team and sheet-side (checked in cn-ui.test.ts).
import { div, image } from "gpui-kit";
import { h_flex } from "gpui-base";

export const portraits = new Map([
  ["fox",     ["开发狐","Developer fox"]],
  ["cat",     ["前端猫","Frontend cat"]],
  ["penguin", ["后端企鹅","Backend penguin"]],
  ["owl",     ["审阅猫头鹰","Review owl"]],
  ["dog",     ["测试犬","Testing dog"]],
  ["raccoon", ["安全浣熊","Security raccoon"]],
  ["lion",    ["领队狮","Team lead lion"]],
  ["tiger",   ["产品虎","Product tiger"]],
  ["rabbit",  ["设计兔","Designer rabbit"]],
  ["panda",   ["文档熊猫","Writer panda"]],
  ["koala",   ["分析考拉","Analyst koala"]],
  ["frog",    ["助理蛙","Assistant frog"]],
]);
const specialties = [
  [/审阅|审查|评审|复核|review/i,"owl"],
  [/测试|质保|验收|test|\bqa\b/i,"dog"],
  [/安全|审计|security|audit/i,"raccoon"],
  [/协调|领队|组长|架构|coordinat|lead|architect/i,"lion"],
  [/产品|经理|管理|product|manager|\bpm\b/i,"tiger"],
  [/设计|美术|视觉|design|\bui\b|\bux\b/i,"rabbit"],
  [/文档|写作|编辑|翻译|doc|writ|editor|translat/i,"panda"],
  [/分析|数据|研究|调研|analy|data|research/i,"koala"],
  [/助理|助手|assistant|helper/i,"frog"],
  [/前端|界面|front|web/i,"cat"],
  [/后端|运维|服务端|back|ops|infra/i,"penguin"],
];

// Never hash the display name, team or prompt. Renaming a role keeps its face.
export function avatarPreset(member) {
  const {avatar="",role="",id=""}=member;
  if (avatar?.startsWith("preset:") && portraits.has(avatar.slice(7))) return avatar.slice(7);
  for (const name of [role,id]) {
    const match=specialties.find(([pattern])=>pattern.test(name));
    if (match) return match[1];
  }
  const pool=/开发|工程|代码|dev|engineer|code/i.test(role+" "+id)
    ? ["fox","cat","penguin"] : [...portraits.keys()];
  let hash=0;
  for (const c of id.toLowerCase()) hash=(Math.imul(hash,31)+c.codePointAt(0))>>>0;
  return pool[hash%pool.length];
}

export function validText(value) {
  return Array.from(value).length<=8 && /[^\u200c\u200d\ufe0e\ufe0f]/u.test(value)
    && !/[\s\x00-\x1f\x7f-\x9f:\/\\\u061c\u200b\u200e\u200f\u202a-\u202e\u2060-\u206f\ufeff]/u.test(value);
}

export function avatar(t,member,size=32) {
  const value=member.avatar?.startsWith("text:") ? member.avatar.slice(5) : "";
  if (!validText(value)) return image("mods/herdr-team/avatars/"+avatarPreset(member)+".svg").size(size).flex_none();
  // Preserve joined emoji and variation selectors as one shaped sequence.
  const count=Array.from(value.replace(/[\u200c\ufe0e\ufe0f]|\u200d./gu,"")).length;
  const font=size*(count<=1 ? 0.58 : count===2 ? 0.4 : count<=4 ? 0.22 : 0.18);
  return h_flex().size(size).flex_none().rounded(size*0.27).items_center().justify_center()
    .overflow_hidden().bg(t.accent.slice(0,7)+"20").accessibility_label(value)
    .child(div().text_color(t.foreground).text_size(font).child(value).font_semibold().line_height(Math.ceil(font*1.1)+"px").text_center());
}
