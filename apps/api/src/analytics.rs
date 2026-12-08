//! Bounded local analytics. Request timing measures upstream time to response headers.
use super::*;
use axum::extract::Path as RoutePath;
use std::collections::{HashSet, VecDeque};
const RETENTION: u64 = 7 * 86400;
const LIMIT: usize = 50_000;
#[derive(Clone, Serialize, Deserialize)]
pub struct Event {
    pub project: String,
    pub deployment: String,
    pub at: u64,
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub ms: f64,
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub referrer: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub event_id: String,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    events: VecDeque<Event>,
    #[serde(default)]
    discarded: u64,
    #[serde(skip)]
    dirty: bool,
    #[serde(skip)]
    rates: HashMap<String, (u64, usize)>,
}
pub fn load(data: &Path) -> std::result::Result<Store, Box<dyn std::error::Error>> {
    let mut store: Store = match fs::read(data.join("analytics.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
        Err(e) => return Err(e.into()),
    };
    let before = store.events.len();
    store
        .events
        .retain(|e| e.at >= monitoring::now().saturating_sub(RETENTION));
    store.dirty = before != store.events.len();
    while store.events.len() > LIMIT {
        store.events.pop_front();
        store.dirty = true;
    }
    Ok(store)
}
pub async fn flush(app: &App) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bytes = {
        let mut store = app.inner.analytics.lock().await;
        let before = store.events.len();
        let cutoff = monitoring::now().saturating_sub(RETENTION);
        store.events.retain(|event| event.at >= cutoff);
        if before != store.events.len() {
            store.dirty = true;
        }
        if !store.dirty {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&*store)?;
        store.dirty = false;
        bytes
    };
    let path = app.inner.data.join("analytics.json");
    let outcome = tokio::task::spawn_blocking(move || {
        let temporary = path.with_extension(format!("{}.tmp", random()));
        private_file(&temporary, &bytes)?;
        let result = fs::rename(&temporary, path);
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    })
    .await?;
    if let Err(error) = outcome {
        app.inner.analytics.lock().await.dirty = true;
        return Err(error.into());
    }
    Ok(())
}
pub async fn writer(app: App, mut stop: tokio::sync::oneshot::Receiver<()>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(5)) => {},
            _ = &mut stop => break,
        }
        if let Err(error) = flush(&app).await {
            eprintln!("No se pudo persistir analítica: {error}");
        }
    }
}
pub async fn record(app: &App, mut event: Event) -> bool {
    event.path = clean_path(&event.path);
    let now = monitoring::now();
    event.at = now;
    let mut store = app.inner.analytics.lock().await;
    while store
        .events
        .front()
        .is_some_and(|e| e.at < now.saturating_sub(RETENTION))
    {
        store.events.pop_front();
    }
    // Identical browser beacons are idempotent; credentials and payloads are never retained.
    if !event.event_id.is_empty()
        && store
            .events
            .iter()
            .rev()
            .any(|e| e.deployment == event.deployment && e.event_id == event.event_id)
    {
        return true;
    }
    store.rates.retain(|_, (minute, _)| *minute == now / 60);
    let limit = if event.kind == "web" { 300 } else { 5000 };
    let rate = store
        .rates
        .entry(format!("{}:{}", event.deployment, event.kind))
        .or_insert((now / 60, 0));
    if rate.1 >= limit {
        store.discarded += 1;
        store.dirty = true;
        return false;
    }
    rate.1 += 1;
    while store.events.len() >= LIMIT {
        store.events.pop_front();
        store.discarded += 1;
    }
    store.events.push_back(event);
    store.dirty = true;
    true
}
pub fn clean_path(value: &str) -> String {
    value
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect()
}
pub fn request(
    job: &deployments::Deployment,
    path: &str,
    method: &str,
    status: u16,
    ms: f64,
) -> Event {
    Event {
        project: job.watch_id.clone(),
        deployment: job.id.clone(),
        at: 0,
        kind: "api".into(),
        path: clean_path(path),
        method: method.chars().take(24).collect(),
        status,
        ms,
        session: String::new(),
        referrer: String::new(),
        device: String::new(),
        event_id: String::new(),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageView {
    path: String,
    session: String,
    id: String,
    #[serde(default)]
    referrer: String,
    #[serde(default)]
    load_ms: Option<f64>,
    #[serde(default)]
    device: String,
}
pub fn page(job: &deployments::Deployment, input: PageView) -> Result<Event> {
    if !input.path.starts_with('/')
        || input.path.starts_with("//")
        || input.path.len() > 2048
        || input.session.len() < 16
        || input.session.len() > 64
        || input.id.len() < 16
        || input.id.len() > 64
        || !input
            .session
            .chars()
            .chain(input.id.chars())
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
        || input
            .load_ms
            .is_some_and(|n| !n.is_finite() || !(0.0..=300000.0).contains(&n))
    {
        return Err(bad("Evento de analítica inválido."));
    }
    let mut event = request(job, &input.path, "", 0, input.load_ms.unwrap_or(-1.0));
    event.kind = "web".into();
    event.session = format!(
        "{:x}",
        Sha256::digest(format!(
            "{}:{}:{}",
            job.watch_id,
            monitoring::now() / 86400,
            input.session
        ))
    );
    event.event_id = input.id;
    event.referrer = url::Url::parse(&input.referrer)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    event.device = match input.device.as_str() {
        "mobile" => "Móvil",
        "tablet" => "Tablet",
        _ => "Escritorio",
    }
    .into();
    Ok(event)
}
#[derive(Deserialize)]
pub struct Filters {
    pub hours: Option<u64>,
    pub deployment: Option<String>,
    pub q: Option<String>,
}
fn percentile(values: &mut [f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(
        values[((values.len() as f64 * p).ceil() as usize)
            .saturating_sub(1)
            .min(values.len() - 1)],
    )
}
fn breakdown<'a>(events: &[&'a Event], key: impl Fn(&'a Event) -> String) -> Vec<Value> {
    let mut groups: HashMap<String, usize> = HashMap::new();
    for e in events {
        *groups.entry(key(e)).or_default() += 1;
    }
    let mut rows = groups.into_iter().collect::<Vec<_>>();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.into_iter()
        .take(20)
        .map(|(name, count)| json!({"name":name,"count":count}))
        .collect()
}
fn summarize(store: &Store, id: &str, filters: &Filters, now: u64) -> Value {
    let hours = filters.hours.unwrap_or(24).clamp(1, 168);
    let start = now.saturating_sub(hours * 3600);
    let search = filters
        .q
        .as_deref()
        .unwrap_or("")
        .chars()
        .take(128)
        .collect::<String>()
        .to_lowercase();
    let rows = store
        .events
        .iter()
        .filter(|e| {
            e.project == id
                && e.at >= start
                && filters
                    .deployment
                    .as_ref()
                    .is_none_or(|d| d.is_empty() || e.deployment == *d)
                && e.path.to_lowercase().contains(&search)
        })
        .collect::<Vec<_>>();
    let api = rows
        .iter()
        .copied()
        .filter(|e| e.kind == "api")
        .collect::<Vec<_>>();
    let web = rows
        .iter()
        .copied()
        .filter(|e| e.kind == "web")
        .collect::<Vec<_>>();
    let mut times = api.iter().map(|e| e.ms).collect::<Vec<_>>();
    let p50 = percentile(&mut times, 0.5);
    let p95 = percentile(&mut times, 0.95);
    let failures = api.iter().filter(|e| e.status >= 500).count();
    let mut groups: HashMap<String, Vec<&Event>> = HashMap::new();
    for e in &api {
        groups
            .entry(format!("{} {}", e.method, e.path))
            .or_default()
            .push(e);
    }
    let mut endpoints=groups.into_iter().map(|(name,events)|{
        let mut times=events.iter().map(|e|e.ms).collect::<Vec<_>>();
        json!({"name":name,"count":events.len(),"errors":events.iter().filter(|e|e.status>=500).count(),"p95":percentile(&mut times,0.95)})
    }).collect::<Vec<_>>();
    endpoints.sort_by(|a, b| {
        b["count"]
            .as_u64()
            .cmp(&a["count"].as_u64())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    endpoints.truncate(30);
    let width = hours * 3600 / 24;
    let series=(0..24).map(|i|{let at=start+i*width;json!({"at":at,"requests":api.iter().filter(|e|e.at>=at && (i==23 || e.at<at+width)).count(),"views":web.iter().filter(|e|e.at>=at && (i==23 || e.at<at+width)).count()})}).collect::<Vec<_>>();
    let mut loads = web
        .iter()
        .filter(|e| e.ms >= 0.0)
        .map(|e| e.ms)
        .collect::<Vec<_>>();
    json!({"hours":hours,"retention_days":7,"capacity":LIMIT,"limited":store.discarded>0,
        "api":{"requests":api.len(),"server_errors":failures,"client_errors":api.iter().filter(|e|(400..500).contains(&e.status)).count(),"error_rate":if api.is_empty(){0.0}else{failures as f64/api.len() as f64*100.0},"p50":p50,"p95":p95,"endpoints":endpoints,"statuses":breakdown(&api,|e|e.status.to_string()),"recent":api.iter().rev().take(50).map(|e|json!({"at":e.at,"method":e.method,"path":e.path,"status":e.status,"ms":e.ms,"deployment":e.deployment})).collect::<Vec<_>>()},
        "web":{"views":web.len(),"sessions":web.iter().map(|e|e.session.as_str()).collect::<HashSet<_>>().len(),"load_p75":percentile(&mut loads,0.75),"page_count":web.iter().map(|e|e.path.as_str()).collect::<HashSet<_>>().len(),"pages":breakdown(&web,|e|e.path.clone()),"referrers":breakdown(&web,|e|if e.referrer.is_empty(){"Directo".into()}else{e.referrer.clone()}),"devices":breakdown(&web,|e|e.device.clone())},"series":series})
}
pub async fn report(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Query(filters): Query<Filters>,
) -> Result<Json<Value>> {
    projects::authorize(&app, headers, &id).await?;
    let store = app.inner.analytics.lock().await;
    Ok(Json(summarize(&store, &id, &filters, monitoring::now())))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    pub(crate) fn job() -> deployments::Deployment {
        serde_json::from_value(json!({"id":"deployment-one","watch_id":"project-one","user_id":42,"repository":"alice/demo","sha":"a".repeat(40),"status":"ready","created_at":1,"updated_at":1,"options":{"directory":"./","dockerfile":"Dockerfile","port":3000},"logs":[],"container":"actions-test","url":null})).unwrap()
    }
    #[tokio::test]
    async fn aggregates_only_requested_project_time_and_deployment_and_persists_safely() {
        let (app, dir) = crate::tests::app(None);
        let job = job();
        for (status, ms) in [(200, 10.0), (404, 20.0), (503, 100.0)] {
            assert!(
                record(
                    &app,
                    request(&job, "/api/items?token=private", "GET", status, ms)
                )
                .await
            );
        }
        let mut foreign = job.clone();
        foreign.watch_id = "other".into();
        record(&app, request(&foreign, "/other", "GET", 500, 900.0)).await;
        let f = Filters {
            hours: Some(24),
            deployment: None,
            q: None,
        };
        let report = summarize(
            &*app.inner.analytics.lock().await,
            "project-one",
            &f,
            monitoring::now(),
        );
        assert_eq!(report["api"]["requests"], 3);
        assert_eq!(report["api"]["server_errors"], 1);
        assert_eq!(report["api"]["client_errors"], 1);
        assert_eq!(report["api"]["p50"], 20.0);
        assert_eq!(report["api"]["p95"], 100.0);
        assert_eq!(report["api"]["endpoints"][0]["name"], "GET /api/items");
        assert!(!report.to_string().contains("private"));
        let empty = summarize(
            &*app.inner.analytics.lock().await,
            "project-one",
            &Filters {
                deployment: Some("unknown".into()),
                ..f
            },
            monitoring::now(),
        );
        assert_eq!(empty["api"]["requests"], 0);
        assert!(empty["api"]["p95"].is_null());
        flush(&app).await.unwrap();
        let restored = load(dir.path()).unwrap();
        assert_eq!(restored.events.len(), 4);
        let stored = fs::read_to_string(dir.path().join("analytics.json")).unwrap();
        assert!(!stored.contains("private"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.path().join("analytics.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
    #[tokio::test]
    async fn web_events_are_validated_deduplicated_sanitized_and_separate_from_http() {
        let (app, _dir) = crate::tests::app(None);
        let job = job();
        let raw = json!({"path":"/pricing?email=private#token","session":"a".repeat(36),"id":"b".repeat(36),"load_ms":123.0,"referrer":"https://search.example/path?secret=value","device":"mobile"});
        for _ in 0..2 {
            let e = page(&job, serde_json::from_value(raw.clone()).unwrap()).unwrap();
            assert!(record(&app, e).await);
        }
        let store = app.inner.analytics.lock().await;
        let report = summarize(
            &store,
            "project-one",
            &Filters {
                hours: None,
                deployment: None,
                q: None,
            },
            monitoring::now(),
        );
        assert_eq!(report["api"]["requests"], 0);
        assert_eq!(report["web"]["views"], 1);
        assert_eq!(report["web"]["sessions"], 1);
        assert_eq!(report["web"]["load_p75"], 123.0);
        assert_eq!(report["web"]["pages"][0]["name"], "/pricing");
        assert_eq!(report["web"]["referrers"][0]["name"], "search.example");
        let serialized = serde_json::to_string(&*store).unwrap();
        assert!(!serialized.contains(&"a".repeat(36)));
        assert!(!serialized.contains("private"));
        assert!(!serialized.contains("secret"));
        drop(store);
        let mut invalid = raw;
        invalid["load_ms"] = json!(-1);
        assert!(page(&job, serde_json::from_value(invalid).unwrap()).is_err());
    }
    #[tokio::test]
    async fn retention_capacity_and_public_ingestion_rate_are_bounded() {
        let (app, _dir) = crate::tests::app(None);
        let job = job();
        let mut expired = request(&job, "/expired", "GET", 200, 1.0);
        expired.at = monitoring::now() - RETENTION - 1;
        app.inner.analytics.lock().await.events.push_back(expired);
        for _ in 0..300 {
            let mut e = request(&job, "/", "", 0, -1.0);
            e.kind = "web".into();
            assert!(record(&app, e).await);
        }
        let mut e = request(&job, "/", "", 0, -1.0);
        e.kind = "web".into();
        assert!(!record(&app, e).await);
        let mut store = app.inner.analytics.lock().await;
        assert_eq!(store.events.len(), 300);
        assert_eq!(store.discarded, 1);
        let mut fresh = request(&job, "/", "GET", 200, 1.0);
        fresh.at = monitoring::now();
        store.events = std::iter::repeat_n(fresh.clone(), LIMIT).collect();
        drop(store);
        assert!(record(&app, fresh).await);
        assert_eq!(app.inner.analytics.lock().await.events.len(), LIMIT);
    }
    #[tokio::test]
    async fn analytics_report_requires_session_and_repository_access() {
        let (base, server) = crate::tests::mock_server().await;
        let (mut app, _dir) = crate::tests::app(Some(crate::tests::config()));
        Arc::get_mut(&mut app.inner).unwrap().api_base = base;
        for (name, user) in [("owner", 42), ("other", 99)] {
            app.inner.sessions.lock().await.insert(
                name.into(),
                Session {
                    token: "user-only-token".into(),
                    login: "alice".into(),
                    user_id: user,
                    expires: Instant::now() + Duration::from_secs(600),
                },
            );
        }
        let router = router(app.clone());
        let res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/github/watches")
                    .header(header::COOKIE, "actions_session=owner")
                    .header(header::ORIGIN, "http://localhost:5175")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({"repository_id":1,"installation_id":12,"branch":"develop"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let value: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
        let id = value["watch"]["id"].as_str().unwrap();
        let mut job = job();
        job.watch_id = id.into();
        record(&app, request(&job, "/api", "GET", 200, 12.0)).await;
        for (session, status) in [(None, 401), (Some("other"), 404), (Some("owner"), 200)] {
            let mut req = Request::builder().uri(format!("/api/projects/{id}/analytics?hours=1"));
            if let Some(session) = session {
                req = req.header(header::COOKIE, format!("actions_session={session}"));
            }
            let res = router
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status().as_u16(), status);
            if status == 200 {
                let value: Value =
                    serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap())
                        .unwrap();
                assert_eq!(value["api"]["requests"], 1);
            }
        }
        server.abort();
    }
}
