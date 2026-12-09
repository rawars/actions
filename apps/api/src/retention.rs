//! Project-scoped, conservative cleanup. Never invokes global prune or force removal.
use super::*;
use axum::extract::Path as RoutePath;
use std::collections::HashSet;
use tokio::process::Command;
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub enabled: bool,
    pub keep_deployments: usize,
    pub keep_successful: usize,
    pub deployment_days: u64,
    pub log_days: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            keep_deployments: 20,
            keep_successful: 5,
            deployment_days: 30,
            log_days: 7,
        }
    }
}
impl Policy {
    fn validate(&self) -> Result<()> {
        if !(1..=1000).contains(&self.keep_deployments)
            || !(1..=20).contains(&self.keep_successful)
            || self.keep_successful > self.keep_deployments
            || !(1..=3650).contains(&self.deployment_days)
            || !(1..=3650).contains(&self.log_days)
        {
            return Err(bad(
                "Usa entre 1 y 1000 despliegues, de 1 a 20 versiones para rollback y de 1 a 3650 días. Las versiones para rollback no pueden superar el total.",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    policy: Policy,
    last_run: Option<Report>,
    #[serde(default)]
    cursor: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Report {
    at: u64,
    deleted: Vec<String>,
    logs_cleared: Vec<String>,
    images_removed: usize,
    skipped: Vec<String>,
}
#[derive(Serialize)]
struct Plan {
    delete: Vec<String>,
    clear_logs: Vec<String>,
    protected: Vec<String>,
    blocked: bool,
}
fn terminal(status: &str) -> bool {
    matches!(status, "failed" | "interrupted" | "superseded")
}
fn plan(jobs: &[deployments::Deployment], project: &str, policy: &Policy, now: u64) -> Plan {
    let mut ordered = jobs
        .iter()
        .filter(|j| j.watch_id == project)
        .collect::<Vec<_>>();
    ordered.sort_by_key(|j| std::cmp::Reverse((j.created_at, j.id.clone())));
    let mut protected: HashSet<String> = jobs
        .iter()
        .filter(|j| !terminal(&j.status))
        .map(|j| j.id.clone())
        .collect();
    for j in jobs
        .iter()
        .filter(|j| !terminal(&j.status) || !j.paused_predecessors.is_empty())
    {
        protected.insert(j.id.clone());
        if let Some(id) = &j.rollback_of {
            protected.insert(id.clone());
        }
        protected.extend(j.paused_predecessors.iter().cloned());
    }
    for j in ordered
        .iter()
        .filter(|j| j.status == "superseded")
        .take(policy.keep_successful)
    {
        protected.insert(j.id.clone());
    }
    let blocked = ordered.iter().any(|j| {
        !matches!(
            j.status.as_str(),
            "ready" | "superseded" | "failed" | "interrupted"
        )
    });
    let mut result = Plan {
        delete: vec![],
        clear_logs: vec![],
        protected: vec![],
        blocked,
    };
    for (index, j) in ordered.iter().enumerate() {
        if protected.contains(&j.id) {
            result.protected.push(j.id.clone());
            continue;
        }
        if terminal(&j.status)
            && (index >= policy.keep_deployments
                || j.updated_at < now.saturating_sub(policy.deployment_days * 86400))
        {
            result.delete.push(j.id.clone());
        }
        if terminal(&j.status)
            && !j.logs_expired
            && j.updated_at < now.saturating_sub(policy.log_days * 86400)
        {
            result.clear_logs.push(j.id.clone());
        }
    }
    result
}
fn load(app: &App, project: &str) -> Result<Saved> {
    use rusqlite::OptionalExtension;
    let c = database::open(&app.inner.data).map_err(|_| internal())?;
    let text: Option<String> = c
        .query_row(
            "SELECT payload FROM retention_policies WHERE project_id=?1",
            [project],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| internal())?;
    text.map(|s| serde_json::from_str(&s).map_err(|_| internal()))
        .transpose()
        .map(|s| s.unwrap_or_default())
}
fn persist(app: &App, project: &str, value: &Saved) -> Result<()> {
    database::open(&app.inner.data).map_err(|_|internal())?.execute("INSERT INTO retention_policies VALUES(?1,?2) ON CONFLICT(project_id) DO UPDATE SET payload=excluded.payload",rusqlite::params![project,serde_json::to_string(value).map_err(|_|internal())?]).map_err(|_|internal())?;
    Ok(())
}
pub async fn get(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(project): RoutePath<String>,
) -> Result<Json<Value>> {
    projects::authorize(&app, headers, &project).await?;
    let saved = load(&app, &project)?;
    let store = app.inner.monitoring.lock().await;
    Ok(Json(
        json!({"policy":saved.policy,"last_run":saved.last_run,"plan":plan(&store.deployments,&project,&saved.policy,monitoring::now())}),
    ))
}
pub async fn save(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(project): RoutePath<String>,
    Json(policy): Json<Policy>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    projects::authorize(&app, headers, &project).await?;
    policy.validate()?;
    let _guard = app.inner.maintenance.read().await;
    let mut saved = load(&app, &project)?;
    saved.policy = policy;
    persist(&app, &project, &saved)?;
    Ok(Json(json!({"ok":true})))
}
async fn docker(args: &[&str]) -> std::result::Result<String, String> {
    let output = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new("docker")
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Docker excedió el tiempo permitido".to_owned())?
    .map_err(|_| "Docker no está disponible".to_owned())?;
    if !output.status.success() {
        return Err("Docker no pudo retirar el recurso sin forzarlo".into());
    }
    if output.stdout.len() > 4 * 1024 * 1024 {
        return Err("Respuesta de Docker demasiado grande".into());
    }
    String::from_utf8(output.stdout).map_err(|_| "Respuesta de Docker inválida".into())
}
async fn remove_container(
    app: &App,
    job: &deployments::Deployment,
) -> std::result::Result<(), String> {
    let name = format!("actions-{}", job.id);
    let found = docker(&[
        "container",
        "ls",
        "-a",
        "--filter",
        &format!("name=^/{name}$"),
        "--format",
        "{{.Names}}",
    ])
    .await?;
    if found.trim().is_empty() {
        return Ok(());
    }
    let values: Vec<Value> = serde_json::from_str(&docker(&["container", "inspect", &name]).await?)
        .map_err(|_| "Inspección inválida")?;
    let value = values.first().ok_or("Contenedor no encontrado")?;
    let labels = &value["Config"]["Labels"];
    if labels["actions.managed"] != "true"
        || labels["actions.watch"] != job.watch_id
        || labels["actions.installation"] != app.inner.instance_id
        || value["State"]["Running"] != false
    {
        return Err("Contenedor activo o sin propiedad verificable; conservado".into());
    }
    let immutable = value["Id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Identificador de contenedor inválido")?;
    docker(&["container", "rm", immutable]).await?;
    Ok(())
}
fn valid_image_id(id: &str) -> bool {
    id.strip_prefix("sha256:")
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn owned_image(app: &App, job: &deployments::Deployment, value: &Value) -> bool {
    let labels = &value["Config"]["Labels"];
    let Some(origin) = labels["actions.deployment"].as_str() else {
        return false;
    };
    labels["actions.managed"] == "true"
        && labels["actions.project"] == job.watch_id
        && labels["actions.installation"] == app.inner.instance_id
        && origin.len() == 64
        && origin.bytes().all(|b| b.is_ascii_hexdigit())
        && value["RepoTags"]
            .as_array()
            .is_some_and(|tags| tags.len() == 1 && tags[0] == format!("actions-build:{origin}"))
}
async fn remove_image(
    app: &App,
    job: &deployments::Deployment,
    retained: &[deployments::Deployment],
    configured_images: &HashSet<String>,
) -> std::result::Result<bool, String> {
    let from_tag = job.image_id.is_none();
    let reference = format!("actions-build:{}", job.id);
    let resolved = if let Some(id) = &job.image_id {
        id.clone()
    } else {
        if job.options.image.is_some() && job.rollback_of.is_none() {
            return Ok(false);
        }
        let images = docker(&[
            "image",
            "ls",
            "--all",
            "--no-trunc",
            "--quiet",
            "--filter",
            &format!("reference={reference}"),
        ])
        .await?;
        let ids = images
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect::<HashSet<_>>();
        if ids.is_empty() {
            return Ok(false);
        }
        if ids.len() != 1 {
            return Err("No se pudo resolver la imagen del despliegue".into());
        }
        ids.into_iter().next().unwrap().trim().to_owned()
    };
    let id = &resolved;
    if !valid_image_id(id) {
        return Err("Identificador de imagen inválido".into());
    }
    if configured_images.contains(&reference)
        || configured_images.contains(id)
        || job
            .image_reference
            .as_ref()
            .is_some_and(|r| configured_images.contains(r))
        || retained.iter().any(|j| {
            j.image_id.as_ref() == Some(id)
                || j.options.image.as_ref() == Some(&reference)
                || j.options.image.as_ref() == Some(id)
                || j.options
                    .image
                    .as_ref()
                    .is_some_and(|r| job.image_reference.as_ref() == Some(r))
        })
    {
        return Ok(false);
    }
    // Registry images are not owned by Actions and are never removed.
    if !from_tag
        && !job
            .image_reference
            .as_ref()
            .is_some_and(|r| r.starts_with("actions-build:"))
        && job.rollback_of.is_none()
    {
        return Ok(false);
    }
    let listed = docker(&["image", "ls", "--all", "--no-trunc", "--quiet"]).await?;
    if !listed.lines().any(|line| line.trim() == id) {
        return Ok(false);
    }
    let values: Vec<Value> = serde_json::from_str(&docker(&["image", "inspect", id]).await?)
        .map_err(|_| "Inspección de imagen inválida")?;
    if from_tag
        && !values
            .first()
            .is_some_and(|v| v["RepoTags"] == json!([reference]))
    {
        return Err("La etiqueta de imagen cambió durante la limpieza; conservada".into());
    }
    if !values.first().is_some_and(|v| owned_image(app, job, v)) {
        if job.rollback_of.is_some()
            && values.first().is_some_and(|v| {
                let labels = &v["Config"]["Labels"];
                labels["actions.managed"] != "true"
                    || labels["actions.project"] != job.watch_id
                    || labels["actions.installation"]
                        .as_str()
                        .is_some_and(|id| id != app.inner.instance_id)
            })
        {
            return Ok(false);
        }
        return Err(
            "Imagen antigua o compartida sin propiedad exclusiva verificable; conservada".into(),
        );
    }
    let containers = docker(&[
        "container",
        "ls",
        "-a",
        "--filter",
        &format!("ancestor={id}"),
        "--format",
        "{{.ID}}",
    ])
    .await?;
    if !containers.trim().is_empty() {
        return Err("Imagen utilizada por un contenedor; conservada".into());
    }
    docker(&["image", "rm", id]).await?;
    Ok(true)
}
async fn execute(app: &App, project: &str) -> Result<Report> {
    let _guard = app.inner.maintenance.try_write().map_err(|_| {
        Error(
            StatusCode::CONFLICT,
            "Hay un despliegue u otra operación en curso. Inténtalo al terminar.",
        )
    })?;
    let mut saved = load(app, project)?;
    let (jobs, configured_images) = {
        let store = app.inner.monitoring.lock().await;
        (
            store.deployments.clone(),
            store
                .watches
                .iter()
                .filter_map(|w| w.deployment.as_ref().and_then(|d| d.image.clone()))
                .collect::<HashSet<_>>(),
        )
    };
    let plan = plan(&jobs, project, &saved.policy, monitoring::now());
    if plan.blocked {
        return Err(Error(
            StatusCode::CONFLICT,
            "Hay un despliegue activo o una recuperación pendiente en este proyecto.",
        ));
    }
    let mut report = Report {
        at: monitoring::now(),
        ..Default::default()
    };
    let started = Instant::now();
    let mut candidates = plan.delete.iter().rev().collect::<Vec<_>>();
    if let Some(position) = saved
        .cursor
        .as_ref()
        .and_then(|id| candidates.iter().position(|v| *v == id))
    {
        let size = candidates.len();
        candidates.rotate_left((position + 1) % size);
    }
    for id in candidates.into_iter().take(10) {
        saved.cursor = Some(id.clone());
        if started.elapsed() > Duration::from_secs(90) {
            break;
        }
        let job = jobs.iter().find(|j| &j.id == id).ok_or_else(internal)?;
        // Each completed record remains a durable reference until Docker cleanup succeeds.
        let retained = jobs
            .iter()
            .filter(|j| &j.id != id && !report.deleted.contains(&j.id))
            .cloned()
            .collect::<Vec<_>>();
        let result = async {
            remove_container(app, job).await?;
            remove_image(app, job, &retained, &configured_images).await
        }
        .await;
        match result {
            Ok(removed) => {
                report.images_removed += usize::from(removed);
                report.deleted.push(id.clone());
            }
            Err(reason) => report
                .skipped
                .push(format!("{}: {reason}", &id[..id.len().min(12)])),
        }
    }
    {
        let mut store = app.inner.monitoring.lock().await;
        let mut next = store.clone();
        next.deployments.retain(|j| !report.deleted.contains(&j.id));
        for j in &mut next.deployments {
            if plan.clear_logs.contains(&j.id) {
                j.logs.clear();
                j.logs_expired = true;
                if let Some(run) = &mut j.pipeline {
                    for step in &mut run.steps {
                        step.logs.clear();
                    }
                }
                report.logs_cleared.push(j.id.clone());
            }
        }
        saved.last_run = Some(report.clone());
        database::monitoring_save_with_retention(
            &app.inner.data,
            &next,
            project,
            &serde_json::to_value(&saved).map_err(|_| internal())?,
        )
        .map_err(|_| internal())?;
        *store = next;
    }
    Ok(report)
}
pub async fn clean(
    State(app): State<App>,
    headers: HeaderMap,
    RoutePath(project): RoutePath<String>,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    projects::authorize(&app, headers, &project).await?;
    Ok(Json(json!({"report":execute(&app,&project).await?})))
}
pub async fn worker(app: App) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let projects = app
            .inner
            .monitoring
            .lock()
            .await
            .watches
            .iter()
            .map(|w| w.id.clone())
            .collect::<Vec<_>>();
        for project in projects {
            if let Ok(saved) = load(&app, &project)
                && saved.policy.enabled
                && saved
                    .last_run
                    .as_ref()
                    .is_none_or(|r| r.at.saturating_add(3600) <= monitoring::now())
            {
                let _ = execute(&app, &project).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn job(id: &str, status: &str, at: u64) -> deployments::Deployment {
        let mut job = crate::analytics::tests::job();
        job.id = id.into();
        job.watch_id = "project".into();
        job.status = status.into();
        job.created_at = at;
        job.updated_at = at;
        job
    }
    #[test]
    fn planner_protects_active_rollbacks_and_recovery_references_and_scopes_projects() {
        let now = 100 * 86400;
        let policy = Policy {
            keep_deployments: 2,
            keep_successful: 2,
            deployment_days: 10,
            log_days: 5,
            ..Default::default()
        };
        let mut active = job("active", "ready", now - 100);
        active.rollback_of = Some("origin".into());
        let newest = job("newest", "superseded", now - 200);
        let oldest = job("old", "superseded", 1);
        let origin = job("origin", "superseded", 2);
        let failed = job("failure", "failed", 3);
        let mut foreign = job("foreign", "failed", 1);
        foreign.watch_id = "other".into();
        let list = vec![oldest, foreign, active, newest, origin, failed];
        let result = plan(&list, "project", &policy, now);
        assert_eq!(result.delete, vec!["failure", "old"]);
        assert!(result.protected.contains(&"active".into()));
        assert!(result.protected.contains(&"origin".into()));
        assert!(result.protected.contains(&"newest".into()));
        assert!(!result.blocked);
        let mut recovering = job("pending", "recovery_pending", now);
        recovering.paused_predecessors.push("old".into());
        let mut jobs = list;
        jobs.push(recovering);
        let result = plan(&jobs, "project", &policy, now);
        assert!(result.blocked);
        assert!(!result.delete.contains(&"old".into()));
    }
    #[test]
    fn invalid_policies_and_foreign_or_shared_images_are_rejected() {
        assert!(!Policy::default().enabled);
        assert!(
            Policy {
                keep_successful: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Policy {
                log_days: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        let (app, _dir) = crate::tests::app(None);
        let job = job(&"a".repeat(64), "failed", 1);
        let mut image = json!({"Config":{"Labels":{"actions.managed":"true","actions.project":"project","actions.installation":app.inner.instance_id,"actions.deployment":job.id}},"RepoTags":[format!("actions-build:{}",job.id)]});
        assert!(owned_image(&app, &job, &image));
        image["RepoTags"] = json!(["another:tag"]);
        assert!(!owned_image(&app, &job, &image));
        image["Config"]["Labels"]["actions.installation"] = json!("foreign");
        assert!(!owned_image(&app, &job, &image));
    }
    #[tokio::test]
    async fn endpoints_enforce_owner_origin_and_serialize_cleanup_with_deployments() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (app, _dir, server, project) = crate::resources::tests::setup().await;
        let api = router(app.clone());
        for (user, origin, status) in [
            ("other", "http://localhost:5175", 404),
            ("owner", "https://other.example", 403),
            ("owner", "http://localhost:5175", 200),
        ] {
            let response = api
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/projects/{project}/retention"))
                        .header(header::COOKIE, format!("actions_session={user}"))
                        .header(header::ORIGIN, origin)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(serde_json::to_vec(&Policy::default()).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
        }
        let guard = app.inner.maintenance.read().await;
        assert!(matches!(
            execute(&app, &project).await,
            Err(Error(StatusCode::CONFLICT, _))
        ));
        drop(guard);
        execute(&app, &project).await.unwrap();
        assert!(load(&app, &project).unwrap().last_run.is_some());
        server.abort();
    }
    #[tokio::test]
    #[ignore = "requires Docker; creates only disposable labelled cleanup verification resources"]
    async fn docker_cleanup_removes_owned_image_but_preserves_in_use_images_and_protected_history()
    {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;
        async fn request(
            app: &App,
            project: &str,
            method: &str,
            suffix: &str,
            body: Value,
        ) -> Value {
            let response = router(app.clone())
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(format!("/api/projects/{project}/retention{suffix}"))
                        .header(header::COOKIE, "actions_session=owner")
                        .header(header::ORIGIN, "http://localhost:5175")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(serde_json::to_vec(&body).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap()
        }
        let (app, dir, server, project) = crate::resources::tests::setup().await;
        let mut expired = job(&random(), "superseded", 1);
        expired.watch_id = project.clone();
        expired.image_reference = Some(format!("actions-build:{}", expired.id));
        fs::write(
            dir.path().join("Dockerfile"),
            "FROM busybox:1.37\nCMD [\"true\"]\n",
        )
        .unwrap();
        let output = Command::new("docker")
            .args([
                "build",
                "--label",
                "actions.managed=true",
                "--label",
                &format!("actions.installation={}", app.inner.instance_id),
                "--label",
                &format!("actions.project={project}"),
                "--label",
                &format!("actions.deployment={}", expired.id),
                "-t",
                expired.image_reference.as_ref().unwrap(),
                dir.path().to_str().unwrap(),
            ])
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let image = docker(&[
            "image",
            "inspect",
            "--format",
            "{{.Id}}",
            expired.image_reference.as_ref().unwrap(),
        ])
        .await
        .unwrap()
        .trim()
        .to_owned();
        expired.image_id = Some(image.clone());
        let consumer = format!("retention-consumer-{}", random());
        docker(&["create", "--name", &consumer, &image, "true"])
            .await
            .unwrap();
        // BuildKit may keep base layers only in its cache on a clean Docker engine.
        let pull = Command::new("docker")
            .args(["pull", "busybox:1.37"])
            .output()
            .await
            .unwrap();
        assert!(
            pull.status.success(),
            "{}",
            String::from_utf8_lossy(&pull.stderr)
        );
        let external_id = docker(&["image", "inspect", "--format", "{{.Id}}", "busybox:1.37"])
            .await
            .unwrap()
            .trim()
            .to_owned();
        let mut external = job(&random(), "failed", 2);
        external.watch_id = project.clone();
        external.rollback_of = Some(random());
        external.image_id = Some(external_id.clone());
        external.image_reference = Some(external_id.clone());
        let candidate = format!("actions-{}", expired.id);
        docker(&[
            "create",
            "--name",
            &candidate,
            "--label",
            "actions.managed=true",
            "--label",
            &format!("actions.watch={project}"),
            "--label",
            &format!("actions.installation={}", app.inner.instance_id),
            &image,
            "true",
        ])
        .await
        .unwrap();
        let mut active = job(&random(), "ready", monitoring::now());
        active.watch_id = project.clone();
        active.image_id = Some(format!("sha256:{}", "b".repeat(64)));
        let mut rollback = job(&random(), "superseded", monitoring::now() - 1);
        rollback.watch_id = project.clone();
        let mut logs_only = job(&random(), "failed", monitoring::now() - 2 * 86400);
        logs_only.watch_id = project.clone();
        logs_only.logs = vec!["expired test output".into()];
        let original_timestamp = logs_only.updated_at;
        app.inner.monitoring.lock().await.deployments = vec![
            logs_only.clone(),
            expired.clone(),
            external.clone(),
            active.clone(),
            rollback.clone(),
        ];
        request(
            &app,
            &project,
            "POST",
            "",
            json!({
                "enabled": false, "keep_deployments": 20, "keep_successful": 1,
                "deployment_days": 30, "log_days": 1
            }),
        )
        .await;
        let preview = request(&app, &project, "GET", "", Value::Null).await;
        assert_eq!(preview["plan"]["delete"].as_array().unwrap().len(), 2);
        assert!(
            preview["plan"]["clear_logs"]
                .as_array()
                .unwrap()
                .contains(&json!(logs_only.id))
        );
        assert!(
            preview["plan"]["protected"]
                .as_array()
                .unwrap()
                .contains(&json!(active.id))
        );
        assert!(
            preview["plan"]["protected"]
                .as_array()
                .unwrap()
                .contains(&json!(rollback.id))
        );
        let result = request(&app, &project, "POST", "/cleanup", Value::Null).await;
        let report: Report = serde_json::from_value(result["report"].clone()).unwrap();
        assert!(report.logs_cleared.contains(&logs_only.id));
        let persisted = monitoring::load(dir.path()).unwrap();
        let cleared = persisted
            .deployments
            .iter()
            .find(|j| j.id == logs_only.id)
            .unwrap();
        assert!(cleared.logs_expired && cleared.logs.is_empty());
        assert_eq!(cleared.updated_at, original_timestamp);
        let after = request(&app, &project, "GET", "", Value::Null).await;
        assert_eq!(after["last_run"]["at"], json!(report.at));
        assert!(
            !after["plan"]["clear_logs"]
                .as_array()
                .unwrap()
                .contains(&json!(logs_only.id))
        );
        assert_eq!(report.deleted, vec![external.id.clone()]);
        assert!(docker(&["image", "inspect", &external_id]).await.is_ok());
        assert!(docker(&["container", "inspect", &candidate]).await.is_err());
        assert_eq!(report.skipped.len(), 1);
        assert!(
            app.inner
                .monitoring
                .lock()
                .await
                .deployments
                .iter()
                .any(|j| j.id == expired.id)
        );
        docker(&["container", "rm", &consumer]).await.unwrap();
        // Simulate a crash after tagging the built image, before image_id was saved.
        {
            let mut store = app.inner.monitoring.lock().await;
            let j = store
                .deployments
                .iter_mut()
                .find(|j| j.id == expired.id)
                .unwrap();
            j.image_id = None;
            j.image_reference = None;
        }
        let report = execute(&app, &project).await.unwrap();
        assert_eq!(report.deleted, vec![expired.id.clone()]);
        assert_eq!(report.images_removed, 1);
        let restored = monitoring::load(dir.path()).unwrap();
        assert_eq!(restored.deployments.len(), 3);
        assert!(restored.deployments.iter().any(|j| j.id == rollback.id));
        assert!(restored.deployments.iter().any(|j| j.id == active.id));
        assert!(docker(&["image", "inspect", &image]).await.is_err());
        server.abort();
    }
}
