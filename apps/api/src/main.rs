mod admin;
mod analytics;
mod database;
mod deployments;
mod gateway;
mod github_sessions;
mod monitoring;
mod pipeline;
mod projects;
mod resources;
mod retention;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

#[derive(Clone)]
struct App {
    inner: Arc<Inner>,
}
struct Inner {
    admin: Mutex<admin::Access>,
    config: RwLock<Option<Config>>,
    pending: Mutex<HashMap<String, Flow>>,
    sessions: Mutex<HashMap<String, Session>>,
    setup_lock: Mutex<()>,
    resources_lock: Mutex<()>,
    maintenance: RwLock<()>,
    data: PathBuf,
    origin: String,
    secure: bool,
    setup_key: String,
    instance_id: String,
    http: reqwest::Client,
    api_base: String,
    github_base: String,
    monitoring: Mutex<monitoring::Store>,
    analytics: Mutex<analytics::Store>,
    analytics_write: Mutex<()>,
    gateways: Mutex<HashMap<String, tokio::task::AbortHandle>>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Config {
    id: u64,
    slug: String,
    client_id: String,
    client_secret: String,
    pem: String,
    #[serde(default)]
    webhook_secret: Option<String>,
    #[serde(default)]
    detection: monitoring::Settings,
}
struct Flow {
    return_to: String,
    kind: &'static str,
    browser: String,
    expires: Instant,
    verifier: String,
    detection: Option<monitoring::Settings>,
}
#[derive(Clone)]
struct Session {
    token: String,
    expires: Instant,
    login: String,
    user_id: u64,
}
#[derive(Debug)]
struct Error(StatusCode, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
type Result<T> = std::result::Result<T, Error>;
fn bad(message: &'static str) -> Error {
    Error(StatusCode::BAD_REQUEST, message)
}
fn unauthorized() -> Error {
    Error(
        StatusCode::UNAUTHORIZED,
        "La sesión expiró. Conecta GitHub de nuevo.",
    )
}
fn internal() -> Error {
    Error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "No se pudo completar la operación. Revisa la configuración del servidor.",
    )
}
fn random() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|item| {
            let (k, v) = item.trim().split_once('=')?;
            (k == name).then(|| v.to_owned())
        })
}
fn set_cookie(app: &App, name: &str, value: &str, age: u64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}",
        if app.inner.secure { "; Secure" } else { "" }
    ))
    .unwrap()
}
fn same_origin(app: &App, headers: &HeaderMap) -> Result<()> {
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(&app.inner.origin) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Origen de solicitud no permitido.",
        ));
    }
    Ok(())
}
fn origin(raw: &str) -> std::result::Result<String, String> {
    let u = url::Url::parse(raw).map_err(|_| "ACTIONS_PUBLIC_URL debe ser una URL válida.")?;
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (u.scheme() != "https" && !(local && u.scheme() == "http"))
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.path() != "/"
    {
        return Err("Usa un origen HTTPS sin ruta, credenciales ni parámetros; HTTP solo se permite en localhost.".into());
    }
    Ok(u.origin().ascii_serialization())
}
fn private_file(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", random()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(text)?;
        file.sync_all()?;
        // Atomically publish a complete file without replacing existing credentials.
        fs::hard_link(&temporary, path)?;
        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    result
}
fn load_config(data: &Path) -> std::result::Result<Option<Config>, Box<dyn std::error::Error>> {
    let path = data.join("github.json");
    if !path.exists() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}
impl App {
    fn new(data: PathBuf, origin: String, setup_key: String, config: Option<Config>) -> Self {
        let instance_id = resources::load_installation_id(&data)
            .expect("No se pudo cargar la identidad de instalación");
        Self {
            inner: Arc::new(Inner {
                secure: origin.starts_with("https:"),
                origin,
                data,
                setup_key,
                instance_id,
                admin: Mutex::new(admin::Access::default()),
                config: RwLock::new(config),
                pending: Mutex::new(HashMap::new()),
                sessions: Mutex::new(HashMap::new()),
                setup_lock: Mutex::new(()),
                resources_lock: Mutex::new(()),
                maintenance: RwLock::new(()),
                http: reqwest::Client::builder()
                    .timeout(Duration::from_secs(20))
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent("Actions-self-hosted")
                    .build()
                    .unwrap(),
                api_base: "https://api.github.com".into(),
                github_base: "https://github.com".into(),
                monitoring: Mutex::new(monitoring::Store::default()),
                analytics: Mutex::new(analytics::Store::default()),
                analytics_write: Mutex::new(()),
                gateways: Mutex::new(HashMap::new()),
            }),
        }
    }
    async fn config(&self) -> Result<Config> {
        self.inner.config.read().await.clone().ok_or(Error(
            StatusCode::CONFLICT,
            "El administrador todavía no configuró GitHub.",
        ))
    }
    async fn new_flow(&self, kind: &'static str) -> Result<(String, String, String)> {
        let mut pending = self.inner.pending.lock().await;
        pending.retain(|_, f| f.expires > Instant::now());
        if pending.len() >= 1000 {
            return Err(Error(
                StatusCode::TOO_MANY_REQUESTS,
                "Demasiadas conexiones pendientes. Inténtalo más tarde.",
            ));
        }
        let state = random();
        let browser = random();
        let verifier = random();
        pending.insert(
            state.clone(),
            Flow {
                return_to: "/".into(),
                kind,
                detection: None,
                browser: browser.clone(),
                verifier: verifier.clone(),
                expires: Instant::now() + Duration::from_secs(600),
            },
        );
        Ok((state, browser, verifier))
    }
    async fn consume(&self, state: &str, browser: Option<String>, kind: &str) -> Result<Flow> {
        let mut pending = self.inner.pending.lock().await;
        let valid = pending.get(state).is_some_and(|f| {
            f.kind == kind && f.expires > Instant::now() && browser.as_deref() == Some(&f.browser)
        });
        if !valid {
            return Err(bad(
                "La autorización caducó o no corresponde a este navegador. Reinicia el flujo.",
            ));
        }
        Ok(pending.remove(state).unwrap())
    }
    async fn session(&self, headers: &HeaderMap) -> Result<(String, Session)> {
        let id = cookie(headers, "actions_session").ok_or_else(unauthorized)?;
        let mut sessions = self.inner.sessions.lock().await;
        sessions.retain(|_, s| s.expires > Instant::now());
        if let Some(session) = sessions.get(&id).cloned() {
            return Ok((id, session));
        }
        let session = github_sessions::load(self, &id)?.ok_or_else(unauthorized)?;
        sessions.insert(id.clone(), session.clone());
        Ok((id, session))
    }
    async fn invalidate_session(&self, id: &str) -> Result<()> {
        github_sessions::revoke(self, id)?;
        self.inner.sessions.lock().await.remove(id);
        Ok(())
    }
    async fn github(&self, path: &str, token: &str) -> Result<Value> {
        self.decode(
            self.inner
                .http
                .get(format!("{}{path}", self.inner.api_base))
                .bearer_auth(token)
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|_| {
                    Error(
                        StatusCode::BAD_GATEWAY,
                        "No se pudo contactar con GitHub. Inténtalo de nuevo.",
                    )
                })?,
        )
        .await
    }
    async fn decode(&self, res: reqwest::Response) -> Result<Value> {
        match res.status().as_u16() {
            200..=299 => res.json().await.map_err(|_| {
                Error(
                    StatusCode::BAD_GATEWAY,
                    "GitHub devolvió una respuesta inesperada.",
                )
            }),
            401 => Err(unauthorized()),
            403 | 429 => Err(Error(
                StatusCode::FORBIDDEN,
                "GitHub limitó la solicitud o requiere permisos adicionales. Revisa la instalación y vuelve a intentar.",
            )),
            _ => Err(Error(
                StatusCode::BAD_GATEWAY,
                "GitHub no pudo completar la solicitud. Inténtalo de nuevo.",
            )),
        }
    }
    async fn pages(&self, path: &str, key: &str, token: &str) -> Result<Vec<Value>> {
        let mut items = vec![];
        for page in 1..=100 {
            let value = self
                .github(&format!("{path}?per_page=100&page={page}"), token)
                .await?;
            let rows = value[key].as_array().ok_or(Error(
                StatusCode::BAD_GATEWAY,
                "GitHub devolvió una lista inesperada.",
            ))?;
            items.extend(rows.iter().cloned());
            if rows.len() < 100 {
                return Ok(items);
            }
        }
        Err(Error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Esta cuenta tiene demasiados repositorios. Limita los repositorios autorizados para esta instalación.",
        ))
    }
}
async fn status(State(app): State<App>, headers: HeaderMap) -> Json<Value> {
    let config = app.inner.config.read().await;
    let user = app
        .session(&headers)
        .await
        .ok()
        .map(|(_, s)| json!({"login":s.login}));
    Json(
        json!({"admin_authenticated":admin::authenticated(&app,&headers).await,"configured":config.is_some(),"public_url":app.inner.origin,"app_slug":config.as_ref().map(|c| &c.slug),"user":user,"detection":config.as_ref().map(|c| &c.detection).unwrap_or(&monitoring::Settings::default())}),
    )
}
#[derive(Deserialize)]
struct Setup {
    name: String,
    #[serde(default)]
    organization: String,
    #[serde(default)]
    detection: monitoring::Settings,
}
async fn setup(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Setup>,
) -> Result<Response> {
    same_origin(&app, &headers)?;
    let supplied = headers
        .get("x-setup-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let expected = Sha256::digest(app.inner.setup_key.as_bytes());
    let actual = Sha256::digest(supplied.as_bytes());
    if !bool::from(expected.ct_eq(&actual)) && !admin::authenticated(&app, &headers).await {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "La clave de instalación no es válida.",
        ));
    }
    if app.inner.config.read().await.is_some() {
        return Err(Error(
            StatusCode::CONFLICT,
            "GitHub ya está configurado en esta instalación.",
        ));
    }
    let name = body.name.trim();
    if name.len() < 3 || name.len() > 80 {
        return Err(bad("El nombre debe tener entre 3 y 80 caracteres."));
    }
    let org = body.organization.trim();
    if !org.is_empty()
        && (!org.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || org.len() > 39)
    {
        return Err(bad("El identificador de la organización no es válido."));
    }
    body.detection.validate(&app.inner.origin)?;
    let (state, browser, _) = app.new_flow("setup").await?;
    app.inner
        .pending
        .lock()
        .await
        .get_mut(&state)
        .unwrap()
        .detection = Some(body.detection.clone());
    let action = if org.is_empty() {
        format!("{}/settings/apps/new?state={state}", app.inner.github_base)
    } else {
        format!(
            "{}/organizations/{org}/settings/apps/new?state={state}",
            app.inner.github_base
        )
    };
    let base = &app.inner.origin;
    let manifest = json!({"name":name,"url":base,"redirect_url":format!("{base}/api/github/setup/callback"),"callback_urls":[format!("{base}/api/github/callback")],"setup_url":format!("{base}/api/github/connect"),"setup_on_update":true,"public":true,"request_oauth_on_install":false,"default_permissions":{"contents":"read","metadata":"read"},"default_events":[]});
    Ok((
        [(
            header::SET_COOKIE,
            set_cookie(&app, "actions_setup", &browser, 600),
        )],
        Json(json!({"action":action,"manifest":manifest})),
    )
        .into_response())
}
#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}
fn code(q: &Callback) -> Result<(&str, &str)> {
    if q.error.is_some() {
        return Err(bad(
            "La autorización fue cancelada. Puedes volver a conectar GitHub.",
        ));
    }
    let code = q
        .code
        .as_deref()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 512
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .ok_or(bad("Falta un código de GitHub válido."))?;
    let state = q
        .state
        .as_deref()
        .ok_or(bad("Falta el estado de la autorización."))?;
    Ok((code, state))
}
async fn setup_callback(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Response {
    match complete_setup(&app, &headers, q).await {
        Ok(r) => r,
        Err(_) => Redirect::to("/?github_error=setup").into_response(),
    }
}
async fn complete_setup(app: &App, headers: &HeaderMap, q: Callback) -> Result<Response> {
    let (code, state) = code(&q)?;
    let flow = app
        .consume(state, cookie(headers, "actions_setup"), "setup")
        .await?;
    let _lock = app.inner.setup_lock.lock().await;
    if app.inner.config.read().await.is_some() {
        return Err(bad("GitHub ya está configurado."));
    }
    let response = app
        .inner
        .http
        .post(format!(
            "{}/app-manifests/{code}/conversions",
            app.inner.api_base
        ))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| internal())?;
    let mut config: Config =
        serde_json::from_value(app.decode(response).await?).map_err(|_| internal())?;
    if config.client_secret.is_empty()
        || config.pem.is_empty()
        || config.client_id.is_empty()
        || config.slug.is_empty()
        || !config
            .slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(internal());
    }
    config.detection = flow.detection.unwrap_or_default();
    let path = app.inner.data.join("github.json");
    // create_new prevents replacement; publish to memory only after the durable secret write succeeds.
    if private_file(
        &path,
        &serde_json::to_vec_pretty(&config).map_err(|_| internal())?,
    )
    .is_err()
    {
        return Err(internal());
    }
    *app.inner.config.write().await = Some(config);
    app.inner
        .pending
        .lock()
        .await
        .retain(|_, f| f.kind != "setup");
    Ok((
        [(header::SET_COOKIE, set_cookie(app, "actions_setup", "", 0))],
        Redirect::to("/?github_setup=complete"),
    )
        .into_response())
}
#[derive(Deserialize, Default)]
struct ConnectQuery {
    return_to: Option<String>,
}
fn connection_return(app: &App, candidate: &str) -> Option<String> {
    // Resolve with the browser URL parser and require the exact application origin.
    let base = url::Url::parse(&app.inner.origin).ok()?;
    let url = base.join(candidate).ok()?;
    if url.origin() != base.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path().starts_with("/api/")
    {
        return None;
    }
    Some(format!(
        "{}{}{}",
        url.path(),
        url.query().map(|q| format!("?{q}")).unwrap_or_default(),
        url.fragment().map(|q| format!("#{q}")).unwrap_or_default()
    ))
}
async fn connect(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<ConnectQuery>,
) -> Result<Response> {
    let config = app.config().await?;
    let (state, browser, verifier) = app.new_flow("oauth").await?;
    let return_to = q
        .return_to
        .as_deref()
        .and_then(|v| connection_return(&app, v))
        .or_else(|| {
            headers
                .get(header::REFERER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| connection_return(&app, v))
        })
        .unwrap_or_else(|| "/".into());
    if let Some(flow) = app.inner.pending.lock().await.get_mut(&state) {
        flow.return_to = return_to;
    }
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url =
        url::Url::parse(&format!("{}/login/oauth/authorize", app.inner.github_base)).unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", config.client_id.as_str()),
        (
            "redirect_uri",
            &format!("{}/api/github/callback", app.inner.origin),
        ),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    Ok((
        [(
            header::SET_COOKIE,
            set_cookie(&app, "actions_oauth", &browser, 600),
        )],
        Redirect::to(url.as_str()),
    )
        .into_response())
}
async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Response {
    match complete_oauth(&app, &headers, q).await {
        Ok(r) => r,
        Err(_) => Redirect::to("/?github_error=authorization").into_response(),
    }
}
async fn complete_oauth(app: &App, headers: &HeaderMap, q: Callback) -> Result<Response> {
    let (code, state) = code(&q)?;
    let flow = app
        .consume(state, cookie(headers, "actions_oauth"), "oauth")
        .await?;
    let config = app.config().await?;
    let value = app
        .decode(
            app.inner
                .http
                .post(format!(
                    "{}/login/oauth/access_token",
                    app.inner.github_base
                ))
                .header("Accept", "application/json")
                .form(&[
                    ("client_id", config.client_id.as_str()),
                    ("client_secret", config.client_secret.as_str()),
                    ("code", code),
                    (
                        "redirect_uri",
                        &format!("{}/api/github/callback", app.inner.origin),
                    ),
                    ("code_verifier", &flow.verifier),
                ])
                .send()
                .await
                .map_err(|_| internal())?,
        )
        .await?;
    let token = value["access_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or(bad("GitHub no autorizó la conexión."))?
        .to_owned();
    let user = app.github("/user", &token).await?;
    let login = user["login"].as_str().ok_or(internal())?.to_owned();
    let age = value["expires_in"].as_u64().unwrap_or(28800).min(28800);
    let id = random();
    let session = Session {
        token,
        login,
        user_id: user["id"].as_u64().ok_or_else(internal)?,
        expires: Instant::now() + Duration::from_secs(age),
    };
    {
        let mut sessions = app.inner.sessions.lock().await;
        sessions.retain(|_, s| s.expires > Instant::now());
    }
    if app.inner.sessions.lock().await.len() >= 10000 {
        return Err(Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "La instalación alcanzó su límite de sesiones.",
        ));
    }
    if let Some(previous) = cookie(headers, "actions_session") {
        app.invalidate_session(&previous).await?;
    }
    github_sessions::save(app, &id, &session, age)?;
    app.inner.sessions.lock().await.insert(id.clone(), session);
    let mut response = Redirect::to(&flow.return_to).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        set_cookie(app, "actions_session", &id, age),
    );
    response
        .headers_mut()
        .append(header::SET_COOKIE, set_cookie(app, "actions_oauth", "", 0));
    Ok(response)
}
async fn disconnect(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    same_origin(&app, &headers)?;
    if let Some(id) = cookie(&headers, "actions_session") {
        app.invalidate_session(&id).await?;
    }
    Ok((
        [(
            header::SET_COOKIE,
            set_cookie(&app, "actions_session", "", 0),
        )],
        Json(json!({"ok":true})),
    )
        .into_response())
}
async fn repositories(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let (id, session) = app.session(&headers).await?;
    let config = app.config().await?;
    let result = async {
        let installations = app.pages("/user/installations","installations",&session.token).await?;
        let mut repos = HashMap::new(); let mut accounts = vec![];
        for installation in installations {
            if installation["app_id"].as_u64() != Some(config.id) || !installation["suspended_at"].is_null() { continue; }
            let Some(installation_id) = installation["id"].as_u64() else { continue; };
            let login = installation["account"]["login"].as_str().unwrap_or("");
            accounts.push(login.to_owned());
            for repo in app.pages(&format!("/user/installations/{installation_id}/repositories"),"repositories",&session.token).await? {
                let Some(repo_id) = repo["id"].as_u64() else { continue; };
                repos.insert(repo_id,json!({"id":repo_id,"installation_id":installation_id,"name":repo["name"],"full_name":repo["full_name"],"owner":repo["owner"]["login"],"private":repo["private"],"default_branch":repo["default_branch"],"html_url":repo["html_url"],"archived":repo["archived"]}));
            }
        }
        let mut repos:Vec<_> = repos.into_values().collect();
        repos.sort_by_key(|r| r["full_name"].as_str().unwrap_or("").to_lowercase());
        accounts.sort(); accounts.dedup();
        Ok(Json(json!({"repositories":repos,"accounts":accounts,"login":session.login,"install_url":format!("https://github.com/apps/{}/installations/new",config.slug)})))
    }.await;
    if matches!(&result, Err(Error(StatusCode::UNAUTHORIZED, _))) {
        app.invalidate_session(&id).await?;
    }
    result
}
fn router(app: App) -> Router {
    Router::new()
        .route("/api/auth/status", get(admin::status))
        .route("/api/auth/unlock", post(admin::unlock))
        .route("/api/auth/setup", post(admin::setup))
        .route("/api/auth/login", post(admin::login))
        .route("/api/auth/logout", post(admin::logout))
        .route("/api/health", get(|| async { Json(json!({"ok":true})) }))
        .route("/api/github/status", get(status))
        .route("/api/github/setup", post(setup))
        .route("/api/github/setup/callback", get(setup_callback))
        .route("/api/github/connect", get(connect))
        .route("/api/github/callback", get(callback))
        .route("/api/github/disconnect", post(disconnect))
        .route("/api/github/repositories", get(repositories))
        .route(
            "/api/github/watches",
            get(monitoring::list).post(monitoring::register),
        )
        .route(
            "/api/github/watches/{id}",
            axum::routing::delete(monitoring::remove),
        )
        .route("/api/projects", get(projects::list))
        .route(
            "/api/projects/{id}/resources",
            get(resources::inventory).post(resources::create),
        )
        .route("/api/projects/{id}/container", post(resources::configure))
        .route(
            "/api/projects/{id}/retention",
            get(retention::get).post(retention::save),
        )
        .route(
            "/api/projects/{id}/retention/cleanup",
            post(retention::clean),
        )
        .route("/api/projects/{id}/analytics", get(analytics::report))
        .route(
            "/api/projects/{id}/environment",
            get(projects::environment).post(projects::save_environment),
        )
        .route(
            "/api/projects/{id}/environment/{key}",
            axum::routing::delete(projects::delete_environment),
        )
        .route("/api/deployments", get(deployments::list))
        .route("/api/deployments/{id}/retry", post(deployments::retry))
        .route(
            "/api/deployments/{id}/rollback",
            post(deployments::rollback),
        )
        .route("/api/deployments/{id}/logs", get(deployments::runtime_logs))
        .layer(DefaultBodyLimit::max(16384))
        .layer(axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| async move {
                let mut res = next.run(request).await;
                res.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                res.headers_mut().insert(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                );
                res.headers_mut().insert(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
                res
            },
        ))
        .with_state(app)
}
#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 3 && args[0] == "database" && args[1] == "backup" {
        let data =
            PathBuf::from(std::env::var("ACTIONS_DATA_DIR").unwrap_or(".actions-data".into()));
        database::backup(&data, Path::new(&args[2])).map_err(|e| e.to_string())?;
        println!("Copia SQLite creada.");
        return Ok(());
    }
    if !args.is_empty() {
        if args == ["admin", "initial-password"] {
            let data =
                PathBuf::from(std::env::var("ACTIONS_DATA_DIR").unwrap_or(".actions-data".into()));
            if database::admin_load(&data)
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err("El administrador ya está configurado; la contraseña inicial está deshabilitada.".into());
            }
            println!(
                "{}",
                fs::read_to_string(data.join("initial-admin-password"))?.trim()
            );
            return Ok(());
        }
        if args == ["admin", "reset-password"] {
            let data =
                PathBuf::from(std::env::var("ACTIONS_DATA_DIR").unwrap_or(".actions-data".into()));
            let mut password = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut password)?;
            admin::reset_password(&data, password.trim_end_matches(['\r', '\n']).into()).await?;
            println!(
                "Contraseña actualizada. Reinicia Actions para cerrar las sesiones anteriores."
            );
            return Ok(());
        }
        return Err(
            "Uso: actions-api [admin initial-password | admin reset-password < contraseña]".into(),
        );
    }
    let public =
        origin(&std::env::var("ACTIONS_PUBLIC_URL").unwrap_or("http://localhost:5175".into()))?;
    let data = PathBuf::from(std::env::var("ACTIONS_DATA_DIR").unwrap_or(".actions-data".into()));
    fs::create_dir_all(&data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700))?;
    }
    let config = load_config(&data)?;
    let key_path = data.join("setup-key");
    if !key_path.exists() {
        private_file(&key_path, random().as_bytes())?;
    }
    let setup_key = fs::read_to_string(&key_path)?.trim().to_owned();
    if setup_key.len() < 32 {
        return Err("La clave de instalación debe tener al menos 32 caracteres.".into());
    }
    resources::load_installation_id(&data)?;
    let state = App::new(data.clone(), public.clone(), setup_key, config);
    *state.inner.admin.lock().await = admin::load(&data)?;
    *state.inner.monitoring.lock().await = monitoring::load(&data)?;
    *state.inner.analytics.lock().await = analytics::load(&data)?;
    deployments::recover(&state).await?;
    gateway::recover(&state).await?;
    let (stop_analytics, analytics_stopped) = tokio::sync::oneshot::channel();
    let analytics_writer = tokio::spawn(analytics::writer(state.clone(), analytics_stopped));
    let poller = tokio::spawn(monitoring::run(state.clone()));
    let deployer = tokio::spawn(deployments::run(state.clone()));
    let cleaner = tokio::spawn(retention::worker(state.clone()));
    let address = std::env::var("ACTIONS_BIND").unwrap_or("127.0.0.1:3001".into());
    let web = std::env::var("ACTIONS_WEB_DIR").unwrap_or("apps/web/dist".into());
    let app = router(state.clone()).fallback_service(
        tower_http::services::ServeDir::new(&web).not_found_service(
            tower_http::services::ServeFile::new(format!("{web}/index.html")),
        ),
    );
    let app = admin::protect(state.clone(), app);
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("Actions API en {address}; origen público: {public}");
    println!(
        "La clave de instalación está en {}. No la compartas con los usuarios.",
        key_path.display()
    );
    if data.join("initial-admin-password").exists() {
        println!(
            "Desbloquea Actions con la contraseña inicial. Ejecuta: actions-api admin initial-password"
        );
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            #[cfg(unix)]
            {
                let mut terminate =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .expect("No se pudo registrar SIGTERM");
                tokio::select! { _=tokio::signal::ctrl_c()=>{}, _=terminate.recv()=>{} }
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    poller.abort();
    deployer.abort();
    cleaner.abort();
    for (_, handle) in state.inner.gateways.lock().await.drain() {
        handle.abort();
    }
    let _ = stop_analytics.send(());
    let _ = analytics_writer.await;
    analytics::flush(&state).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    pub(super) fn config() -> Config {
        Config {
            id: 7,
            slug: "actions-test".into(),
            client_id: "Iv1.test".into(),
            client_secret: "server-only-secret".into(),
            pem: "private-key".into(),
            webhook_secret: Some("webhook-secret".into()),
            detection: monitoring::Settings::default(),
        }
    }
    pub(super) fn app(config: Option<Config>) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (
            App::new(
                dir.path().into(),
                "http://localhost:5175".into(),
                "k".repeat(64),
                config,
            ),
            dir,
        )
    }
    async fn body(res: Response) -> Value {
        serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 1024).await.unwrap()).unwrap()
    }
    fn setup_request(key: &str, origin: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/api/github/setup")
            .header("origin", origin)
            .header("x-setup-key", key)
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"name":"Actions test","organization":"my-team"}"#,
            ))
            .unwrap()
    }
    #[test]
    fn origin_rejects_untrusted_and_non_https_production_urls() {
        for url in [
            "http://example.com",
            "https://example.com/path",
            "https://user:secret@example.com",
            "https://example.com/?x=1",
            "ftp://localhost",
        ] {
            assert!(origin(url).is_err(), "{url}");
        }
        assert_eq!(
            origin("https://actions.example.com/").unwrap(),
            "https://actions.example.com"
        );
        assert!(origin("http://localhost:5175").is_ok());
    }
    #[tokio::test]
    async fn setup_requires_admin_key_and_same_origin_and_cannot_reconfigure() {
        let (app, _dir) = app(None);
        let router = router(app.clone());
        assert_eq!(
            router
                .clone()
                .oneshot(setup_request("wrong", "http://localhost:5175"))
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            router
                .clone()
                .oneshot(setup_request(&"k".repeat(64), "https://attacker.example"))
                .await
                .unwrap()
                .status(),
            403
        );
        let res = router
            .clone()
            .oneshot(setup_request(&"k".repeat(64), "http://localhost:5175"))
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert!(
            res.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("HttpOnly; SameSite=Lax")
        );
        let data = body(res).await;
        assert!(
            data["action"]
                .as_str()
                .unwrap()
                .starts_with("https://github.com/organizations/my-team/settings/apps/new?state=")
        );
        assert_eq!(data["manifest"]["default_permissions"]["contents"], "read");
        assert!(data["manifest"].get("hook_attributes").is_none());
        assert!(!data.to_string().contains("client_secret"));
        *app.inner.config.write().await = Some(config());
        assert_eq!(
            router
                .oneshot(setup_request(&"k".repeat(64), "http://localhost:5175"))
                .await
                .unwrap()
                .status(),
            409
        );
    }
    #[tokio::test]
    async fn states_are_bound_to_browser_purpose_expiry_and_single_use() {
        let (app, _dir) = app(None);
        let (state, cookie, _) = app.new_flow("setup").await.unwrap();
        assert!(
            app.consume(&state, Some("attacker".into()), "setup")
                .await
                .is_err()
        );
        assert!(
            app.consume(&state, Some(cookie.clone()), "oauth")
                .await
                .is_err()
        );
        assert!(
            app.consume(&state, Some(cookie.clone()), "setup")
                .await
                .is_ok()
        );
        assert!(app.consume(&state, Some(cookie), "setup").await.is_err());
        let (state, cookie, _) = app.new_flow("oauth").await.unwrap();
        app.inner
            .pending
            .lock()
            .await
            .get_mut(&state)
            .unwrap()
            .expires = Instant::now() - Duration::from_secs(1);
        assert!(app.consume(&state, Some(cookie), "oauth").await.is_err());
    }
    #[tokio::test]
    async fn status_never_discloses_credentials_and_unauthenticated_users_cannot_list() {
        let (app, _dir) = app(Some(config()));
        let router = router(app);
        let data = body(
            router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/github/status")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(data["configured"], true);
        assert_eq!(data["app_slug"], "actions-test");
        for secret in [
            "server-only-secret",
            "private-key",
            "webhook-secret",
            "client_secret",
        ] {
            assert!(!data.to_string().contains(secret));
        }
        assert_eq!(
            router
                .oneshot(
                    Request::builder()
                        .uri("/api/github/repositories")
                        .body(Body::empty())
                        .unwrap()
                )
                .await
                .unwrap()
                .status(),
            401
        );
    }
    pub(super) async fn mock_server() -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/user",get(|| async {Json(json!({"login":"alice","id":42}))}))
            .route("/login/oauth/access_token",post(|axum::Form(form): axum::Form<HashMap<String,String>>| async move {
                assert_eq!(form.get("client_secret").unwrap(),"server-only-secret");
                assert_eq!(form.get("code_verifier").unwrap().len(),64);
                Json(json!({"access_token":"user-only-token","expires_in":3600}))
            }))
            .route("/app-manifests/validcode/conversions",post(|| async {Json(serde_json::to_value(config()).unwrap())}))
            .route("/user/installations",get(|Query(q):Query<HashMap<String,String>>| async move {
                let list = if q["page"] == "1" { (0..100).map(|i| if i == 0 { json!({"id":12,"app_id":7,"suspended_at":null,"account":{"login":"team"}}) } else {json!({"id":100+i,"app_id":99,"suspended_at":null})}).collect::<Vec<_>>() } else {vec![]};
                Json(json!({"installations":list}))
            }))
            .route("/repos/team/demo/commits/develop",get(|headers:HeaderMap| async move {assert_eq!(headers[header::AUTHORIZATION],"Bearer user-only-token");Json(json!({"sha":"a".repeat(40)}))}))
            .route("/user/installations/12/repositories",get(|headers:HeaderMap| async move {
                assert_eq!(headers[header::AUTHORIZATION],"Bearer user-only-token");
                Json(json!({"repositories":[{"id":1,"name":"demo","full_name":"team/demo","owner":{"login":"team"},"private":true,"default_branch":"develop","html_url":"https://github.com/team/demo","archived":false}]}))
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        (address, task)
    }
    #[tokio::test]
    async fn manifest_callback_persists_server_secrets_only_after_valid_state() {
        let (url, task) = mock_server().await;
        let (mut app, dir) = app(None);
        Arc::get_mut(&mut app.inner).unwrap().api_base = url;
        let (state, browser, _) = app.new_flow("setup").await.unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("actions_setup={browser}")).unwrap(),
        );
        let res = complete_setup(
            &app,
            &headers,
            Callback {
                code: Some("validcode".into()),
                state: Some(state),
                error: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(res.status(), 303);
        assert_eq!(
            load_config(dir.path()).unwrap().unwrap().client_secret,
            "server-only-secret"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.path().join("github.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        task.abort();
    }
    #[test]
    fn reconnect_return_rejects_external_and_api_destinations() {
        let (app, _dir) = app(Some(config()));
        for value in [
            "https://evil.example/new",
            "//evil.example",
            "/api/github/connect",
            "https://evil.example@evil.example/",
        ] {
            assert!(connection_return(&app, value).is_none(), "{value}");
        }
        assert_eq!(
            connection_return(&app, "/projects/abc?tab=deployments#logs").as_deref(),
            Some("/projects/abc?tab=deployments#logs")
        );
    }
    #[tokio::test]
    async fn oauth_uses_pkce_keeps_tokens_on_server_and_lists_only_user_authorized_repos() {
        let (url, task) = mock_server().await;
        let (mut app, _dir) = app(Some(config()));
        let inner = Arc::get_mut(&mut app.inner).unwrap();
        inner.api_base = url.clone();
        inner.github_base = url;
        let router = router(app.clone());
        let start = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/connect?return_to=%2Fprojects%2Fexample%3Ftab%3Ddeployments")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let location =
            url::Url::parse(start.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let params: HashMap<_, _> = location.query_pairs().into_owned().collect();
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(params["code_challenge"].len(), 43);
        let cookie = start.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        let res = complete_oauth(
            &app,
            &headers,
            Callback {
                code: Some("oauthcode".into()),
                state: Some(params["state"].clone()),
                error: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            res.headers()[header::LOCATION],
            "/projects/example?tab=deployments"
        );
        let cookies = res
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let session_cookie = cookies
            .iter()
            .find(|v| v.starts_with("actions_session="))
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(!session_cookie.contains("user-only-token"));
        app.inner.sessions.lock().await.clear(); // Simulate API restart; restore from encrypted persistence.
        let repos = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/repositories")
                    .header(header::COOKIE, session_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(repos.status(), 200);
        let repos = body(repos).await;
        assert_eq!(repos["repositories"].as_array().unwrap().len(), 1);
        assert_eq!(repos["repositories"][0]["full_name"], "team/demo");
        assert_eq!(repos["repositories"][0]["installation_id"], 12);
        assert!(!repos.to_string().contains("user-only-token"));
        let logout = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/github/disconnect")
                    .header(header::COOKIE, session_cookie)
                    .header(header::ORIGIN, "http://localhost:5175")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logout.status(), 200);
        assert_eq!(
            router
                .oneshot(
                    Request::builder()
                        .uri("/api/github/repositories")
                        .header(header::COOKIE, session_cookie)
                        .body(Body::empty())
                        .unwrap()
                )
                .await
                .unwrap()
                .status(),
            401
        );
        task.abort();
    }
    #[test]
    fn credentials_cannot_be_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret");
        private_file(&path, b"original").unwrap();
        assert!(private_file(&path, b"replacement").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "original");
    }
}
