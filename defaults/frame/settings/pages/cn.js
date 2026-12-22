// herdr-cn settings. Proxy secrets live only in a masked input until the host commits
// them to the platform credential store. Never use shared(), localStorage or settings.json here.
import { div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import * as app from "herdr";
import { modeSettings } from "./team-mode.js";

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
    this.proxyDirty = false;
    try {
      this.proxy = app.cn({op:"proxy.get"});
      const {mode,address,username,testing} = this.proxy;
      this.proxyMode = mode;
      this.network = {
        address:input(address,"http://127.0.0.1:7890"),
        username:input(username),
        password:input(),
      };
      this.network.password.set_masked(true);
      for (const ref of Object.values(this.network)) {
        ref.on("focus", (_e,cx) => { this.proxyFocus = ref; cx.notify(); });
        ref.on("blur", (_e,cx) => {
          if (this.proxyFocus === ref) this.proxyFocus = null;
          cx.notify();
        });
        ref.on("change", (_e,cx) => {
          if (this.proxyFocus !== ref) return;
          this.proxySaved = false;
          this.proxyDirty = true;
          this.proxyError = "";
          cx.notify();
        });
      }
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
    this.proxyFocus = null;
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
    n.password.set_value("");
    try {
      const payload = {op:"proxy.set", mode:this.proxyMode};
      if (this.proxyMode === "http") {
        payload.address = n.address.value().trim();
        payload.username = n.username.value().trim();
        if (action === "clear") payload.clear_password = true;
        else if (secret) payload.password = secret;
      }
      this.proxy = app.cn(payload);
      this.proxySaved = true;
      this.proxyDirty = false;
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
      .child(h_flex().id("st-input-"+id).w_full().items_center().gap(6)
        // The settings page otherwise restores its own focus after the editor handles the click.
        .on_mouse_down("left", (_e,cx) => cx.stop_propagation())
        .child(Input.new(ref).flex_1().min_w(0).h(31).px(8).rounded(6).border_1()
          .border_color(this.proxyFocus === ref ? t.accent : t.border)
          .text_color(t.foreground).text_size(12.5).bg(t.canvas).accessibility_label(name))
        .when(picker, el => el.child(this.button(t,"st-file-"+id,"Browse…",(_e,cx) => cx.spawn(async cx => {
          try {
            const value = (await app.pickFiles({prompt:name}))?.[0];
            if (value) ref.set_value(value);
          } catch(e) { this.preferencesError = String(e.message ?? e); }
          cx.notify();
        })))));
  },

  languageAndAgents(t) {
    if (!this.paths) return this.preferencesError ? this.notice(t,this.preferencesError) : div();
    const pref = this.preferences;
    const mode = app.cn({op:"team_enabled"}) || {};
    return v_flex().gap(16)
      .child(this.group(t,"Language",[
        this.row(t,"Interface language","Terminal output stays unchanged.",this.segmented(t,"st-language",
          [["zh-CN","简体中文"],["en","English"]],pref.locale,(value,cx) => this.savePreferences(cx,value))),
      ]))
      .child(modeSettings(this,t,mode,app.cn))
      .when(mode.enabled!==false, group=>group.child(this.group(t,"Agent executables",[
        this.cnField(t,"claude","Claude Code",this.paths.claude,true),
        this.cnField(t,"codex","Codex CLI",this.paths.codex,true),
        this.row(t,"Absolute paths","Clear a path and save to detect again. Windows also accepts npm launchers.",
          this.primaryButton(t,"st-paths-save","Save paths",(_e,cx) => this.savePreferences(cx))),
      ],"Team members can override these paths."))
      .when(!pref.claude, el => el.child(this.notice(t,"Claude Code could not be found. Install it or choose its executable.")))
      .when(!pref.codex, el => el.child(this.notice(t,"Codex CLI could not be found. Install it or choose its executable.")))
      .children(Object.values(pref.cli_errors ?? {}).map(message => this.notice(t,message))))
      .when(!!this.preferencesError, el => el.child(this.notice(t,this.preferencesError)))
      .when(this.preferencesSaved, el => el.child(this.caption(t,"Settings saved.")));
  },

  proxySettings(t) {
    const n = this.network;
    if (!n) return this.proxyError ? this.notice(t,this.proxyError) : div();
    const http = this.proxyMode === "http";
    const {testing,test,authenticated} = this.proxy;
    const modes = [["direct","No proxy"]];
    if (this.proxy.system_supported) modes.push(["system","Use system proxy"]);
    modes.push(["http","Manual HTTP"]);
    const fields = [
      v_flex().w_full().min_w(0).px(14).py(10).gap(6)
        .child(div().text_size(12).text_color(t.muted).child("Connection"))
        .child(this.segmented(t,"st-policy",modes,this.proxyMode,(value,cx) => {
          if (this.proxyMode === value) return;
          this.proxyMode = value;
          this.proxyError = "";
          this.proxySaved = false;
          this.proxyDirty = true;
          n.password.set_value("");
          cx.notify();
        }))
        .child(div().text_size(11.5).line_height("16px").text_color(t.muted)
          .child("Applies to updates, feedback and extension HTTP requests. New local terminals and team CLIs inherit only the proxy address and bypass list, never credentials. Tools must support standard proxy environment variables.")),
    ];
    if (http) {
      fields.push(this.cnField(t,"address","HTTP proxy URL",n.address),
        this.cnField(t,"username","Proxy username (optional)",n.username),
        this.cnField(t,"password","Proxy password",n.password),
        this.row(t,authenticated ? "Saved in system credential store" : "Optional authentication",
          "A blank password keeps the saved credential for the same username and proxy.",
          authenticated ? this.button(t,"st-forget","Forget password",(_e,cx) => this.saveProxy(cx,"clear"),"danger") : null));
    }
    if (this.proxyMode === "system")
      fields.push(div().px(14).py(10).text_size(12).line_height("17px").text_color(t.muted)
        .child("Updates use the system and environment proxy settings. Other tools use the Windows static proxy settings for HTTP and HTTPS. PAC and WPAD are not supported."));
    // Keep the result beside the action even when the page is scrolled to the bottom.
    const result = !testing && !this.proxyDirty && test;
    const error = this.proxyError || (result && result !== "ok" ? String(result) : "");
    const title = !error && result === "ok" ? "Update manifest and archive verified."
      : !error && this.proxySaved && !testing ? "Settings saved." : "Update connection test";
    fields.push(this.row(t,title,error ? this.notice(t,error) : "Checks the latest release and verifies the signed update manifest, checksums and full update archive without installing.",
      h_flex().gap(8).flex_wrap()
        .child(this.button(t,"st-proxy-save","Save",testing ? null : (_e,cx) => this.saveProxy(cx,"save")))
        .child(this.primaryButton(t,"st-proxy-test",testing ? "Testing…" : "Save and test",testing ? null : (_e,cx) => this.saveProxy(cx,"test")))));
    return this.group(t,"App network",fields,"Updates verify the hostname. TLS certificate verification and revocation checks follow the native client’s default policy.");
  },
};
