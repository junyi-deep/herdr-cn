// herdr-cn settings. Proxy secrets live only in a masked input until the host commits
// them to the platform credential store. Never use shared(), localStorage or settings.json here.
import { div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import * as app from "herdr";

const input = (value = "", placeholder = "") => InputState.new({value,placeholder});

export const cnPage = {
  initCN() {
    if (!app.cn || app.checking?.()) return;
    try {
      this.preferences = app.cn({op:"preferences"});
      this.paths = {claude:input(this.preferences.claude),codex:input(this.preferences.codex)};
    } catch (e) { this.preferencesError = String(e.message ?? e); }
  },

  loadProxy(cx) {
    if (!app.cn || app.checking?.()) return;
    this.proxyError = "";
    try {
      this.proxy = app.cn({op:"proxy.get"});
      const {mode,address,username,ca_file,testing} = this.proxy;
      this.proxyMode = mode;
      this.network = {
        address:input(address,"http://127.0.0.1:7890"),
        username:input(username),
        password:input(),
        ca_file:input(ca_file),
      };
      this.network.password.set_masked(true);
      if (testing) this.followTest(cx);
    } catch (e) { this.proxyError = String(e.message ?? e); }
  },

  leaveProxy() {
    this.proxyTimer?.cancel();
    this.proxyTimer = null;
    if (!this.network) return;
    this.network.password.set_value("");
    for (const ref of Object.values(this.network)) ref.release();
    this.network = null;
    this.proxySaved = false;
  },

  followTest(cx) {
    this.proxyTimer?.cancel();
    this.proxyTimer = cx.timer.after(500, cx => {
      this.proxyTimer = null;
      if (!this.network) return;
      try {
        this.proxy = app.cn({op:"proxy.get"});
        if (this.proxy.testing) this.followTest(cx);
      } catch (e) { this.proxyError = String(e.message ?? e); }
      cx.notify();
    });
  },

  saveProxy(cx, action) {
    this.proxyError = "";
    this.proxySaved = false;
    const n = this.network;
    const secret = n.password.value();
    try {
      const payload = {
        op:"proxy.set", mode:this.proxyMode, address:n.address.value().trim(),
        username:n.username.value().trim(), ca_file:n.ca_file.value().trim(),
      };
      if (action === "clear") payload.clear_password = true;
      else if (this.proxyMode === "http" && secret) payload.password = secret;
      this.proxy = app.cn(payload);
      this.proxySaved = true;
      if (action === "test") {
        app.cn({op:"proxy.test"});
        this.proxy = app.cn({op:"proxy.get"});
        this.followTest(cx);
      }
    } catch (e) {
      // Never echo a rejected credential to the UI.
      const error = String(e.message ?? e);
      this.proxyError = secret ? error.split(secret).join("•••") : error;
    } finally {
      n.password.set_value("");
      cx.notify();
    }
  },

  savePreferences(cx, locale) {
    this.preferencesError = "";
    this.preferencesSaved = false;
    try {
      const {claude,codex} = this.paths;
      const pref = app.cn(locale ? {op:"preferences.save",locale} : {op:"preferences.save",
        claude:claude.value().trim(),codex:codex.value().trim()});
      this.preferences = pref;
      if (!locale) {
        claude.set_value(pref.claude);
        codex.set_value(pref.codex);
      }
      this.preferencesSaved = true;
    } catch (e) { this.preferencesError = String(e.message ?? e); }
    cx.notify();
  },

  cnField(t, id, name, ref, picker = false) {
    return v_flex().w_full().min_w(0).px(14).py(10).gap(6)
      .child(div().text_size(12).text_color(t.muted).child(name))
      .child(h_flex().w_full().items_center().gap(6)
        .child(Input.new(ref).flex_1().min_w(0).h(31).px(8).rounded(6).border_1().border_color(t.border)
          .text_color(t.foreground).text_size(12.5).bg(t.canvas).accessibility_label(name))
        .when(picker, el => el.child(this.button(t,"st-file-"+id,"Browse…",(_e,cx) => cx.spawn(async cx => {
          try {
            const value = (await app.pickFiles({prompt:name}))?.[0];
            if (value) ref.set_value(value);
          } catch(e) { this[id === "ca" ? "proxyError" : "preferencesError"] = String(e.message ?? e); }
          cx.notify();
        })))));
  },

  languageAndAgents(t) {
    if (!this.paths) return this.preferencesError ? this.notice(t,this.preferencesError) : div();
    const pref = this.preferences;
    return v_flex().gap(16)
      .child(this.group(t,"Language",[
        this.row(t,"Interface language","Terminal output stays unchanged.",this.segmented(t,"st-language",
          [["zh-CN","简体中文"],["en","English"]],pref.locale,(value,cx) => this.savePreferences(cx,value))),
      ]))
      .child(this.group(t,"Agent executables",[
        this.cnField(t,"claude","Claude Code",this.paths.claude,true),
        this.cnField(t,"codex","Codex CLI",this.paths.codex,true),
        this.row(t,"Absolute paths","Clear a path and save to detect again. Windows also accepts npm launchers.",
          this.primaryButton(t,"st-paths-save","Save paths",(_e,cx) => this.savePreferences(cx))),
      ],"Mission members can override these paths."))
      .when(!pref.claude, el => el.child(this.notice(t,"Claude Code could not be found. Install it or choose its executable.")))
      .when(!pref.codex, el => el.child(this.notice(t,"Codex CLI could not be found. Install it or choose its executable.")))
      .children(Object.values(pref.cli_errors ?? {}).map(message => this.notice(t,message)))
      .when(!!this.preferencesError, el => el.child(this.notice(t,this.preferencesError)))
      .when(this.preferencesSaved, el => el.child(this.caption(t,"Settings saved.")));
  },

  proxySettings(t) {
    const n = this.network;
    if (!n) return this.proxyError ? this.notice(t,this.proxyError) : div();
    const http = this.proxyMode === "http";
    const {testing,test,authenticated} = this.proxy;
    const fields = [
      this.row(t,"Connection","Overrides shell proxy settings for update requests.",
        this.segmented(t,"st-policy",[["direct","Direct"],["http","HTTP proxy"]],this.proxyMode,(value,cx) => {
          this.proxyMode = value;
          this.proxySaved = false;
          n.password.set_value("");
          cx.notify();
        })),
    ];
    if (http) {
      fields.push(this.cnField(t,"address","HTTP proxy URL",n.address),
        this.cnField(t,"username","Proxy username (optional)",n.username),
        this.cnField(t,"password","Proxy password",n.password),
        this.row(t,authenticated ? "Saved in system credential store" : "Optional authentication",
          "A blank password keeps the saved credential for the same username and proxy.",
          authenticated ? this.button(t,"st-forget","Forget password",(_e,cx) => this.saveProxy(cx,"clear"),"danger") : null));
    }
    fields.push(this.cnField(t,"ca","Trusted enterprise CA file (PEM, optional)",n.ca_file,true));
    fields.push(this.row(t,"Update requests","Tests the saved release manifest and the redirected package download.",
      h_flex().gap(8).flex_wrap()
        .child(this.button(t,"st-proxy-save","Save",testing ? null : (_e,cx) => this.saveProxy(cx,"save")))
        .child(this.primaryButton(t,"st-proxy-test",testing ? "Testing…" : "Save and test",testing ? null : (_e,cx) => this.saveProxy(cx,"test")))));
    return v_flex().gap(6)
      .child(this.group(t,"Update network",fields,"Only add a CA certificate supplied by a trusted administrator. TLS verification remains enabled."))
      .when(this.proxySaved, el => el.child(this.caption(t,"Settings saved.")))
      .when(!!test && !testing, el => el.child(test === "ok" ? this.caption(t,"Connection test passed.") : this.notice(t,String(test))))
      .when(!!this.proxyError, el => el.child(this.notice(t,this.proxyError)));
  },
};
