// Run with cn-ui.test.ts so these scenarios share its mock GPUI and bridge.
import { expect, test } from "bun:test";

type Frame = {
  data:any, view:any, views:any[], crew:any, cx:any,
  start(page?:string):void, team(page?:string):void,
  draw():{buttons:Map<string,Function>,labels:string[],actions:Map<string,Function>,sizes:Map<string,Function>},
  click(id:string):void, sent(op:string):any[]
};

export function teamViewTests(host:()=>Frame) {
  test("empty template library keeps a named action and useful secondary controls in a narrow window",()=>{
    const {draw,cx,click,view}=host();
    draw().sizes.get("cn-root")!({width:240},cx);
    const {buttons,labels}=draw();
    expect(labels).toContain("创建第一个小队模板");
    expect(labels).toContain("新建模板");
    for (const id of ["new-crew","agent-settings","backup"]) expect(buttons.has("cn-"+id)).toBeTrue();
    click("new-crew");
    expect(view.form.rows).toHaveLength(2);
  });

  test("template library limits mounted actions, reveals every role and edits the matched result",()=>{
    const {data,crew,view,draw,click}=host();
    data.crews=Array.from({length:1000},(_,i)=>({...crew,name:"Template "+i,id:"t"+i}));
    data.crews[999].members=Array.from({length:64},(_,i)=>({...crew.members[0],id:"role"+i}));
    const first=draw();
    expect([...first.buttons.keys()].filter(key=>key.startsWith("cn-edit-"))).toHaveLength(6);
    click("library-next");
    expect(draw().buttons.has("cn-edit-t6")).toBeTrue();
    view.library.query.ref.set_value("RoLe63");
    expect(draw().buttons.has("cn-library-next")).toBeFalse();
    expect(draw().labels).not.toContain("role63");
    click("members-t999");
    expect(draw().labels).toContain("role63");
    click("edit-t999");
    expect(view.form.id).toBe("t999");
    expect(view.form.rows).toHaveLength(64);
  });

  test("template keyboard paging reaches the empty team, resets focus and ignores stale filtered options",()=>{
    host().start("create");
    const {data,crew,draw,cx,view,click}=host();
    data.crews=Array.from({length:49},(_,i)=>({...crew,name:"Template "+i,id:"t"+i}));
    const first=draw();
    const old=first.buttons.get("cn-choose-t0")!;
    expect([...first.buttons.keys()].filter(key=>key.startsWith("cn-choose-"))).toHaveLength(24);
    const query=view.entry.query.ref;
    let focused=0;
    query.focus=()=>focused++;
    click("templates-next");
    expect(focused).toBe(1);
    draw().actions.get("team_templates_pagedown")!({},cx);
    expect(view.cursor).toBe(48);
    expect(draw().buttons.has("cn-empty")).toBeTrue();
    draw().actions.get("team_templates_down")!({},cx);
    query.listeners.get("submit")({},cx);
    expect(view.choice).toBeNull();
    click("change");
    query.set_value("template 48");
    old({},cx);
    expect(view.choice).toBeUndefined();
    query.listeners.get("submit")({},cx);
    expect(view.choice.id).toBe("t48");
    view.results=()=>{throw Error("naming a team must not traverse the template catalog")};
    expect(draw().buttons.has("cn-create")).toBeTrue();
  });

  test("role drafts stay with their workspace even if two routes share the same team ID",()=>{
    host().team("roles");
    const {views,view,data,draw,click,sent}=host();
    click("live-add");
    expect(sent("team_snapshot").at(-1).size).toBe(1);
    const initial=views[0].space, draft=view.form;
    views[0].space=data.team.space="other";
    draw();
    expect(view.form).toBeNull();
    click("live-add");
    const other=view.form;
    views[0].space=data.team.space=initial;
    draw();
    expect(view.form).toBe(draft);
    views[0].space=data.team.space="other";
    draw();
    expect(view.form).toBe(other);
  });
}
