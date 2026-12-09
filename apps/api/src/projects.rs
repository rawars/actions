use super::*;
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use axum::extract::Path as RoutePath;
#[derive(Clone, Serialize, Deserialize)]
pub struct Secret {
    pub key: String,
    ciphertext: String,
    pub updated_at: u64,
}
fn encryption_key(app: &App) -> Result<Vec<u8>> {
    let path = app.inner.data.join("environment-key");
    if !path.exists() {
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        if private_file(&path, &key).is_err() && !path.exists() {
            return Err(internal());
        }
    }
    let key = fs::read(path).map_err(|_| internal())?;
    if key.len() != 32 {
        return Err(internal());
    }
    Ok(key)
}
pub(super) fn encrypt(app: &App, key: &str, value: &str) -> Result<Secret> {
    let cipher = Aes256Gcm::new_from_slice(&encryption_key(app)?).map_err(|_| internal())?;
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let encrypted = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            aes_gcm::aead::Payload {
                msg: value.as_bytes(),
                aad: key.as_bytes(),
            },
        )
        .map_err(|_| internal())?;
    let mut bytes = nonce.to_vec();
    bytes.extend(encrypted);
    Ok(Secret {
        key: key.into(),
        ciphertext: URL_SAFE_NO_PAD.encode(bytes),
        updated_at: monitoring::now(),
    })
}
pub(super) fn decrypt(app: &App, secret: &Secret) -> Result<String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(&secret.ciphertext)
        .map_err(|_| internal())?;
    if bytes.len() < 28 {
        return Err(internal());
    }
    let cipher = Aes256Gcm::new_from_slice(&encryption_key(app)?).map_err(|_| internal())?;
    String::from_utf8(
        cipher
            .decrypt(
                Nonce::from_slice(&bytes[..12]),
                aes_gcm::aead::Payload {
                    msg: &bytes[12..],
                    aad: secret.key.as_bytes(),
                },
            )
            .map_err(|_| internal())?,
    )
    .map_err(|_| internal())
}
pub(super) struct RuntimeFile {
    pub path: PathBuf,
}
impl Drop for RuntimeFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
pub(super) fn runtime_file(
    app: &App,
    job: &deployments::Deployment,
) -> Result<Option<RuntimeFile>> {
    if job.environment.is_empty() {
        return Ok(None);
    }
    let mut text = String::new();
    for secret in &job.environment {
        text.push_str(&format!("{}={}\n", secret.key, decrypt(app, secret)?));
    }
    let path = app.inner.data.join(format!("runtime-env-{}", job.id));
    private_file(&path, text.as_bytes()).map_err(|_| internal())?;
    Ok(Some(RuntimeFile { path }))
}
pub(super) async fn authorize(app: &App, headers: HeaderMap, id: &str) -> Result<()> {
    let value = monitoring::list(State(app.clone()), headers).await?.0;
    if !value["watches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["id"].as_str() == Some(id))
    {
        return Err(Error(
            StatusCode::NOT_FOUND,
            "El proyecto no existe o ya no tienes acceso.",
        ));
    }
    Ok(())
}
pub async fn list(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let value = monitoring::list(State(app.clone()), headers).await?.0;
    let store = app.inner.monitoring.lock().await;
    let projects = value["watches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|watch| {
            let id = watch["id"].as_str().unwrap();
            let jobs = store
                .deployments
                .iter()
                .rev()
                .filter(|d| d.watch_id == id)
                .map(deployments::public)
                .collect::<Vec<_>>();
            let mut result = watch.clone();
            result["deployments"] = json!(jobs);
            result["environment_count"] = json!(store.environment.get(id).map_or(0, Vec::len));
            result["name"] = json!(watch["name"].as_str().unwrap_or_else(|| {
                watch["full_name"]
                    .as_str()
                    .unwrap()
                    .split('/')
                    .next_back()
                    .unwrap()
            }));
            result
        })
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"projects":projects,"interval_seconds":value["interval_seconds"]}),
    ))
}
pub async fn environment(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<Value>> {
    authorize(&app, headers, &id).await?;
    let store = app.inner.monitoring.lock().await;
    Ok(Json(
        json!({"variables":store.environment.get(&id).map(|rows|rows.iter().map(|s|json!({"key":s.key,"updated_at":s.updated_at})).collect::<Vec<_>>()).unwrap_or_default()}),
    ))
}
#[derive(Deserialize)]
pub struct EnvironmentInput {
    key: String,
    value: String,
}
fn validate_variable(key: &str, value: &str) -> Result<()> {
    if key.is_empty()
        || key.len() > 128
        || !key
            .chars()
            .enumerate()
            .all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit())
        || key == "PORT"
        || value.len() > 8192
        || value.contains(['\0', '\r', '\n'])
    {
        return Err(bad(
            "Usa una clave válida distinta de PORT y un valor de una sola línea de hasta 8192 bytes.",
        ));
    }
    Ok(())
}
pub async fn save_environment(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<EnvironmentInput>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    authorize(&app, headers, &id).await?;
    validate_variable(&body.key, &body.value)?;
    let secret = encrypt(&app, &body.key, &body.value)?;
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    let rows = next.environment.entry(id).or_default();
    if rows.len() >= 100 && !rows.iter().any(|s| s.key == body.key) {
        return Err(bad("Cada proyecto admite hasta 100 variables."));
    }
    rows.retain(|s| s.key != body.key);
    rows.push(secret);
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    monitoring::commit(&app, &mut store, next)?;
    Ok(Json(json!({"ok":true})))
}
pub async fn delete_environment(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath((id, key)): RoutePath<(String, String)>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    authorize(&app, headers, &id).await?;
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    if let Some(rows) = next.environment.get_mut(&id) {
        rows.retain(|s| s.key != key);
    }
    monitoring::commit(&app, &mut store, next)?;
    Ok(Json(json!({"ok":true})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_are_encrypted_and_authenticated() {
        let (app, _dir) = crate::tests::app(Some(crate::tests::config()));
        let secret = encrypt(&app, "TOKEN", "not-a-real-token").unwrap();
        assert!(
            !serde_json::to_string(&secret)
                .unwrap()
                .contains("not-a-real-token")
        );
        assert_eq!(decrypt(&app, &secret).unwrap(), "not-a-real-token");
        let mut changed = secret;
        changed.key = "OTHER".into();
        assert!(decrypt(&app, &changed).is_err());
    }
    #[test]
    fn env_keys_cannot_inject_lines_or_override_port() {
        for (key, value) in [
            ("PORT", "5000"),
            ("BAD=KEY", "x"),
            ("1BAD", "x"),
            ("TOKEN", "x\nOTHER=y"),
        ] {
            assert!(validate_variable(key, value).is_err());
        }
        assert!(validate_variable("APP_TOKEN", "abc=def").is_ok());
    }
    #[tokio::test]
    async fn environment_api_enforces_ownership_and_never_returns_values() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;
        let (url, server) = crate::tests::mock_server().await;
        let (mut app, _dir) = crate::tests::app(Some(crate::tests::config()));
        Arc::get_mut(&mut app.inner).unwrap().api_base = url;
        for (key, user) in [("owner", 42), ("other", 99)] {
            app.inner.sessions.lock().await.insert(
                key.into(),
                Session {
                    token: "user-only-token".into(),
                    login: "alice".into(),
                    user_id: user,
                    expires: Instant::now() + Duration::from_secs(600),
                },
            );
        }
        let router = router(app);
        let req = Request::builder()
            .method("POST")
            .uri("/api/github/watches")
            .header(header::COOKIE, "actions_session=owner")
            .header(header::ORIGIN, "http://localhost:5175")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"repository_id":1,"installation_id":12,"branch":"develop"}).to_string(),
            ))
            .unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        let id = value["watch"]["id"].as_str().unwrap();
        let uri = format!("/api/projects/{id}/environment");
        let req = Request::builder()
            .method("POST")
            .uri(&uri)
            .header(header::COOKIE, "actions_session=owner")
            .header(header::ORIGIN, "http://localhost:5175")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"key":"TOKEN","value":"not-a-real-secret"}).to_string(),
            ))
            .unwrap();
        assert_eq!(router.clone().oneshot(req).await.unwrap().status(), 200);
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header(header::COOKIE, "actions_session=owner")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let text = String::from_utf8(
            to_bytes(response.into_body(), 65536)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(text.contains("TOKEN"));
        assert!(!text.contains("not-a-real-secret"));
        assert!(!text.contains("ciphertext"));
        let res = router
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header(header::COOKIE, "actions_session=other")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 404);
        server.abort();
    }
}
