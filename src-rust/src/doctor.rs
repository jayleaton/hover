//! `reflexdesk doctor`: a read-only report of what this copy can do on this
//! machine. It opens no window, sends no input and prints no secret values.
use crate::{
    platform::{self, DesktopDriver},
    providers, settings,
};
use serde_json::{json, Value};
use std::time::Duration;

/// CLIProxyAPI and similar proxies serve existing CLI sign-ins on this port.
pub const CLI_PROXY: &str = "http://127.0.0.1:8317/v1";

/// Local model servers answer on loopback only. A closed port fails fast.
/// A key goes only to the base it is bound to.
async fn local_server(url: &str, key: Option<&str>) -> Value {
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_millis(400))
        .timeout(Duration::from_millis(1200))
        .build();
    let Ok(client) = client else {
        return json!({"reachable":false});
    };
    let mut req = client.get(url);
    if let Some(key) = key {
        req = req.bearer_auth(key);
    }
    match req.send().await {
        Ok(reply) if reply.status().is_success() => {
            let body: Value = reply.json().await.unwrap_or_default();
            let models = body["models"]
                .as_array()
                .or_else(|| body["data"].as_array())
                .map_or(0, Vec::len);
            json!({"reachable":true,"models":models})
        }
        // A CLI proxy or keyed server answers, but lists models only with its key.
        Ok(reply) if matches!(reply.status().as_u16(), 401 | 403) => {
            json!({"reachable":true,"key_required":true})
        }
        _ => json!({"reachable":false}),
    }
}

pub async fn report() -> Value {
    let dir = settings::data_dir();
    let isolated = settings::isolated_dir().is_some();
    let (prefs, keys) = settings::load_prefs_and_keys(&dir, settings::use_vault());
    let supports = platform::capabilities();
    let permissions = platform::Native.permissions();
    let clis: serde_json::Map<String, Value> = ["codex", "claude", "agy", "gws"]
        .into_iter()
        .map(|name| {
            (
                name.to_owned(),
                json!(providers::executable(name).is_some()),
            )
        })
        .collect();
    let proxy_models = format!("{CLI_PROXY}/models");
    let (ollama, lm_studio, cli_proxy) = tokio::join!(
        local_server("http://127.0.0.1:11434/api/tags", None),
        local_server("http://127.0.0.1:1234/v1/models", None),
        local_server(&proxy_models, keys.local_key(CLI_PROXY))
    );
    let decision = if !supports.desktop_control {
        "unavailable: no desktop adapter on this operating system"
    } else if prefs.local_only {
        "off: Device only"
    } else if !prefs.reflex {
        "off: turned off in Connections"
    } else if !keys.present("google") {
        "off: no Google API key"
    } else {
        "on"
    };
    let mut keys_present = keys.status();
    keys_present.insert("openrouter", keys.present("openrouter"));
    keys_present.insert("claude", keys.present("claude"));
    let local_url = &prefs.local_url;
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "profile": if isolated { "isolated" } else { "default" },
        "first_run": !dir.join("settings.json").is_file(),
        "supports": supports,
        "permissions": permissions,
        "executor": prefs.executor(),
        "voice": prefs.voice,
        "decision_2": decision,
        "incognito_shield": prefs.incognito_shield,
        "keys_present": keys_present,
        "key_sources": keys.sources(),
        "command_line_tools": clis,
        "local_servers": {"ollama": ollama, "lm_studio": lm_studio, "cli_proxy": cli_proxy},
        "local_url": local_url,
    })
}

fn server_line(server: &Value) -> String {
    if server["reachable"] != true {
        "not running".into()
    } else if server["key_required"] == true {
        "running, needs its key: set LOCAL_API_KEY and LOCAL_BASE_URL".into()
    } else {
        format!("running, {} models", server["models"])
    }
}

fn line(label: &str, value: impl std::fmt::Display) {
    println!("{label:<22}{value}");
}

/// Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let as_json = args.iter().any(|a| a == "--json");
    let Ok(runtime) = tokio::runtime::Runtime::new() else {
        eprintln!("Could not start the report");
        return 1;
    };
    let report = runtime.block_on(report());
    if as_json {
        println!("{report}");
        return 0;
    }
    let yes = |v: &Value| if v == true { "yes" } else { "no" };
    line("Hover", report["version"].as_str().unwrap_or_default());
    line(
        "System",
        format!(
            "{} {}",
            report["os"].as_str().unwrap_or_default(),
            report["arch"].as_str().unwrap_or_default()
        ),
    );
    line("Profile", report["profile"].as_str().unwrap_or_default());
    println!();
    for (label, key) in [
        ("Desktop control", "desktop_control"),
        ("Takeover and stop", "takeover_monitor"),
        ("Screen capture", "screen_capture"),
        ("Tab batches", "tab_batches"),
        ("Display targeting", "displays"),
        ("Window actions", "window_actions"),
        ("System commands", "system_commands"),
        ("Credential store", "credential_store"),
        ("Global shortcut", "global_shortcut"),
    ] {
        line(label, yes(&report["supports"][key]));
    }
    println!();
    if report["supports"]["desktop_control"] == true {
        let input_monitoring = report["permissions"]["monitor_allowed"] == true
            || report["permissions"]["monitor"] == true;
        for (label, ok) in [
            (
                "Accessibility",
                report["permissions"]["accessibility"] == true,
            ),
            ("Input monitoring", input_monitoring),
            ("Screen recording", report["permissions"]["capture"] == true),
            ("Microphone", report["permissions"]["microphone"] == true),
        ] {
            line(label, if ok { "yes" } else { "no" });
        }
        println!();
    }
    line(
        "Execution model",
        report["executor"].as_str().unwrap_or_default(),
    );
    line(
        "Decision 2",
        report["decision_2"].as_str().unwrap_or_default(),
    );
    line(
        "Incognito shield",
        if report["incognito_shield"] == true {
            "on"
        } else {
            "off"
        },
    );
    let present: Vec<_> = report["keys_present"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| *v == true)
        .map(|(k, _)| k.as_str())
        .collect();
    line(
        "Keys found",
        if present.is_empty() {
            "none".into()
        } else {
            present.join(", ")
        },
    );
    let tools: Vec<_> = report["command_line_tools"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| *v == true)
        .map(|(k, _)| k.as_str())
        .collect();
    line(
        "Command line tools",
        if tools.is_empty() {
            "none".into()
        } else {
            tools.join(", ")
        },
    );
    line(
        "Local server",
        report["local_url"].as_str().unwrap_or_default(),
    );
    for (label, key) in [
        ("Ollama", "ollama"),
        ("LM Studio", "lm_studio"),
        ("CLI proxy", "cli_proxy"),
    ] {
        line(label, server_line(&report["local_servers"][key]));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_keyed_server_is_reported_as_running_without_listing_models() {
        assert_eq!(server_line(&json!({"reachable":false})), "not running");
        assert_eq!(
            server_line(&json!({"reachable":true,"models":3})),
            "running, 3 models"
        );
        assert!(
            server_line(&json!({"reachable":true,"key_required":true})).contains("LOCAL_API_KEY")
        );
        assert_eq!(
            settings::api_base(CLI_PROXY, true, settings::Protocol::Chat).unwrap(),
            CLI_PROXY
        );
    }
}
