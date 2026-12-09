//! Project-scoped Docker resources; no host paths, driver options or external networks.
use super::*;
use axum::extract::Path as RoutePath;
use std::process::Stdio;
use tokio::process::Command;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub read_only: bool,
}
pub fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 40
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
pub fn valid_target(value: &str) -> bool {
    value.starts_with('/')
        && value.len() <= 255
        && value != "/"
        && !value.ends_with('/')
        && !value.contains([',', ':', '\\'])
        && !value.chars().any(char::is_control)
        && value[1..]
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
        && ![
            "/proc", "/sys", "/dev", "/etc", "/bin", "/sbin", "/usr", "/lib", "/lib64", "/run",
            "/var/run", "/tmp",
        ]
        .iter()
        .any(|root| value == *root || value.starts_with(&format!("{root}/")))
}
pub fn valid_image(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with(['-', '/', ':'])
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-:@".contains(&c))
        && !value.contains("..")
        && !value.contains("://")
        && value.split_once('@').is_none_or(|(_, digest)| {
            digest
                .strip_prefix("sha256:")
                .is_some_and(|d| d.len() == 64 && d.bytes().all(|c| c.is_ascii_hexdigit()))
        })
}
pub fn load_installation_id(data: &Path) -> std::io::Result<String> {
    let path = data.join("installation-id");
    if !path.exists() {
        // Preserve the namespace used before this identity was persisted.
        let id = format!(
            "{:x}",
            Sha256::digest(data.canonicalize()?.to_string_lossy().as_bytes())
        )[..12]
            .to_owned();
        if private_file(&path, id.as_bytes()).is_err() && !path.exists() {
            return Err(std::io::Error::other(
                "No se pudo guardar la identidad de instalación.",
            ));
        }
    }
    let id = fs::read_to_string(path)?;
    if id.len() != 12 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(std::io::Error::other("Identidad de instalación inválida."));
    }
    Ok(id)
}
fn installation(app: &App) -> String {
    app.inner.instance_id.clone()
}
pub fn physical(app: &App, project: &str, name: &str) -> String {
    format!(
        "actions-{}-{}-{name}",
        installation(app),
        &format!("{:x}", Sha256::digest(project))[..12]
    )
}
async fn docker(args: &[String]) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new("docker")
            .args(args)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| {
        Error(
            StatusCode::GATEWAY_TIMEOUT,
            "Docker tardó demasiado. Vuelve a intentar.",
        )
    })?
    .map_err(|_| {
        Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Docker no está disponible en el servidor.",
        )
    })?;
    if !output.status.success() {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "Docker no pudo completar la operación. Comprueba que el recurso siga disponible.",
        ));
    }
    if output.stdout.len() > 4 * 1024 * 1024 {
        return Err(bad("La respuesta de Docker supera el límite permitido."));
    }
    String::from_utf8(output.stdout).map_err(|_| internal())
}
fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|v| v.to_string()).collect()
}
async fn inspect(kind: &str, name: &str) -> Result<Value> {
    let text = docker(&strings(&[kind, "inspect", name])).await?;
    let values: Vec<Value> = serde_json::from_str(&text).map_err(|_| internal())?;
    values.into_iter().next().ok_or_else(internal)
}
fn owned(app: &App, project: &str, value: &Value) -> bool {
    let labels = &value["Labels"];
    labels["actions.managed"] == "true"
        && labels["actions.installation"] == installation(app)
        && labels["actions.project"] == project
}
async fn managed(app: &App, project: &str, kind: &str, name: &str) -> Result<Value> {
    if !valid_name(name) {
        return Err(bad("Usa un nombre corto en minúsculas, números y guiones."));
    }
    let value = inspect(kind, &physical(app, project, name)).await?;
    if !owned(app, project, &value) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "El recurso no pertenece a este proyecto.",
        ));
    }
    Ok(value)
}
async fn names(app: &App, project: &str, kind: &str) -> Result<Vec<String>> {
    let text = docker(&strings(&[
        kind,
        "ls",
        "--filter",
        "label=actions.managed=true",
        "--filter",
        &format!("label=actions.installation={}", installation(app)),
        "--filter",
        &format!("label=actions.project={project}"),
        "--format",
        "{{.Name}}",
    ]))
    .await?;
    Ok(text
        .lines()
        .filter(|s| !s.is_empty())
        .take(100)
        .map(str::to_owned)
        .collect())
}
pub async fn inventory(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<Value>> {
    projects::authorize(&app, headers, &id).await?;
    let mut volumes = vec![];
    let mut networks = vec![];
    for kind in ["volume", "network"] {
        for name in names(&app, &id, kind).await? {
            let value = inspect(kind, &name).await?;
            if !owned(&app, &id, &value) {
                continue;
            }
            let row = json!({"name":value["Labels"]["actions.name"],"docker_name":name,"driver":value["Driver"],"created_at":value["CreatedAt"].as_str().or(value["Created"].as_str()),"containers":value["Containers"].as_object().map_or(0,|v|v.len())});
            if kind == "volume" {
                volumes.push(row);
            } else {
                networks.push(row);
            }
        }
    }
    let jobs = app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .filter(|d| d.watch_id == id)
        .rev()
        .take(100)
        .cloned()
        .collect::<Vec<_>>();
    let mut attached_networks = vec![];
    let mut attached_volumes = vec![];
    if let Some(job) = jobs.iter().find(|j| j.status == "ready")
        && let Some(name) = &job.container
        && let Ok(container) = inspect("container", name).await
        && container["Config"]["Labels"]["actions.managed"] == "true"
        && container["Config"]["Labels"]["actions.watch"] == id
    {
        if let Some(networks) = container["NetworkSettings"]["Networks"].as_object() {
            for (name, _) in networks {
                attached_networks.push(json!({"name":name}));
            }
        }
        if let Some(mounts) = container["Mounts"].as_array() {
            for mount in mounts.iter().filter(|m| m["Type"] == "volume") {
                attached_volumes.push(json!({"name":mount["Name"],"target":mount["Destination"],"read_only":mount["RW"]==false}));
            }
        }
    }
    let mut images = vec![];
    let mut seen = std::collections::HashSet::new();
    for job in jobs {
        let reference = job
            .image_id
            .clone()
            .unwrap_or_else(|| format!("actions-build:{}", job.id));
        // A missing historical image is normal after external Docker maintenance.
        if let Ok(value) = inspect("image", &reference).await {
            let image_id = value["Id"].as_str().unwrap_or_default().to_owned();
            if !seen.insert(image_id.clone()) {
                continue;
            }
            images.push(json!({"id":image_id,"tags":value["RepoTags"],"size":value["Size"],"created_at":value["Created"],"sha":job.sha,"deployment":job.id,"reference":job.image_reference.unwrap_or(reference)}));
        }
    }
    let configuration = app
        .inner
        .monitoring
        .lock()
        .await
        .watches
        .iter()
        .find(|w| w.id == id)
        .and_then(|w| w.deployment.clone());
    Ok(Json(
        json!({"volumes":volumes,"networks":networks,"images":images,"configuration":configuration,"attached_networks":attached_networks,"attached_volumes":attached_volumes}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    kind: String,
    name: String,
}
pub async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<Create>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    projects::authorize(&app, headers, &id).await?;
    if !matches!(body.kind.as_str(), "volume" | "network") || !valid_name(&body.name) {
        return Err(bad(
            "Elige volumen o red y un nombre de hasta 40 caracteres en minúsculas, números y guiones.",
        ));
    }
    let _guard = app.inner.resources_lock.lock().await;
    let name = physical(&app, &id, &body.name);
    if let Ok(value) = inspect(&body.kind, &name).await {
        if !owned(&app, &id, &value) {
            return Err(Error(
                StatusCode::CONFLICT,
                "El nombre ya está ocupado por un recurso ajeno al proyecto.",
            ));
        }
        return Ok(Json(json!({"ok":true,"name":body.name})));
    }
    if names(&app, &id, &body.kind).await?.len() >= 50 {
        return Err(bad("Cada proyecto admite hasta 50 recursos de cada tipo."));
    }
    let mut args = strings(&[
        &body.kind,
        "create",
        "--driver",
        if body.kind == "volume" {
            "local"
        } else {
            "bridge"
        },
        "--label",
        "actions.managed=true",
        "--label",
        &format!("actions.installation={}", installation(&app)),
        "--label",
        &format!("actions.project={id}"),
        "--label",
        &format!("actions.name={}", body.name),
    ]);
    args.push(name);
    docker(&args).await?;
    managed(&app, &id, &body.kind, &body.name).await?;
    Ok(Json(json!({"ok":true,"name":body.name})))
}
pub async fn validate_existing(app: &App, id: &str, options: &deployments::Options) -> Result<()> {
    for mount in &options.volumes {
        managed(app, id, "volume", &mount.name).await?;
    }
    for name in &options.networks {
        let value = managed(app, id, "network", name).await?;
        if value["Driver"] != "bridge" {
            return Err(bad("Solo se admiten redes bridge del proyecto."));
        }
    }
    Ok(())
}
pub async fn configure(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Json(options): Json<deployments::Options>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    projects::authorize(&app, headers, &id).await?;
    let _maintenance = app.inner.maintenance.read().await;
    options.validate()?;
    let _guard = app.inner.resources_lock.lock().await;
    validate_existing(&app, &id, &options).await?;
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    next.watches
        .iter_mut()
        .find(|w| w.id == id)
        .ok_or_else(internal)?
        .deployment = Some(options);
    monitoring::commit(&app, &mut store, next)?;
    Ok(Json(json!({"ok":true})))
}
pub fn run_flags(app: &App, id: &str, options: &deployments::Options) -> Vec<String> {
    let mut flags = vec![];
    for volume in &options.volumes {
        flags.extend(strings(&[
            "--mount",
            &format!(
                "type=volume,source={},target={}{}",
                physical(app, id, &volume.name),
                volume.target,
                if volume.read_only { ",readonly" } else { "" }
            ),
        ]));
    }
    for network in &options.networks {
        flags.extend(strings(&["--network", &physical(app, id, network)]));
    }
    flags
}
pub fn conflicts(a: &deployments::Options, b: &deployments::Options) -> bool {
    a.volumes.iter().any(|v| {
        b.volumes
            .iter()
            .any(|p| v.name == p.name && (!v.read_only || !p.read_only))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    fn options() -> deployments::Options {
        serde_json::from_value(json!({"directory":"./","dockerfile":"Dockerfile","port":3000}))
            .unwrap()
    }
    #[test]
    fn rejects_host_paths_reserved_targets_and_foreign_network_modes() {
        for name in [
            "",
            "-bad",
            "../host",
            "bridge,alias=x",
            "host",
            "with space",
        ] {
            // host is a legal logical resource name; it is always namespaced, never network_mode=host.
            if name != "host" {
                assert!(!valid_name(name));
            }
        }
        for target in [
            "/",
            "/var/run/docker.sock",
            "/etc",
            "/proc/self",
            "/tmp",
            "relative",
            "/a/../b",
            "/data,readonly",
            "/data//nested",
        ] {
            assert!(!valid_target(target), "{target}");
        }
        assert!(valid_target("/var/lib/postgresql/data"));
        assert!(valid_target("/app/storage"));
        let (app, _) = crate::tests::app(None);
        assert_ne!(physical(&app, "one", "data"), physical(&app, "two", "data"));
        let mut config = options();
        config.networks = vec!["host".into()];
        let flags = run_flags(&app, "one", &config);
        assert_ne!(flags[1], "host");
        config.volumes = vec![
            Mount {
                name: "data".into(),
                target: "/data".into(),
                read_only: false,
            },
            Mount {
                name: "more".into(),
                target: "/data/nested".into(),
                read_only: false,
            },
        ];
        assert!(config.validate().is_err());
    }
    #[test]
    fn installation_identity_survives_moving_the_persistent_directory() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("original");
        let moved = root.path().join("restored");
        fs::create_dir(&original).unwrap();
        let before = load_installation_id(&original).unwrap();
        fs::rename(&original, &moved).unwrap();
        let after = load_installation_id(&moved).unwrap();
        assert_eq!(before, after);
        fs::write(moved.join("installation-id"), "invalid").unwrap();
        assert!(load_installation_id(&moved).is_err());
    }
    #[test]
    fn image_references_and_writable_replacement_are_validated() {
        for image in [
            "nginx:alpine",
            "ghcr.io/team/app:v2",
            &format!("registry.example/app@sha256:{}", "a".repeat(64)),
        ] {
            assert!(valid_image(image));
        }
        for image in [
            "--privileged",
            "https://registry/app",
            "name;touch /x",
            "user:password@registry/app",
            "app\nother",
        ] {
            assert!(!valid_image(image));
        }
        let mut a = options();
        a.volumes = vec![Mount {
            name: "data".into(),
            target: "/data".into(),
            read_only: true,
        }];
        let mut b = a.clone();
        assert!(!conflicts(&a, &b));
        b.volumes[0].read_only = false;
        assert!(conflicts(&a, &b));
        b.volumes[0].name = "other".into();
        assert!(!conflicts(&a, &b));
    }
    pub(crate) async fn setup() -> (App, tempfile::TempDir, tokio::task::JoinHandle<()>, String) {
        let (base, server) = crate::tests::mock_server().await;
        let (mut app, dir) = crate::tests::app(Some(crate::tests::config()));
        Arc::get_mut(&mut app.inner).unwrap().api_base = base;
        for (key, id) in [("owner", 42), ("other", 99)] {
            app.inner.sessions.lock().await.insert(
                key.into(),
                Session {
                    token: "user-only-token".into(),
                    login: "alice".into(),
                    user_id: id,
                    expires: Instant::now() + Duration::from_secs(600),
                },
            );
        }
        let response = router(app.clone())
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
        assert_eq!(response.status(), 200);
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        let id = value["watch"]["id"].as_str().unwrap().to_owned();
        (app, dir, server, id)
    }
    async fn request(
        app: &App,
        id: &str,
        session: Option<&str>,
        path: &str,
        body: Option<Value>,
        origin: &str,
    ) -> Response {
        let mut request = Request::builder().uri(format!("/api/projects/{id}/{path}"));
        if let Some(session) = session {
            request = request.header(header::COOKIE, format!("actions_session={session}"));
        }
        let payload = if let Some(body) = body {
            request = request
                .method("POST")
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        } else {
            Body::empty()
        };
        router(app.clone())
            .oneshot(request.body(payload).unwrap())
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn resource_endpoints_reject_foreign_users_and_unsafe_configuration_before_docker() {
        let (app, _dir, server, id) = setup().await;
        assert_eq!(
            request(&app, &id, None, "resources", None, "")
                .await
                .status(),
            401
        );
        assert_eq!(
            request(&app, &id, Some("other"), "resources", None, "")
                .await
                .status(),
            404
        );
        assert_eq!(
            request(
                &app,
                &id,
                Some("owner"),
                "resources",
                Some(json!({"kind":"volume","name":"data"})),
                "https://other.example"
            )
            .await
            .status(),
            403
        );
        assert_eq!(
            request(
                &app,
                &id,
                Some("owner"),
                "resources",
                Some(json!({"kind":"network","name":"../host"})),
                "http://localhost:5175"
            )
            .await
            .status(),
            400
        );
        let mut input = serde_json::to_value(options()).unwrap();
        input["volumes"] = json!([{"name":"data","target":"/var/run/docker.sock"}]);
        assert_eq!(
            request(
                &app,
                &id,
                Some("owner"),
                "container",
                Some(input),
                "http://localhost:5175"
            )
            .await
            .status(),
            400
        );
        assert_eq!(
            request(
                &app,
                &id,
                Some("owner"),
                "container",
                Some(serde_json::to_value(options()).unwrap()),
                "http://localhost:5175"
            )
            .await
            .status(),
            200
        );
        assert!(
            app.inner.monitoring.lock().await.watches[0]
                .deployment
                .is_some()
        );
        server.abort();
    }
    #[tokio::test]
    #[ignore = "requires Docker; creates only disposable project-scoped verification resources"]
    async fn docker_named_volume_survives_replacement_and_networks_are_project_scoped() {
        let (app, _dir, server, id) = setup().await;
        if inspect("image", "busybox:1.37").await.is_err() {
            docker(&strings(&["pull", "busybox:1.37"])).await.unwrap();
        }
        for (kind, name) in [
            ("volume", "verify-data"),
            ("network", "verify-net"),
            ("network", "verify-second"),
        ] {
            assert_eq!(
                request(
                    &app,
                    &id,
                    Some("owner"),
                    "resources",
                    Some(json!({"kind":kind,"name":name})),
                    "http://localhost:5175"
                )
                .await
                .status(),
                200
            );
        }
        let mut configuration = options();
        configuration.image = Some("busybox:1.37".into());
        configuration.volumes = vec![Mount {
            name: "verify-data".into(),
            target: "/data".into(),
            read_only: false,
        }];
        configuration.networks = vec!["verify-net".into(), "verify-second".into()];
        assert_eq!(
            request(
                &app,
                &id,
                Some("owner"),
                "container",
                Some(serde_json::to_value(&configuration).unwrap()),
                "http://localhost:5175"
            )
            .await
            .status(),
            200
        );
        let mut flags = strings(&["run", "--rm", "--read-only", "--cap-drop", "ALL"]);
        flags.extend(run_flags(&app, &id, &configuration));
        flags.extend(strings(&[
            "busybox:1.37",
            "sh",
            "-c",
            "printf persisted > /data/check",
        ]));
        docker(&flags).await.unwrap();
        configuration.volumes[0].read_only = true;
        let mut flags = strings(&["run", "--rm", "--read-only", "--cap-drop", "ALL"]);
        flags.extend(run_flags(&app, &id, &configuration));
        flags.extend(strings(&["busybox:1.37", "cat", "/data/check"]));
        assert_eq!(docker(&flags).await.unwrap(), "persisted");
        let response = request(&app, &id, Some("owner"), "resources", None, "").await;
        assert_eq!(response.status(), 200);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["volumes"].as_array().unwrap().len(), 1);
        assert_eq!(body["networks"].as_array().unwrap().len(), 2);
        assert!(!body.to_string().contains("Mountpoint"));
        let mut other = configuration.clone();
        other.networks = vec!["missing".into()];
        assert!(validate_existing(&app, &id, &other).await.is_err());
        // Delete only the disposable resources created by this test after ownership validation.
        for (kind, name) in [
            ("volume", "verify-data"),
            ("network", "verify-net"),
            ("network", "verify-second"),
        ] {
            managed(&app, &id, kind, name).await.unwrap();
            docker(&strings(&[kind, "rm", &physical(&app, &id, name)]))
                .await
                .unwrap();
        }
        server.abort();
    }
}
