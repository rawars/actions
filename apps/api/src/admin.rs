use super::*;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use std::collections::VecDeque;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    username: String,
    password_hash: String,
}
#[derive(Default)]
pub struct Access {
    credentials: Option<Credentials>,
    sessions: HashMap<String, Instant>,
    tickets: HashMap<String, Instant>,
    attempts: VecDeque<Instant>,
}
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
pub fn load(data: &Path) -> std::result::Result<Access, Box<dyn std::error::Error>> {
    let credentials = if let Some(value) =
        database::admin_load(data).map_err(|e| e as Box<dyn std::error::Error>)?
    {
        validate_credentials(&value)?;
        Some(value)
    } else {
        let path = data.join("initial-admin-password");
        if !path.exists() {
            private_file(&path, random().as_bytes())?;
        }
        if fs::read_to_string(path)?.trim().len() < 32 {
            return Err("La contraseña inicial no es válida.".into());
        }
        None
    };
    Ok(Access {
        credentials,
        ..Default::default()
    })
}
fn live(map: &mut HashMap<String, Instant>, token: Option<String>) -> bool {
    map.retain(|_, until| *until > Instant::now());
    token.is_some_and(|token| map.contains_key(&digest(&token)))
}
fn limit(access: &mut Access) -> Result<()> {
    let cutoff = Instant::now() - Duration::from_secs(60);
    while access.attempts.front().is_some_and(|t| *t < cutoff) {
        access.attempts.pop_front();
    }
    if access.attempts.len() >= 10 {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "Demasiados intentos. Espera un minuto e inténtalo de nuevo.",
        ));
    }
    access.attempts.push_back(Instant::now());
    Ok(())
}
pub async fn guard(
    State(app): State<App>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path();
    if matches!(
        path,
        "/api/health"
            | "/api/auth/status"
            | "/api/auth/unlock"
            | "/api/auth/setup"
            | "/api/auth/login"
    ) || !path.starts_with("/api/")
    {
        return next.run(request).await;
    }
    let allowed = live(
        &mut app.inner.admin.lock().await.sessions,
        cookie(request.headers(), "actions_admin"),
    );
    if !allowed {
        return Error(
            StatusCode::UNAUTHORIZED,
            "Inicia sesión como administrador.",
        )
        .into_response();
    }
    next.run(request).await
}
pub async fn status(State(app): State<App>, headers: HeaderMap) -> Json<Value> {
    let mut access = app.inner.admin.lock().await;
    let configured = access.credentials.is_some();
    let authenticated = configured && live(&mut access.sessions, cookie(&headers, "actions_admin"));
    let unlocked = !configured && live(&mut access.tickets, cookie(&headers, "actions_bootstrap"));
    Json(
        json!({"configured":configured,"authenticated":authenticated,"unlocked":unlocked,"username":if authenticated {Some("admin")}else{None}}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unlock {
    password: String,
}
pub async fn unlock(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Unlock>,
) -> Result<Response> {
    same_origin(&app, &headers)?;
    let mut access = app.inner.admin.lock().await;
    if access.credentials.is_some() {
        return Err(Error(
            StatusCode::CONFLICT,
            "El administrador ya está configurado.",
        ));
    }
    limit(&mut access)?;
    let expected = fs::read_to_string(app.inner.data.join("initial-admin-password"))
        .map_err(|_| internal())?;
    if !bool::from(
        Sha256::digest(expected.trim().as_bytes()).ct_eq(&Sha256::digest(body.password.as_bytes())),
    ) {
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "La contraseña inicial no es válida.",
        ));
    }
    let token = random();
    access
        .tickets
        .insert(digest(&token), Instant::now() + Duration::from_secs(600));
    Ok((
        [(
            header::SET_COOKIE,
            set_cookie(&app, "actions_bootstrap", &token, 600),
        )],
        Json(json!({"ok":true})),
    )
        .into_response())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    username: String,
    password: String,
}
async fn hash(password: String) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes()).map_err(|_| internal())?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|_| internal())
    })
    .await
    .map_err(|_| internal())?
}
fn session(app: &App, access: &mut Access) -> Response {
    let token = random();
    access.sessions.retain(|_, until| *until > Instant::now());
    if access.sessions.len() >= 100 {
        access.sessions.clear();
    }
    access.sessions.insert(
        digest(&token),
        Instant::now() + Duration::from_secs(8 * 3600),
    );
    let mut response = Json(json!({"ok":true})).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        set_cookie(app, "actions_admin", &token, 8 * 3600),
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        set_cookie(app, "actions_bootstrap", "", 0),
    );
    response
}
pub async fn setup(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Login>,
) -> Result<Response> {
    same_origin(&app, &headers)?;
    let mut access = app.inner.admin.lock().await;
    if access.credentials.is_some() {
        return Err(Error(
            StatusCode::CONFLICT,
            "El administrador ya está configurado.",
        ));
    }
    if !live(&mut access.tickets, cookie(&headers, "actions_bootstrap")) {
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "Desbloquea la instalación para crear el administrador.",
        ));
    }
    if body.username != "admin" || body.password.len() < 12 || body.password.len() > 256 {
        return Err(bad(
            "Usa el usuario admin y una contraseña de entre 12 y 256 bytes.",
        ));
    }
    let credentials = Credentials {
        username: body.username,
        password_hash: hash(body.password).await?,
    };
    database::admin_save(&app.inner.data, &credentials, false).map_err(|_| internal())?;
    access.credentials = Some(credentials);
    access.tickets.clear();
    access.attempts.clear();
    // The configured flag makes the bootstrap password unusable even if file removal fails.
    let _ = fs::remove_file(app.inner.data.join("initial-admin-password"));
    Ok(session(&app, &mut access))
}
pub async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Login>,
) -> Result<Response> {
    same_origin(&app, &headers)?;
    let mut access = app.inner.admin.lock().await;
    limit(&mut access)?;
    if body.password.len() > 256 {
        return Err(bad("La contraseña supera el límite permitido."));
    }
    let credentials = access.credentials.clone().ok_or(Error(
        StatusCode::CONFLICT,
        "Primero configura el administrador.",
    ))?;
    let username = body.username;
    let valid = tokio::task::spawn_blocking(move || {
        let valid = PasswordHash::new(&credentials.password_hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(body.password.as_bytes(), &h)
                .is_ok()
        });
        valid && username == credentials.username
    })
    .await
    .map_err(|_| internal())?;
    if !valid {
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "Usuario o contraseña incorrectos.",
        ));
    }
    access.attempts.clear();
    Ok(session(&app, &mut access))
}
pub async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    same_origin(&app, &headers)?;
    if let Some(token) = cookie(&headers, "actions_admin") {
        app.inner
            .admin
            .lock()
            .await
            .sessions
            .remove(&digest(&token));
    }
    if let Some(token) = cookie(&headers, "actions_session") {
        app.inner.sessions.lock().await.remove(&token);
    }
    let mut response = Json(json!({"ok":true})).into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, set_cookie(&app, "actions_admin", "", 0));
    response.headers_mut().append(
        header::SET_COOKIE,
        set_cookie(&app, "actions_session", "", 0),
    );
    Ok(response)
}
pub fn protect(app: App, router: Router) -> Router {
    router.layer(axum::middleware::from_fn_with_state(app, guard))
}

pub async fn authenticated(app: &App, headers: &HeaderMap) -> bool {
    live(
        &mut app.inner.admin.lock().await.sessions,
        cookie(headers, "actions_admin"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    async fn call(api: &Router, path: &str, body: Value, cookies: &str, origin: &str) -> Response {
        api.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, origin)
                    .header(header::COOKIE, cookies)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    fn response_cookie(response: &Response, name: &str) -> String {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|h| h.to_str().ok())
            .find(|h| h.starts_with(&format!("{name}=")))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .into()
    }
    #[tokio::test]
    async fn bootstrap_login_restart_and_logout_protect_all_management_routes() {
        let (app, dir) = crate::tests::app(None);
        *app.inner.admin.lock().await = load(dir.path()).unwrap();
        let password = fs::read_to_string(dir.path().join("initial-admin-password")).unwrap();
        let api = protect(app.clone(), router(app.clone()));
        let protected = api
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(protected.status(), StatusCode::UNAUTHORIZED);
        let credentials = json!({"username":"admin","password":"this-is-a-disposable-password"});
        assert_eq!(
            call(
                &api,
                "/api/auth/setup",
                credentials.clone(),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            401
        );
        assert_eq!(
            call(
                &api,
                "/api/auth/unlock",
                json!({"password":password}),
                "",
                "https://evil.example"
            )
            .await
            .status(),
            403
        );
        assert_eq!(
            call(
                &api,
                "/api/auth/unlock",
                json!({"password":"wrong"}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            401
        );
        let response = call(
            &api,
            "/api/auth/unlock",
            json!({"password":password}),
            "",
            "http://localhost:5175",
        )
        .await;
        assert_eq!(response.status(), 200);
        let ticket = response_cookie(&response, "actions_bootstrap");
        let response = call(
            &api,
            "/api/auth/setup",
            credentials.clone(),
            &ticket,
            "http://localhost:5175",
        )
        .await;
        assert_eq!(response.status(), 200);
        let session = response_cookie(&response, "actions_admin");
        assert!(!dir.path().join("initial-admin-password").exists());
        let saved = serde_json::to_string(&database::admin_load(dir.path()).unwrap()).unwrap();
        assert!(saved.contains("$argon2id$"));
        assert!(!saved.contains("this-is-a-disposable-password"));
        assert_eq!(
            call(
                &api,
                "/api/auth/setup",
                credentials.clone(),
                &ticket,
                "http://localhost:5175"
            )
            .await
            .status(),
            409
        );
        assert_eq!(
            call(
                &api,
                "/api/auth/unlock",
                json!({"password":password}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            409
        );
        let response = api
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/status")
                    .header(header::COOKIE, &session)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap()).unwrap();
        assert_eq!(body["admin_authenticated"], true);
        assert_eq!(
            call(
                &api,
                "/api/auth/logout",
                json!({}),
                &session,
                "http://localhost:5175"
            )
            .await
            .status(),
            200
        );
        *app.inner.admin.lock().await = load(dir.path()).unwrap();
        let response = api
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/github/status")
                    .header(header::COOKIE, &session)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        assert_eq!(
            call(
                &api,
                "/api/auth/login",
                json!({"username":"admin","password":"wrong"}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            401
        );
        let response = call(
            &api,
            "/api/auth/login",
            credentials,
            "",
            "http://localhost:5175",
        )
        .await;
        assert_eq!(response.status(), 200);
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        reset_password(dir.path(), "new-disposable-password".into())
            .await
            .unwrap();
        *app.inner.admin.lock().await = load(dir.path()).unwrap();
        assert_eq!(
            call(
                &api,
                "/api/auth/login",
                json!({"username":"admin","password":"this-is-a-disposable-password"}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            401
        );
        assert_eq!(
            call(
                &api,
                "/api/auth/login",
                json!({"username":"admin","password":"new-disposable-password"}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            200
        );
    }
    #[tokio::test]
    async fn unlock_is_rate_limited_and_corrupt_credentials_fail_closed() {
        let (app, dir) = crate::tests::app(None);
        *app.inner.admin.lock().await = load(dir.path()).unwrap();
        let api = protect(app.clone(), router(app));
        for _ in 0..10 {
            assert_eq!(
                call(
                    &api,
                    "/api/auth/unlock",
                    json!({"password":"wrong"}),
                    "",
                    "http://localhost:5175"
                )
                .await
                .status(),
                401
            );
        }
        assert_eq!(
            call(
                &api,
                "/api/auth/unlock",
                json!({"password":"wrong"}),
                "",
                "http://localhost:5175"
            )
            .await
            .status(),
            429
        );
        database::open(dir.path())
            .unwrap()
            .execute(
                "INSERT INTO admin_credentials VALUES('admin','invalid')",
                [],
            )
            .unwrap();
        assert!(load(dir.path()).is_err());
    }
}

pub async fn reset_password(
    data: &Path,
    password: String,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if password.len() < 12 || password.len() > 256 {
        return Err("La contraseña debe tener entre 12 y 256 bytes.".into());
    }
    if database::admin_load(data)
        .map_err(|e| e as Box<dyn std::error::Error>)?
        .is_none()
    {
        return Err("Primero configura el administrador desde la web.".into());
    }
    let password_hash = hash(password)
        .await
        .map_err(|_| "No se pudo preparar la contraseña")?;
    database::admin_save(
        data,
        &Credentials {
            username: "admin".into(),
            password_hash,
        },
        true,
    )
    .map_err(|e| e as Box<dyn std::error::Error>)?;
    Ok(())
}

pub fn validate_credentials(value: &Credentials) -> std::result::Result<(), &'static str> {
    if value.username != "admin" || PasswordHash::new(&value.password_hash).is_err() {
        return Err("La configuración del administrador no es válida.");
    }
    Ok(())
}
