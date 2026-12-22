//! The native side of the Providers panel. Previewing a model or checking a
//! connection never commits the draft. Setting writes are compare-and-swap.
use crate::{
    accounts::{self, Account, LoginManager},
    doctor,
    endpoint::Target,
    engine::Runtime,
    model::signature,
    providers,
    settings::{self, Keys, Prefs, Vessel},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

pub struct Connections {
    login: LoginManager,
    vault: bool,
    status_cache: Mutex<Option<(String, Instant, Value)>>,
    codex_models_cache: Mutex<HashMap<String, (Instant, Vec<String>)>>,
}
impl Connections {
    pub fn new(vault: bool) -> Self {
        Self {
            login: LoginManager::default(),
            vault,
            status_cache: Mutex::new(None),
            codex_models_cache: Mutex::new(HashMap::new()),
        }
    }
    fn invalidate_caches(&self) {
        accounts::clear_auth_cache();
        providers::clear_executable_cache();
        crate::fish::clear_agent_cache();
        if let Ok(mut c) = self.status_cache.lock() {
            *c = None;
        }
        if let Ok(mut c) = self.codex_models_cache.lock() {
            c.clear();
        }
    }
    fn keys(&self, rt: &Runtime, p: &Prefs) -> Result<Keys> {
        let k = rt.secrets();
        if matches!(p.vessel, Vessel::Compatible | Vessel::Local) && !k.matches_endpoint(p)? {
            return Keys::for_prefs(self.vault, p);
        }
        Ok(k)
    }
    fn revision(&self, rt: &Runtime, data: &Value) -> Result<Prefs> {
        let p = rt.preferences();
        ensure!(
            data["expected"] == signature(&p),
            "Settings changed in another window. Refresh and review your changes."
        );
        Ok(p)
    }
    pub(crate) fn write(&self, rt: &Runtime, p: Prefs) -> Result<()> {
        let previous = rt.preferences();
        // Only the explicit mode control can change how actions are approved.
        ensure!(
            p.control_mode == previous.control_mode,
            "Choose a control mode in the widget or Session"
        );
        p.validate()?;
        let old = rt.secrets();
        let next = if old.matches_endpoint(&p)?
            && previous.local_url == p.local_url
            && previous.local_protocol == p.local_protocol
        {
            old.clone()
        } else {
            Keys::for_prefs(self.vault, &p)?
        };
        ensure!(
            !old.redactor.secret(&serde_json::to_string(&p)?),
            "Keep credentials out of preferences"
        );
        settings::save_prefs(&rt.dir, &p, &next)?;
        *rt.keys.write().unwrap() = next;
        if p != (Prefs {
            theme: p.theme,
            fish_voice: p.fish_voice.clone(),
            gemini_voice: p.gemini_voice.clone(),
            duplex_voice: p.duplex_voice.clone(),
            ..previous
        }) {
            rt.clear_chat();
        }
        *rt.prefs.write().unwrap() = p;
        self.invalidate_caches();
        rt.event("settings", rt.snapshot());
        Ok(())
    }
    fn draft(&self, rt: &Runtime, data: &Value) -> Result<Prefs> {
        let p: Prefs = if let Some(draft) = data.get("draft") {
            serde_json::from_value(draft.clone()).context("Invalid connection settings")?
        } else {
            rt.preferences()
        };
        p.validate()?;
        ensure!(
            !rt.secrets().redactor.secret(&serde_json::to_string(&p)?),
            "Keep credentials out of preferences"
        );
        Ok(p)
    }
    pub async fn handle(&self, rt: &Runtime, op: &str, data: Value) -> Result<Value> {
        let arg = |key: &str| data[key].as_str().context("Missing connection setting");
        match op {
            "select_model" => {
                // The floating picker can switch one named service. It never
                // accepts a connection draft, endpoint, secret or access flag.
                let _guard = rt.edit()?;
                let mut p = self.revision(rt, &data)?;
                let field = arg("field")?;
                // Device only can still switch the model on its local server.
                ensure!(
                    !p.local_only || (field == "model" && p.vessel == Vessel::Local),
                    "Device only keeps cloud services off"
                );
                match field {
                    "vessel" => match arg("choice")? {
                        "codex" | "astra_fast" | "sol_ultrafast" => {
                            p.vessel = Vessel::Codex;
                            p.codex_preset = match arg("choice")? {
                                "astra_fast" => settings::CodexPreset::AstraFast,
                                "sol_ultrafast" => settings::CodexPreset::SolUltrafast,
                                _ => settings::CodexPreset::Standard,
                            };
                        }
                        _ => p.vessel = serde_json::from_value(data["choice"].clone())?,
                    },
                    "model" => p.set_model(arg("choice")?)?,
                    "voice" => p.voice = serde_json::from_value(data["choice"].clone())?,
                    _ => bail!("Choose an execution model or voice service"),
                }
                self.write(rt, p)?;
            }
            "prefs" => {
                let _guard = rt.edit()?;
                self.revision(rt, &data)?;
                let p = self.draft(rt, &data)?;
                self.write(rt, p)?;
            }
            "key" | "reload_keys" => {
                let _guard = rt.edit()?;
                let p = self.revision(rt, &data)?;
                let next = if op == "key" {
                    ensure!(self.vault, "A credential store is required");
                    ensure!(
                        arg("name")? != "local",
                        "Use Test key to save a local server key"
                    );
                    Keys::save(arg("name")?, arg("value")?.trim(), &p)?
                } else {
                    Keys::for_prefs(self.vault, &p)?
                };
                *rt.keys.write().unwrap() = next;
                self.invalidate_caches();
                rt.clear_chat();
                rt.event("settings", rt.snapshot());
            }
            "local_key" => {
                // The explicit test runs against the saved address only. A
                // draft cannot point a key at a different port.
                let _guard = rt.edit()?;
                let p = self.revision(rt, &data)?;
                let base = settings::api_base(&p.local_url, true, p.local_protocol)?;
                // End an earlier grant before a new test or removal, even
                // if the server is now unreachable or the vault fails.
                if rt.keys.write().unwrap().disable_local() {
                    rt.clear_chat();
                    rt.event("settings", rt.snapshot());
                }
                let next = match arg("action")? {
                    "test" => {
                        let typed = data["value"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let bound = Keys::for_prefs(self.vault, &p)?;
                        let key = typed.or(bound.local_key(&base)).context(
                            "Enter the server key, or set LOCAL_API_KEY with LOCAL_BASE_URL",
                        )?;
                        ensure!(
                            key.len() <= 2048 && !key.chars().any(char::is_whitespace),
                            "Invalid credential"
                        );
                        ensure!(
                            typed.is_none() || self.vault,
                            "A credential store is required. Set LOCAL_API_KEY with LOCAL_BASE_URL."
                        );
                        Target::test_local_key(&base, p.local_protocol, key).await?;
                        if let Some(value) = typed {
                            Keys::store_local(&p, value)?;
                        }
                        let mut next = Keys::for_prefs(self.vault, &p)?;
                        next.mark_tested(&p, key)?;
                        next
                    }
                    "forget" => {
                        if self.vault {
                            Keys::store_local(&p, "")?;
                        }
                        Keys::for_prefs(self.vault, &p)?
                    }
                    _ => bail!("Unknown local key action"),
                };
                *rt.keys.write().unwrap() = next;
                self.invalidate_caches();
                rt.clear_chat();
                rt.event("settings", rt.snapshot());
            }
            "auth_status" => {
                let p = self.draft(rt, &data)?;
                let k = rt.secrets();
                let active = rt.preferences();
                let login_state = self.login.state();
                // The state is null when no sign-in is running. It has no
                // "active" field, so test for presence.
                let login_active = !login_state.is_null();
                let force = data["refresh"] == true;
                let cache_key = format!(
                    "{}|{}|{}|{}|{}|{}",
                    p.codex_profile,
                    p.claude_profile,
                    p.claude_use_token,
                    active.workspace,
                    active.local_only || p.local_only,
                    k.present("claude")
                );
                if !force && !login_active {
                    if let Ok(cache) = self.status_cache.lock() {
                        if let Some((key, at, val)) = cache.as_ref() {
                            if *key == cache_key && at.elapsed() < Duration::from_secs(12) {
                                let mut out = val.clone();
                                out["login"] = login_state;
                                return Ok(out);
                            }
                        }
                    }
                }
                let codex = Account::from_prefs("codex", &p)?;
                let claude = Account::from_prefs("claude", &p)?;
                let gws = Account::from_prefs("gws", &active)?;
                let mut result = json!({"profiles":{"codex":codex.profiles(),"claude":claude.profiles()},
                    "gws":providers::executable("gws").is_some(),
                    "drafts":providers::executable("gws-mail").is_some(),
                    "tools":providers::installed_tools(),
                    "login":login_state});
                if active.local_only || p.local_only {
                    result["offline"] = json!(true);
                    result["local_servers"] = doctor::local_servers().await;
                    return Ok(result);
                }
                let (cx, cl, workspace, servers) = tokio::join!(
                    codex.status(&k),
                    claude.status(&k),
                    async { active.workspace && gws.status(&k).await.signed_in() },
                    doctor::local_servers()
                );
                result["local_servers"] = servers;
                result["accounts"] = json!({"codex":cx,"claude":cl});
                result["workspace_signed_in"] = json!(workspace);
                if !login_active {
                    if let Ok(mut cache) = self.status_cache.lock() {
                        *cache = Some((cache_key, Instant::now(), result.clone()));
                    }
                }
                return Ok(result);
            }
            "login_state" => return Ok(self.login.state()),
            "login_control" => {
                self.invalidate_caches();
                self.login.control(
                    arg("id")?,
                    arg("action")?,
                    data["code"].as_str().unwrap_or(""),
                )?;
            }
            "login" => {
                let _guard = rt.edit()?;
                self.invalidate_caches();
                let active = rt.preferences();
                active.require_network()?;
                let p = self.draft(rt, &data)?;
                p.require_network()?;
                let name = arg("name")?;
                ensure!(name != "gws" || active.workspace, "Turn on Workspace first");
                self.login
                    .login(arg("id")?, Account::from_prefs(name, &p)?, &rt.secrets())
                    .await?;
            }
            "setup_guide" => accounts::setup_guide(arg("name")?)?,
            "test_provider" | "list_models" => {
                let _guard = rt.session()?;
                // A chat picker may only query the saved provider it opened on.
                if op == "list_models" && data.get("draft").is_none() {
                    self.revision(rt, &data)?;
                }
                let p = self.draft(rt, &data)?;
                if p.vessel != Vessel::Local {
                    rt.preferences().require_network()?
                }
                let k = self.keys(rt, &p)?;
                if op == "list_models" {
                    let models = match p.vessel {
                        Vessel::Codex => {
                            let force = data["refresh"] == true;
                            let cached = if !force {
                                self.codex_models_cache.lock().ok().and_then(|c| {
                                    c.get(&p.codex_profile)
                                        .filter(|(at, _)| at.elapsed() < Duration::from_secs(180))
                                        .map(|(_, list)| list.clone())
                                })
                            } else {
                                None
                            };
                            if let Some(list) = cached {
                                list
                            } else {
                                let list = Account::from_prefs("codex", &p)?.models(&k).await?;
                                if let Ok(mut c) = self.codex_models_cache.lock() {
                                    c.insert(
                                        p.codex_profile.clone(),
                                        (Instant::now(), list.clone()),
                                    );
                                }
                                list
                            }
                        }
                        Vessel::Local | Vessel::Compatible | Vessel::Openai | Vessel::Anthropic => {
                            Target::new(&p, &k)?.models(&rt.http, &k).await?
                        }
                        _ => bail!("This provider uses its own model list"),
                    };
                    return Ok(json!({"models":models,"provider":p.vessel}));
                }
                let time = Instant::now();
                let response=providers::generate(&rt.http,&k,&p,"A connection test. Reply with only the single word READY in upper case. No tools.",None,false).await?;
                ensure!(
                    ready(&response),
                    "Unexpected reply. Check the selected model."
                );
                return Ok(json!({"ok":true,"provider":p.vessel,"ms":time.elapsed().as_millis()}));
            }
            _ => bail!("Unknown connection control"),
        }
        Ok(json!({"ok":true}))
    }
}
fn ready(s: &str) -> bool {
    s.trim()
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("READY")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_is_a_positive_reply() {
        for s in ["READY", "Ready.", " ready! \n"] {
            assert!(ready(s))
        }
        for s in [
            "",
            "",
            "NOT READY",
            "already",
            "READY but offline",
            "<ready>",
        ] {
            assert!(!ready(s))
        }
    }
}
