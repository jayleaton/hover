// Loopback HTTP fixtures only. No real credentials, providers or displays.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json, Router,
};
use reflexdesk::{
    connections::Connections,
    doctor,
    endpoint::Target,
    engine::{Network, Runtime},
    platform::Native,
    settings::{Keys, Prefs, Protocol, Speech, Vessel},
};
use serde_json::json;
use std::sync::{Arc, LazyLock, Mutex};

const KEY: &str = "fixture-local-key-0000";
type Log = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Tests that change the environment file or data folder run one at a time.
static PROFILE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

struct Server {
    port: u16,
    log: Log,
    handle: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort()
    }
}
impl Server {
    async fn start(trap: Option<u16>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log = Log::default();
        let app = Router::new()
            .fallback(reply)
            .with_state((log.clone(), trap));
        let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { port, log, handle }
    }
    fn base(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{path}/v1", self.port)
    }
    fn seen(&self) -> Vec<(String, Option<String>)> {
        self.log.lock().unwrap().clone()
    }
    fn last_auth(&self) -> Option<String> {
        self.seen().last().expect("a request").1.clone()
    }
}
async fn reply(
    State((log, trap)): State<(Log, Option<u16>)>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let auth = headers
        .get("authorization")
        .or_else(|| headers.get("x-api-key"))
        .map(|v| v.to_str().unwrap().to_owned());
    let path = uri.path().to_owned();
    log.lock().unwrap().push((path.clone(), auth));
    let prefix = path.split('/').nth(1).unwrap_or_default();
    if let (Some(code), Some(trap)) = (prefix.strip_prefix('r'), trap) {
        let status = StatusCode::from_u16(code.parse().unwrap()).unwrap();
        let to = format!("http://127.0.0.1:{trap}/steal/v1/models");
        return (status, [("location", to)]).into_response();
    }
    match prefix {
        "deny" => StatusCode::UNAUTHORIZED.into_response(),
        _ => Json(json!({"data":[{"id":"fixture-model"}]})).into_response(),
    }
}
/// A trap on another port plus a server that redirects `/r30x/` paths to it.
async fn servers() -> (Server, Server) {
    let trap = Server::start(None).await;
    let host = Server::start(Some(trap.port)).await;
    (host, trap)
}
fn local(url: &str) -> Prefs {
    Prefs {
        local_only: true,
        vessel: Vessel::Local,
        voice: Speech::Text,
        reflex: false,
        workspace: false,
        embedding: false,
        local_url: url.into(),
        local_model: "fixture-model".into(),
        ..Default::default()
    }
}
/// An isolated profile whose environment file binds the key to one base.
fn profile(base: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let env = dir.path().join("env");
    std::fs::write(
        &env,
        format!("LOCAL_BASE_URL={base}\nLOCAL_API_KEY={KEY}\n"),
    )
    .unwrap();
    std::env::set_var("HOVER_DATA_DIR", dir.path());
    std::env::set_var("HOVER_ENV_FILE", &env);
    dir
}
fn runtime(dir: &tempfile::TempDir, p: Prefs) -> Runtime {
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let keys = Keys::for_prefs(false, &p).unwrap();
    Runtime::new(
        dir.path().join("data"),
        Arc::new(Native),
        keys,
        p,
        Arc::new(Network),
        Arc::new(|_, _| {}),
    )
    .unwrap()
}

#[tokio::test]
async fn the_key_test_reaches_only_the_saved_address_and_never_follows_a_redirect() {
    let (host, trap) = servers().await;
    Target::test_local_key(&host.base("ok"), Protocol::Chat, KEY)
        .await
        .unwrap();
    assert_eq!(host.last_auth(), Some(format!("Bearer {KEY}")));
    Target::test_local_key(&host.base("ok"), Protocol::Messages, KEY)
        .await
        .unwrap();
    assert_eq!(host.last_auth().as_deref(), Some(KEY));
    let denied = Target::test_local_key(&host.base("deny"), Protocol::Chat, KEY)
        .await
        .unwrap_err();
    assert!(denied.to_string().contains("rejected"), "{denied}");
    for code in [301, 302, 303, 307, 308] {
        let error = Target::test_local_key(&host.base(&format!("r{code}")), Protocol::Chat, KEY)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("redirected"), "{code}: {error}");
    }
    for remote in [
        "https://example.com/v1",
        "http://192.168.1.5:8317/v1",
        "http://user:pass@127.0.0.1:8317/v1",
    ] {
        assert!(Target::test_local_key(remote, Protocol::Chat, KEY)
            .await
            .is_err());
    }
    assert!(trap.seen().is_empty(), "{:?}", trap.seen());
}

#[tokio::test]
async fn authenticated_model_requests_do_not_follow_a_redirect_off_the_saved_address() {
    let _profile = PROFILE.lock().await;
    let (host, trap) = servers().await;
    for code in [301, 302, 307, 308] {
        let base = host.base(&format!("r{code}"));
        let dir = profile(&base);
        let mut p = local(&base);
        p.local_key_base = base.clone();
        let keys = Keys::for_prefs(false, &p).unwrap();
        let target = Target::new(&p, &keys).unwrap();
        assert!(target.sends_key());
        assert!(target
            .models(&reflexdesk::settings::http(), &keys)
            .await
            .is_err());
        assert_eq!(host.last_auth(), Some(format!("Bearer {KEY}")));
        drop(dir);
    }
    assert!(trap.seen().is_empty(), "{:?}", trap.seen());
}

#[tokio::test]
async fn routine_diagnostics_never_send_the_saved_local_key() {
    let _profile = PROFILE.lock().await;
    let (host, trap) = servers().await;
    let base = host.base("ok");
    let dir = profile(&base);
    let mut p = local(&base);
    p.local_key_base = base.clone();
    std::fs::write(
        dir.path().join("settings.json"),
        serde_json::to_vec(&p).unwrap(),
    )
    .unwrap();
    let report = doctor::report().await;
    assert_eq!(report["local_key"], json!({"present":true,"tested":true}));
    assert_eq!(report["local_servers"]["saved"]["reachable"], true);
    assert!(!report.to_string().contains(KEY));
    let seen = host.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0], ("/ok/v1/models".into(), None));
    // A keyed server is reported without sending its key.
    let reply = doctor::local_server(&format!("{}/models", host.base("deny"))).await;
    assert_eq!(reply, json!({"reachable":true,"key_required":true}));
    let reply = doctor::local_server(&format!("{}/models", host.base("r307"))).await;
    assert_eq!(reply["reachable"], false);
    assert!(host.seen().iter().all(|(_, auth)| auth.is_none()));
    assert!(trap.seen().is_empty(), "{:?}", trap.seen());
}

#[tokio::test]
async fn a_local_key_is_sent_only_after_an_explicit_test_of_the_saved_address() {
    let _profile = PROFILE.lock().await;
    let (host, trap) = servers().await;
    let base = host.base("ok");
    let dir = profile(&base);
    let rt = runtime(&dir, local(&base));
    let panel = Connections::new(false);
    let id = || rt.snapshot()["settings_id"].clone();
    let models = || panel.handle(&rt, "list_models", json!({"expected":id()}));
    let save = |p: &Prefs| panel.handle(&rt, "prefs", json!({"expected":id(),"draft":p}));
    let test = || panel.handle(&rt, "local_key", json!({"expected":id(),"action":"test"}));

    // Bound in the environment, but untested: nothing is sent.
    assert_eq!(rt.snapshot()["keys"]["local"], true);
    assert_eq!(rt.snapshot()["local_key_tested"], false);
    models().await.unwrap();
    assert_eq!(host.last_auth(), None);

    // A settings draft cannot mark its own address as tested.
    let mut forged = rt.preferences();
    forged.local_key_base = base.clone();
    save(&forged).await.unwrap();
    assert_eq!(rt.preferences().local_key_base, "");
    models().await.unwrap();
    assert_eq!(host.last_auth(), None);

    // The explicit test keeps the saved settings revision check.
    let stale = id();
    let mut p = rt.preferences();
    p.local_model = "fixture-other".into();
    save(&p).await.unwrap();
    let error = panel
        .handle(&rt, "local_key", json!({"expected":stale,"action":"test"}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Settings changed"), "{error}");
    assert!(panel
        .handle(&rt, "list_models", json!({"expected":stale}))
        .await
        .unwrap_err()
        .to_string()
        .contains("Settings changed"));

    // The generic key control cannot save a local key without its test.
    assert!(Connections::new(true)
        .handle(
            &rt,
            "key",
            json!({"expected":id(),"name":"local","value":"typed-fixture-key"})
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("Test key"));

    // A typed key needs the credential store. Without it nothing is sent.
    let before = host.seen().len();
    assert!(panel
        .handle(
            &rt,
            "local_key",
            json!({"expected":id(),"action":"test","value":"typed-fixture-key"})
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("credential store"));
    assert_eq!(host.seen().len(), before);

    test().await.unwrap();
    assert_eq!(
        host.seen().last().unwrap(),
        &("/ok/v1/models".to_owned(), Some(format!("Bearer {KEY}")))
    );
    assert_eq!(rt.preferences().local_key_base, base);
    assert_eq!(rt.snapshot()["local_key_tested"], true);
    models().await.unwrap();
    assert_eq!(host.last_auth(), Some(format!("Bearer {KEY}")));

    // Other settings keep the binding. Another path, port or protocol drops it.
    let mut p = rt.preferences();
    p.local_json = !p.local_json;
    save(&p).await.unwrap();
    assert_eq!(rt.preferences().local_key_base, base);
    for moved in [host.base("other"), trap.base("ok")] {
        let mut p = rt.preferences();
        p.local_url = moved;
        save(&p).await.unwrap();
        assert_eq!(rt.preferences().local_key_base, "");
        models().await.unwrap();
    }
    assert_eq!(host.last_auth(), None);
    assert!(trap.seen().iter().all(|(_, auth)| auth.is_none()));
    // Returning to the tested address still needs a new test.
    let mut p = rt.preferences();
    p.local_url = base.clone();
    save(&p).await.unwrap();
    assert_eq!(rt.preferences().local_key_base, "");
    models().await.unwrap();
    assert_eq!(host.last_auth(), None);

    // A key bound to another address is refused before any request.
    let mut p = rt.preferences();
    p.local_url = host.base("other");
    save(&p).await.unwrap();
    let before = host.seen().len();
    assert!(test()
        .await
        .unwrap_err()
        .to_string()
        .contains("LOCAL_API_KEY"));
    assert_eq!(host.seen().len(), before);

    // Test, then forget.
    let mut p = rt.preferences();
    p.local_url = base.clone();
    save(&p).await.unwrap();
    test().await.unwrap();
    panel
        .handle(&rt, "local_key", json!({"expected":id(),"action":"forget"}))
        .await
        .unwrap();
    assert_eq!(rt.snapshot()["local_key_tested"], false);
    models().await.unwrap();
    assert_eq!(host.last_auth(), None);
    assert!(!trap.seen().iter().any(|(_, auth)| auth.is_some()));
    drop(dir);
}

#[tokio::test]
async fn a_failed_or_redirected_key_test_binds_nothing() {
    let _profile = PROFILE.lock().await;
    let (host, trap) = servers().await;
    for path in ["deny", "r302", "r308"] {
        let base = host.base(path);
        let dir = profile(&base);
        let rt = runtime(&dir, local(&base));
        let panel = Connections::new(false);
        let error = panel
            .handle(
                &rt,
                "local_key",
                json!({"expected":rt.snapshot()["settings_id"],"action":"test"}),
            )
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("rejected") || error.to_string().contains("redirected"),
            "{path}: {error}"
        );
        assert_eq!(rt.preferences().local_key_base, "");
        assert_eq!(rt.snapshot()["local_key_tested"], false);
        drop(dir);
    }
    assert!(trap.seen().is_empty(), "{:?}", trap.seen());
}
