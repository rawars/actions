use super::*;
use axum::extract::Path as RoutePath;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub interval_seconds: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            interval_seconds: 300,
        }
    }
}
impl Settings {
    pub fn validate(&self, _origin: &str) -> Result<()> {
        if !(60..=3600).contains(&self.interval_seconds)
            || !self.interval_seconds.is_multiple_of(60)
        {
            return Err(bad("El intervalo debe ser de 1 a 60 minutos completos."));
        }
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Store {
    pub(super) watches: Vec<Watch>,
    changes: Vec<Change>,
    #[serde(default)]
    pub(super) deployments: Vec<deployments::Deployment>,
    #[serde(default)]
    pub(super) environment: HashMap<String, Vec<projects::Secret>>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Watch {
    pub(super) id: String,
    pub(super) user_id: u64,
    pub(super) repository_id: u64,
    pub(super) installation_id: u64,
    pub(super) full_name: String,
    #[serde(default)]
    pub(super) name: Option<String>,
    pub(super) branch: String,
    pub(super) last_sha: String,
    last_checked_at: u64,
    last_error: Option<String>,
    next_check_at: u64,
    #[serde(default)]
    pub(super) deployment: Option<deployments::Options>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Change {
    id: String,
    watch_id: String,
    repository_id: u64,
    branch: String,
    before: String,
    after: String,
    detected_at: u64,
}
#[derive(Deserialize)]
pub struct Register {
    repository_id: u64,
    installation_id: u64,
    branch: String,
    #[serde(default)]
    deployment: Option<deployments::Options>,
    #[serde(default)]
    name: Option<String>,
}
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn load(dir: &Path) -> std::result::Result<Store, Box<dyn std::error::Error>> {
    match fs::read(dir.join("monitoring.json")) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn commit(app: &App, current: &mut Store, next: Store) -> Result<()> {
    let path = app.inner.data.join("monitoring.json");
    let temporary = app.inner.data.join(format!("monitoring-{}.tmp", random()));
    private_file(
        &temporary,
        &serde_json::to_vec(&next).map_err(|_| internal())?,
    )
    .map_err(|error| {
        eprintln!("No se pudo escribir el estado de supervisión: {error}");
        internal()
    })?;
    if let Err(error) = fs::rename(&temporary, &path) {
        eprintln!("No se pudo publicar el estado de supervisión: {error}");
        let _ = fs::remove_file(temporary);
        return Err(internal());
    }
    *current = next;
    Ok(())
}
fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 255
        && !branch
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch.starts_with(['-', '.', '/'])
        && !branch.ends_with(['.', '/'])
        && !branch
            .split('/')
            .any(|s| s.is_empty() || s.starts_with('.') || s.ends_with(".lock"))
}
fn commit_path(full_name: &str, branch: &str) -> Result<String> {
    let mut url = url::Url::parse("https://api.github.com").unwrap();
    let parts: Vec<_> = full_name.split('/').collect();
    if parts.len() != 2
        || parts.iter().any(|s| {
            s.is_empty()
                || !s
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
    {
        return Err(bad("El repositorio no es válido."));
    }
    url.path_segments_mut()
        .unwrap()
        .extend(["repos", parts[0], parts[1], "commits", branch]);
    Ok(url.path().to_owned())
}
async fn head(app: &App, token: &str, full_name: &str, branch: &str) -> Result<String> {
    let value = app.github(&commit_path(full_name, branch)?, token).await?;
    value["sha"]
        .as_str()
        .filter(|s| (40..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or(Error(
            StatusCode::BAD_GATEWAY,
            "GitHub no devolvió un commit válido para esta rama.",
        ))
}
impl App {
    pub(super) async fn installation_token(
        &self,
        config: &Config,
        watch: &Watch,
    ) -> Result<String> {
        #[derive(Serialize)]
        struct Claims<'a> {
            iat: u64,
            exp: u64,
            iss: &'a str,
        }
        let time = now();
        let key = EncodingKey::from_rsa_pem(config.pem.as_bytes()).map_err(|_| {
            Error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "La clave privada de la GitHub App no es válida.",
            )
        })?;
        let jwt = encode(
            &Header::new(Algorithm::RS256),
            &Claims {
                iat: time.saturating_sub(60),
                exp: time + 540,
                iss: &config.client_id,
            },
            &key,
        )
        .map_err(|_| internal())?;
        let value=self.decode(self.inner.http.post(format!("{}/app/installations/{}/access_tokens",self.inner.api_base,watch.installation_id))
            .header("Accept","application/vnd.github+json").header("X-GitHub-Api-Version","2022-11-28").bearer_auth(jwt)
            .json(&json!({"repository_ids":[watch.repository_id],"permissions":{"contents":"read"}})).send().await.map_err(|_| Error(StatusCode::BAD_GATEWAY,"No se pudo contactar con GitHub."))?).await?;
        value["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or(internal())
    }
}
pub async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Register>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    let (_, session) = app.session(&headers).await?;
    let config = app.config().await?;
    if !valid_branch(&body.branch) {
        return Err(bad("Indica una rama válida."));
    }
    if let Some(options) = &body.deployment {
        options.validate()?;
    }
    if body.name.as_ref().is_some_and(|name| {
        name.is_empty()
            || name.len() > 63
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    }) {
        return Err(bad("El nombre del proyecto no es válido."));
    }
    let installations = app
        .pages("/user/installations", "installations", &session.token)
        .await?;
    if !installations.iter().any(|i| {
        i["id"].as_u64() == Some(body.installation_id)
            && i["app_id"].as_u64() == Some(config.id)
            && i["suspended_at"].is_null()
    }) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "No tienes acceso a esta instalación de GitHub.",
        ));
    }
    let repositories = app
        .pages(
            &format!("/user/installations/{}/repositories", body.installation_id),
            "repositories",
            &session.token,
        )
        .await?;
    let repo = repositories
        .iter()
        .find(|r| {
            r["id"].as_u64() == Some(body.repository_id) && r["archived"].as_bool() == Some(false)
        })
        .ok_or(Error(
            StatusCode::FORBIDDEN,
            "Este repositorio no está autorizado o está archivado.",
        ))?;
    let full_name = repo["full_name"].as_str().ok_or(internal())?.to_owned();
    let sha = head(&app, &session.token, &full_name, &body.branch).await?;
    let mut store = app.inner.monitoring.lock().await;
    if let Some(index) = store.watches.iter().position(|w| {
        w.user_id == session.user_id
            && w.repository_id == body.repository_id
            && w.branch == body.branch
    }) {
        let mut next = store.clone();
        next.watches[index].deployment = body.deployment;
        if body.name.is_some() {
            next.watches[index].name = body.name;
        }
        let existing = next.watches[index].clone();
        commit(&app, &mut store, next)?;
        return Ok(Json(
            json!({"watch":existing,"interval_seconds":config.detection.interval_seconds}),
        ));
    }
    if store.watches.len() >= 1000 {
        return Err(Error(
            StatusCode::CONFLICT,
            "La instalación alcanzó el límite de 1000 ramas supervisadas.",
        ));
    }
    let watch = Watch {
        id: random(),
        user_id: session.user_id,
        repository_id: body.repository_id,
        installation_id: body.installation_id,
        full_name,
        name: body.name,
        branch: body.branch,
        last_sha: sha,
        last_checked_at: now(),
        last_error: None,
        next_check_at: now() + config.detection.interval_seconds,
        deployment: body.deployment,
    };
    let mut next = store.clone();
    next.watches.push(watch.clone());
    commit(&app, &mut store, next)?;
    Ok(Json(
        json!({"watch":watch,"interval_seconds":config.detection.interval_seconds}),
    ))
}
pub async fn list(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let (_, session) = app.session(&headers).await?;
    let config = app.config().await?;
    let store = app.inner.monitoring.lock().await;
    let own_watches: Vec<_> = store
        .watches
        .iter()
        .filter(|w| w.user_id == session.user_id)
        .cloned()
        .collect();
    let all_changes = store.changes.clone();
    drop(store);
    let mut allowed = std::collections::HashSet::new();
    if !own_watches.is_empty() {
        for installation in app
            .pages("/user/installations", "installations", &session.token)
            .await?
        {
            let Some(id) = installation["id"].as_u64() else {
                continue;
            };
            if installation["app_id"].as_u64() != Some(config.id)
                || !installation["suspended_at"].is_null()
                || !own_watches.iter().any(|w| w.installation_id == id)
            {
                continue;
            }
            for repo in app
                .pages(
                    &format!("/user/installations/{id}/repositories"),
                    "repositories",
                    &session.token,
                )
                .await?
            {
                if let Some(repo_id) = repo["id"].as_u64() {
                    allowed.insert((id, repo_id));
                }
            }
        }
    }
    let watches: Vec<_> = own_watches
        .iter()
        .filter(|w| allowed.contains(&(w.installation_id, w.repository_id)))
        .collect();
    let changes: Vec<_> = all_changes
        .iter()
        .filter(|c| watches.iter().any(|w| w.id == c.watch_id))
        .collect();
    Ok(Json(
        json!({"watches":watches,"changes":changes,"interval_seconds":config.detection.interval_seconds,"deployment_available":true}),
    ))
}
pub async fn remove(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    let (_, session) = app.session(&headers).await?;
    let mut store = app.inner.monitoring.lock().await;
    if !store
        .watches
        .iter()
        .any(|w| w.id == id && w.user_id == session.user_id)
    {
        return Err(Error(StatusCode::NOT_FOUND, "La supervisión no existe."));
    }
    let mut next = store.clone();
    next.watches.retain(|w| w.id != id);
    next.changes.retain(|c| c.watch_id != id);
    commit(&app, &mut store, next)?;
    Ok(Json(json!({"ok":true})))
}
fn record(
    app: &App,
    store: &mut Store,
    id: &str,
    outcome: Result<String>,
    interval: u64,
) -> Result<()> {
    let mut next = store.clone();
    let Some(watch) = next.watches.iter_mut().find(|w| w.id == id) else {
        return Ok(());
    };
    watch.last_checked_at = now();
    watch.next_check_at = now() + interval;
    match outcome {
        Ok(sha) => {
            if watch.last_sha != sha {
                next.changes.push(Change {
                    id: random(),
                    watch_id: watch.id.clone(),
                    repository_id: watch.repository_id,
                    branch: watch.branch.clone(),
                    before: watch.last_sha.clone(),
                    after: sha.clone(),
                    detected_at: now(),
                });
                if let Some(options) = watch.deployment.clone() {
                    let mut deployment = deployments::Deployment::queued(watch, &sha, options);
                    deployment.environment =
                        next.environment.get(&watch.id).cloned().unwrap_or_default();
                    next.deployments.push(deployment);
                }
                watch.last_sha = sha;
            }
            watch.last_error = None;
        }
        Err(error) => {
            watch.last_error = Some(error.1.into());
        }
    }
    // Bounded audit history; each snapshot and its change are persisted together.
    if next.changes.len() > 1000 {
        next.changes.drain(..next.changes.len() - 1000);
    }
    commit(app, store, next)
}
async fn poll_once(app: &App) -> Result<()> {
    let Some(config) = app.inner.config.read().await.clone() else {
        return Ok(());
    };
    let watches = app.inner.monitoring.lock().await.watches.clone();
    // Sequential checks avoid request bursts and overlapping cycles. Retry only on the next interval.
    for watch in watches {
        if watch.next_check_at > now() {
            continue;
        }
        let result = async {
            let token = app.installation_token(&config, &watch).await?;
            head(app, &token, &watch.full_name, &watch.branch).await
        }
        .await;
        let mut store = app.inner.monitoring.lock().await;
        record(
            app,
            &mut store,
            &watch.id,
            result,
            config.detection.interval_seconds,
        )?;
    }
    Ok(())
}
pub async fn run(app: App) {
    loop {
        if poll_once(&app).await.is_err() {
            eprintln!(
                "No se pudo guardar la supervisión de GitHub; se reintentará en el siguiente ciclo."
            );
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn watch(user_id: u64) -> Watch {
        Watch {
            id: format!("watch-{user_id}"),
            user_id,
            repository_id: 1,
            installation_id: 12,
            full_name: "team/demo".into(),
            name: None,
            branch: "main".into(),
            last_sha: "a".repeat(40),
            last_checked_at: 0,
            last_error: None,
            next_check_at: 0,
            deployment: None,
        }
    }
    #[test]
    fn default_interval_and_validation() {
        assert_eq!(Settings::default().interval_seconds, 300);
        for invalid in [0, 59, 61, 3601] {
            assert!(
                Settings {
                    interval_seconds: invalid
                }
                .validate("http://localhost:5175")
                .is_err()
            );
        }
        assert!(
            Settings {
                interval_seconds: 60
            }
            .validate("http://localhost:5175")
            .is_ok()
        );
        assert!(valid_branch("feature/new-ui"));
        assert!(!valid_branch("../main"));
        assert!(!valid_branch("main.lock"));
        assert_eq!(
            commit_path("team/demo", "feature/new-ui").unwrap(),
            "/repos/team/demo/commits/feature%2Fnew-ui"
        );
    }
    #[tokio::test]
    async fn snapshots_changes_and_errors_survive_restart_without_duplicate_events() {
        let (app, dir) = crate::tests::app(Some(crate::tests::config()));
        let mut store = Store {
            watches: vec![watch(42)],
            changes: vec![],
            deployments: vec![],
            environment: HashMap::new(),
        };
        record(&app, &mut store, "watch-42", Ok("a".repeat(40)), 300).unwrap();
        assert!(store.changes.is_empty());
        record(&app, &mut store, "watch-42", Ok("b".repeat(40)), 300).unwrap();
        record(&app, &mut store, "watch-42", Ok("b".repeat(40)), 300).unwrap();
        assert_eq!(store.changes.len(), 1);
        record(&app, &mut store, "watch-42", Err(unauthorized()), 300).unwrap();
        let restored = load(dir.path()).unwrap();
        assert_eq!(restored.changes.len(), 1);
        assert_eq!(restored.watches[0].last_sha, "b".repeat(40));
        assert!(restored.watches[0].last_error.is_some());
        assert!(restored.watches[0].next_check_at > now());
    }
    #[tokio::test]
    async fn monitoring_is_private_and_stop_requires_owner_and_origin() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;
        let (url, server) = crate::tests::mock_server().await;
        let (mut app, _dir) = crate::tests::app(Some(crate::tests::config()));
        Arc::get_mut(&mut app.inner).unwrap().api_base = url;
        app.inner.sessions.lock().await.insert(
            "session".into(),
            Session {
                token: "user-only-token".into(),
                login: "alice".into(),
                user_id: 42,
                expires: Instant::now() + Duration::from_secs(600),
            },
        );
        app.inner.monitoring.lock().await.watches = vec![watch(42), watch(99)];
        let router = router(app);
        let _server = server;
        let res = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/watches")
                    .header(header::COOKIE, "actions_session=session")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let value: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(value["watches"].as_array().unwrap().len(), 1);
        for (id, origin, status) in [
            ("watch-42", "https://attacker.test", 403),
            ("watch-99", "http://localhost:5175", 404),
            ("watch-42", "http://localhost:5175", 200),
        ] {
            let res = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("DELETE")
                        .uri(format!("/api/github/watches/{id}"))
                        .header(header::COOKIE, "actions_session=session")
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status().as_u16(), status);
        }
    }
    #[tokio::test]
    async fn worker_uses_scoped_installation_tokens_and_respects_due_times_without_user_sessions() {
        use jsonwebtoken::{DecodingKey, Validation, decode};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let revision = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let r = revision.clone();
        let c = calls.clone();
        let mock=Router::new()
            .route("/app/installations/12/access_tokens",post(move |headers:HeaderMap,Json(body):Json<Value>| {
                let c=c.clone(); async move {
                    let jwt=headers[header::AUTHORIZATION].to_str().unwrap().strip_prefix("Bearer ").unwrap();
                    let key=DecodingKey::from_rsa_pem(include_bytes!("../tests/fixtures/test-app-public.pem")).unwrap();
                    let claims=decode::<Value>(jwt,&key,&Validation::new(Algorithm::RS256)).unwrap();
                    assert_eq!(claims.claims["iss"],"Iv1.test");
                    assert_eq!(body["repository_ids"],json!([1]));
                    assert_eq!(body["permissions"],json!({"contents":"read"}));
                    c.fetch_add(1,Ordering::SeqCst);
                    Json(json!({"token":"scoped-installation-token"}))
                }
            }))
            .route("/repos/team/demo/commits/main",get(move |headers:HeaderMap| {let r=r.clone();async move {
                assert_eq!(headers[header::AUTHORIZATION],"Bearer scoped-installation-token");
                if r.load(Ordering::SeqCst)==2 {return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"error":"offline"})));}
                (StatusCode::OK,Json(json!({"sha":if r.load(Ordering::SeqCst)==0 {"a".repeat(40)} else {"b".repeat(40)}})))
            }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
        let mut config = crate::tests::config();
        config.pem = include_str!("../tests/fixtures/test-app-key.pem").into();
        let (mut app, dir) = crate::tests::app(Some(config));
        Arc::get_mut(&mut app.inner).unwrap().api_base = url;
        app.inner.monitoring.lock().await.watches = vec![watch(42)];
        poll_once(&app).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        poll_once(&app).await.unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "must skip until the configured interval"
        );
        revision.store(1, Ordering::SeqCst);
        app.inner.monitoring.lock().await.watches[0].next_check_at = 0;
        poll_once(&app).await.unwrap();
        assert_eq!(load(dir.path()).unwrap().changes.len(), 1);
        // Recreate the in-memory store from disk, then inspect the same head again.
        *app.inner.monitoring.lock().await = load(dir.path()).unwrap();
        app.inner.monitoring.lock().await.watches[0].next_check_at = 0;
        poll_once(&app).await.unwrap();
        assert_eq!(load(dir.path()).unwrap().changes.len(), 1);
        revision.store(2, Ordering::SeqCst);
        app.inner.monitoring.lock().await.watches[0].next_check_at = 0;
        poll_once(&app).await.unwrap();
        let stored = load(dir.path()).unwrap();
        assert_eq!(stored.watches[0].last_sha, "b".repeat(40));
        assert!(stored.watches[0].last_error.is_some());
        assert_eq!(stored.changes.len(), 1);
        assert!(app.inner.sessions.lock().await.is_empty());
        server.abort();
    }
    #[tokio::test]
    async fn registering_a_branch_checks_permissions_and_is_idempotent() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;
        let (url, server) = crate::tests::mock_server().await;
        let (mut app, dir) = crate::tests::app(Some(crate::tests::config()));
        Arc::get_mut(&mut app.inner).unwrap().api_base = url;
        app.inner.sessions.lock().await.insert(
            "session".into(),
            Session {
                token: "user-only-token".into(),
                login: "alice".into(),
                user_id: 42,
                expires: Instant::now() + Duration::from_secs(600),
            },
        );
        let router = router(app);
        for (repo_id, installation_id, expected) in
            [(1, 999, 403), (999, 12, 403), (1, 12, 200), (1, 12, 200)]
        {
            let req=Request::builder().method("POST").uri("/api/github/watches").header(header::COOKIE,"actions_session=session").header(header::ORIGIN,"http://localhost:5175").header(header::CONTENT_TYPE,"application/json").body(Body::from(json!({"repository_id":repo_id,"installation_id":installation_id,"branch":"develop"}).to_string())).unwrap();
            let res = router.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status().as_u16(), expected);
            if expected == 200 {
                let value: Value =
                    serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap())
                        .unwrap();
                assert_eq!(value["watch"]["last_sha"], "a".repeat(40));
            }
        }
        let store = load(dir.path()).unwrap();
        assert_eq!(store.watches.len(), 1);
        assert!(store.changes.is_empty());
        server.abort();
    }
    #[tokio::test]
    async fn detected_commit_queues_one_deployment_and_preserves_options_on_disk() {
        let (app, dir) = crate::tests::app(Some(crate::tests::config()));
        let mut w = watch(42);
        w.deployment = Some(deployments::Options {
            directory: "./".into(),
            dockerfile: "Dockerfile".into(),
            port: 3000,
            image: None,
            volumes: vec![],
            networks: vec![],
        });
        let mut store = Store {
            watches: vec![w],
            ..Default::default()
        };
        record(&app, &mut store, "watch-42", Ok("b".repeat(40)), 60).unwrap();
        record(&app, &mut store, "watch-42", Ok("b".repeat(40)), 60).unwrap();
        let loaded = load(dir.path()).unwrap();
        assert_eq!(loaded.deployments.len(), 1);
        assert_eq!(loaded.deployments[0].status, "queued");
        assert_eq!(loaded.deployments[0].sha, "b".repeat(40));
        assert_eq!(loaded.deployments[0].options.port, 3000);
    }
}
