//! Restart-safe GitHub sessions. Opaque browser IDs, encrypted server credentials,
//! fixed original expiry, and durable revocation on logout/disconnect.
use super::*;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    login: String,
    user_id: u64,
    expires_at: u64,
    credential: projects::Secret,
}
fn fingerprint(id: &str) -> Option<String> {
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{:x}", Sha256::digest(id.as_bytes())))
}
fn path(app: &App, id: &str) -> Option<PathBuf> {
    Some(
        app.inner
            .data
            .join("github-sessions")
            .join(format!("{}.json", fingerprint(id)?)),
    )
}
fn context(id: &str, login: &str, user_id: u64, expires: u64) -> Option<String> {
    Some(format!(
        "github-session:{}:{login}:{user_id}:{expires}",
        fingerprint(id)?
    ))
}
pub fn save(app: &App, id: &str, session: &Session, age: u64) -> Result<()> {
    let dir = app.inner.data.join("github-sessions");
    fs::create_dir_all(&dir).map_err(|_| internal())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|_| internal())?;
    }
    let mut count = 0;
    for entry in fs::read_dir(&dir).map_err(|_| internal())? {
        let entry = entry.map_err(|_| internal())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name
            .strip_suffix(".json")
            .is_none_or(|id| fingerprint(id).is_none())
        {
            continue;
        }
        count += 1;
        if entry.metadata().map_err(|_| internal())?.len() <= 16384
            && fs::read(entry.path())
                .ok()
                .and_then(|b| serde_json::from_slice::<Stored>(&b).ok())
                .is_some_and(|s| s.expires_at <= monitoring::now())
        {
            fs::remove_file(entry.path()).map_err(|_| internal())?;
            count -= 1;
        }
    }
    if count >= 10000 {
        return Err(Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "La instalación alcanzó su límite de sesiones.",
        ));
    }
    let expires_at = monitoring::now().saturating_add(age.min(28800));
    let key = context(id, &session.login, session.user_id, expires_at).ok_or_else(internal)?;
    let value = Stored {
        login: session.login.clone(),
        user_id: session.user_id,
        expires_at,
        credential: projects::encrypt(app, &key, &session.token)?,
    };
    private_file(
        &path(app, id).ok_or_else(internal)?,
        &serde_json::to_vec(&value).map_err(|_| internal())?,
    )
    .map_err(|_| internal())?;
    Ok(())
}
pub fn load(app: &App, id: &str) -> Result<Option<Session>> {
    let Some(path) = path(app, id) else {
        return Ok(None);
    };
    let metadata = match fs::metadata(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(internal()),
    };
    if metadata.len() > 16384 {
        return Err(unauthorized());
    }
    let value: Stored = serde_json::from_slice(&fs::read(&path).map_err(|_| internal())?)
        .map_err(|_| unauthorized())?;
    let now = monitoring::now();
    if value.expires_at <= now {
        revoke(app, id)?;
        return Ok(None);
    }
    if value.expires_at > now.saturating_add(28800)
        || value.credential.key
            != context(id, &value.login, value.user_id, value.expires_at)
                .ok_or_else(unauthorized)?
    {
        return Err(unauthorized());
    }
    let token = projects::decrypt(app, &value.credential).map_err(|_| unauthorized())?;
    Ok(Some(Session {
        token,
        login: value.login,
        user_id: value.user_id,
        expires: Instant::now() + Duration::from_secs(value.expires_at - now),
    }))
}
pub fn revoke(app: &App, id: &str) -> Result<()> {
    if let Some(path) = path(app, id) {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(internal()),
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn restart_restores_encrypted_session_without_extending_expiry_and_revocation_is_durable()
    {
        let (app, dir) = crate::tests::app(None);
        let id = random();
        let session = Session {
            token: "disposable-github-token".into(),
            login: "rawars".into(),
            user_id: 7,
            expires: Instant::now() + Duration::from_secs(300),
        };
        save(&app, &id, &session, 300).unwrap();
        let text = fs::read_to_string(path(&app, &id).unwrap()).unwrap();
        assert!(!text.contains("disposable-github-token"));
        assert!(!path(&app, &id).unwrap().to_string_lossy().contains(&id));
        let stored: Stored = serde_json::from_str(&text).unwrap();
        let restarted = App::new(
            dir.path().into(),
            "http://localhost:5175".into(),
            "k".repeat(64),
            None,
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("actions_session={id}")).unwrap(),
        );
        let (_, loaded) = restarted.session(&headers).await.unwrap();
        assert_eq!(loaded.login, "rawars");
        assert_eq!(loaded.token, session.token);
        assert!(loaded.expires <= Instant::now() + Duration::from_secs(300));
        assert_eq!(
            serde_json::from_str::<Stored>(&fs::read_to_string(path(&app, &id).unwrap()).unwrap())
                .unwrap()
                .expires_at,
            stored.expires_at
        );
        restarted.invalidate_session(&id).await.unwrap();
        assert!(restarted.session(&headers).await.is_err());
        assert!(!path(&app, &id).unwrap().exists());
    }
    #[test]
    fn expired_or_tampered_sessions_are_not_resurrected() {
        let (app, _dir) = crate::tests::app(None);
        let id = random();
        let session = Session {
            token: "disposable".into(),
            login: "rawars".into(),
            user_id: 7,
            expires: Instant::now(),
        };
        save(&app, &id, &session, 0).unwrap();
        assert!(load(&app, &id).unwrap().is_none());
        save(&app, &id, &session, 300).unwrap();
        let path = path(&app, &id).unwrap();
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["user_id"] = json!(999);
        fs::write(path, value.to_string()).unwrap();
        assert!(load(&app, &id).is_err());
    }
}
