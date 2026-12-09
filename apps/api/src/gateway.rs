//! A local per-deployment HTTP gateway preserves root-relative routes and streams bodies.
use super::*;
use axum::{body::Body, extract::Request};
#[derive(Clone)]
struct Gateway {
    app: App,
    job: deployments::Deployment,
    upstream: String,
    client: reqwest::Client,
}
fn loopback(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw).map_err(|_| internal())?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(internal());
    }
    Ok(url)
}
pub async fn start(
    app: &App,
    job: &deployments::Deployment,
    upstream: &str,
    preferred: Option<&str>,
) -> Result<String> {
    loopback(upstream)?;
    let port = preferred
        .and_then(|u| loopback(u).ok())
        .and_then(|u| u.port())
        .unwrap_or(0);
    let listener = match tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await
    {
        Ok(listener) => listener,
        Err(_) if port != 0 => tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| internal())?,
        Err(_) => return Err(internal()),
    };
    let url = format!(
        "http://127.0.0.1:{}",
        listener.local_addr().map_err(|_| internal())?.port()
    );
    let state = Gateway {
        app: app.clone(),
        job: job.clone(),
        upstream: upstream.trim_end_matches('/').into(),
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|_| internal())?,
    };
    let router = Router::new()
        .fallback(proxy)
        .layer(DefaultBodyLimit::disable())
        .with_state(state);
    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("La entrada HTTP se detuvo: {e}");
        }
    });
    if let Some(previous) = app
        .inner
        .gateways
        .lock()
        .await
        .insert(job.id.clone(), handle.abort_handle())
    {
        previous.abort();
    }
    Ok(url)
}
pub async fn retire(app: &App, id: &str) {
    if let Some(handle) = app.inner.gateways.lock().await.remove(id) {
        handle.abort();
    }
}
pub async fn retire_superseded(app: &App) {
    let ids = app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .filter(|d| d.status == "superseded")
        .map(|d| d.id.clone())
        .collect::<Vec<_>>();
    for id in ids {
        retire(app, &id).await;
    }
}
pub async fn recover(app: &App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let jobs = app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .filter(|j| j.status == "ready")
        .cloned()
        .collect::<Vec<_>>();
    for job in jobs {
        let Some(upstream) = job.source_url.as_ref().or(job.url.as_ref()) else {
            continue;
        };
        let published = start(
            app,
            &job,
            upstream,
            job.source_url.as_ref().and(job.url.as_deref()),
        )
        .await
        .map_err(|_| "No se pudo abrir la entrada HTTP del despliegue")?;
        let mut store = app.inner.monitoring.lock().await;
        let mut next = store.clone();
        let current = next
            .deployments
            .iter_mut()
            .find(|d| d.id == job.id)
            .unwrap();
        current.source_url = Some(upstream.clone());
        current.url = Some(published);
        monitoring::commit(app, &mut store, next)
            .map_err(|_| "No se pudo guardar la entrada HTTP")?;
    }
    Ok(())
}
fn strip_hop(headers: &mut HeaderMap) {
    let tokens = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|s| s.trim().to_owned())
        .collect::<Vec<_>>();
    for name in tokens {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}
async fn proxy(State(g): State<Gateway>, request: Request) -> Response {
    let ready = {
        let store = g.app.inner.monitoring.lock().await;
        store
            .deployments
            .iter()
            .any(|d| d.id == g.job.id && d.status == "ready")
    };
    if !ready {
        return (StatusCode::GONE, "Este despliegue ya no está publicado.").into_response();
    }
    let path = request.uri().path().to_owned();
    if path == "/_actions/analytics.js" {
        if request.method() != axum::http::Method::GET {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        return (
            [
                (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
                (header::CACHE_CONTROL, "public, max-age=300"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            include_str!("analytics-client.js"),
        )
            .into_response();
    }
    if path == "/_actions/events" {
        return collect(&g, request).await;
    }
    if request.headers().contains_key(header::UPGRADE) {
        return (
            StatusCode::NOT_IMPLEMENTED,
            "La entrada de analítica admite HTTP; WebSocket todavía no está disponible.",
        )
            .into_response();
    }
    let method = request.method().clone();
    let (parts, body) = request.into_parts();
    let target = format!(
        "{}{}",
        g.upstream,
        parts
            .uri
            .path_and_query()
            .map(|p| p.as_str())
            .unwrap_or("/")
    );
    let mut headers = parts.headers;
    strip_hop(&mut headers);
    for name in [
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
    ] {
        headers.remove(name);
    }
    if let Some(value) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        let clean = value
            .split(';')
            .filter(|c| !c.trim().starts_with("actions_"))
            .collect::<Vec<_>>()
            .join(";");
        if let Ok(value) = HeaderValue::from_str(&clean) {
            headers.insert(header::COOKIE, value);
        } else {
            headers.remove(header::COOKIE);
        }
    }
    let started = Instant::now();
    let result = g
        .client
        .request(method.clone(), target)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;
    let (status, response) = match result {
        Ok(upstream) => {
            let status = upstream.status();
            let mut headers = upstream.headers().clone();
            strip_hop(&mut headers);
            let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
            *response.status_mut() = status;
            *response.headers_mut() = headers;
            (status.as_u16(), response)
        }
        Err(error) => {
            let status = if error.is_timeout() {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::BAD_GATEWAY
            };
            (
                status.as_u16(),
                (status, "El contenedor no pudo responder.").into_response(),
            )
        }
    };
    analytics::record(
        &g.app,
        analytics::request(
            &g.job,
            &path,
            method.as_str(),
            status,
            started.elapsed().as_secs_f64() * 1000.0,
        ),
    )
    .await;
    response
}
async fn collect(g: &Gateway, request: Request) -> Response {
    if request.method() != axum::http::Method::POST {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| url::Url::parse(v).ok());
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok());
    let same = origin.as_ref().is_some_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && Some(&u[url::Position::BeforeHost..url::Position::AfterPort]) == host
    });
    if !same
        || request
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !request
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.to_str().is_ok_and(|s| s.starts_with("application/json")))
    {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let bytes = match axum::body::to_bytes(request.into_body(), 4096).await {
        Ok(b) => b,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    let input = match serde_json::from_slice(&bytes) {
        Ok(input) => input,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match analytics::page(&g.job, input) {
        Ok(event) => {
            if analytics::record(&g.app, event).await {
                StatusCode::NO_CONTENT.into_response()
            } else {
                StatusCode::TOO_MANY_REQUESTS.into_response()
            }
        }
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn gateway_streams_real_http_preserves_routes_and_collects_same_origin_web_beacons() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener,Router::new().fallback(|req:Request|async move{
            let (parts,body)=req.into_parts();
            let bytes=axum::body::to_bytes(body,65536).await.unwrap();
            assert!(!parts.headers.get(header::COOKIE).and_then(|v|v.to_str().ok()).unwrap_or("").contains("actions_session"));
            let code=if parts.uri.path()=="/missing" {StatusCode::NOT_FOUND}else{StatusCode::OK};
            (code,Json(json!({"uri":parts.uri.to_string(),"method":parts.method.as_str(),"body":String::from_utf8_lossy(&bytes)})))
        })).await.unwrap();
        });
        let (app, _dir) = crate::tests::app(None);
        let job = analytics::tests::job();
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        let url = start(&app, &job, &upstream, None).await.unwrap();
        let client = reqwest::Client::new();
        let res = client
            .post(format!("{url}/echo?key=not-stored"))
            .header(header::COOKIE, "actions_session=private; app=hello")
            .body("posted-data")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let body: Value = res.json().await.unwrap();
        assert_eq!(body["uri"], "/echo?key=not-stored");
        assert_eq!(body["body"], "posted-data");
        assert_eq!(
            client
                .get(format!("{url}/missing"))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        let script = client
            .get(format!("{url}/_actions/analytics.js"))
            .send()
            .await
            .unwrap();
        assert_eq!(script.status(), 200);
        assert_eq!(
            script.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        let payload = json!({"path":"/page?token=omitted","session":"s".repeat(32),"id":"i".repeat(32),"load_ms":87.0});
        let target = format!("{url}/_actions/events");
        assert_eq!(
            client
                .post(&target)
                .json(&payload)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            client
                .post(&target)
                .header(header::ORIGIN, "https://other.example")
                .json(&payload)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            client
                .post(&target)
                .header(header::ORIGIN, &url)
                .json(&payload)
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        assert_eq!(
            client
                .post(&target)
                .header(header::ORIGIN, &url)
                .json(&payload)
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        assert_eq!(
            client
                .post(&target)
                .header(header::ORIGIN, &url)
                .header(header::CONTENT_TYPE, "application/json")
                .body("x".repeat(5000))
                .send()
                .await
                .unwrap()
                .status(),
            413
        );
        assert_eq!(
            client
                .get(&url)
                .header(header::UPGRADE, "websocket")
                .send()
                .await
                .unwrap()
                .status(),
            501
        );
        analytics::flush(&app).await.unwrap();
        let saved =
            serde_json::to_string(&database::analytics_load(&app.inner.data).unwrap()).unwrap();
        let events: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(events["events"].as_array().unwrap().len(), 3);
        assert!(!saved.contains("not-stored"));
        assert!(!saved.contains("posted-data"));
        assert!(!saved.contains("private"));
        assert!(!saved.contains("omitted"));
        app.inner.monitoring.lock().await.deployments[0].status = "superseded".into();
        assert_eq!(client.get(&url).send().await.unwrap().status(), 410);
        for (_, handle) in app.inner.gateways.lock().await.drain() {
            handle.abort();
        }
        server.abort();
    }
    #[test]
    fn upstream_is_fixed_to_the_loopback_container_port() {
        for url in [
            "https://example.com",
            "http://127.0.0.1",
            "http://127.0.0.1:5000/path",
            "http://user@127.0.0.1:5000",
            "http://localhost:5000",
        ] {
            assert!(loopback(url).is_err());
        }
        assert!(loopback("http://127.0.0.1:62033").is_ok());
    }
}
