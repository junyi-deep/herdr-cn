import { h_flex } from "gpui-base";
import { button, label } from "./controls.js";

export function pager(t,id,{start,end,count,size},jump) {
  return h_flex().w_full().min_w(0).items_center().justify_center().gap(6)
    .when(start>0,r=>r.child(button(t,id+"-prev",t.en?"Previous page":"上一页",
      ()=>jump(start-size),"icon","chevron-left").flex_none()))
    .child(label(t,(start+1)+"–"+end+" / "+count).truncate())
    .when(end<count,r=>r.child(button(t,id+"-next",t.en?"Next page":"下一页",
      ()=>jump(end),"icon","chevron-right").flex_none()));
}
