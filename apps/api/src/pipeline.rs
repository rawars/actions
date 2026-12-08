//! Versioned repository pipelines; commands only run inside bounded Docker test containers.
use super::*;
use deployments::{Deployment, Options};
fn dot() -> String {
    ".".into()
}
fn timeout() -> u64 {
    300
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub version: u8,
    #[serde(default)]
    pub tests: Vec<Test>,
    pub build: Build,
    pub deploy: Deploy,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
    pub name: String,
    pub image: String,
    pub run: String,
    #[serde(default = "dot")]
    pub directory: String,
    #[serde(default = "timeout")]
    pub timeout_seconds: u64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    #[serde(default = "dot")]
    pub context: String,
    pub dockerfile: Option<String>,
    pub image: Option<String>,
    pub target: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deploy {
    pub port: u16,
    #[serde(default)]
    pub volumes: Vec<resources::Mount>,
    #[serde(default)]
    pub networks: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Run {
    pub file: String,
    pub digest: String,
    pub version: u8,
    pub definition: Spec,
    pub steps: Vec<Step>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub started_at_ms: Option<u64>,
    pub finished_at_ms: Option<u64>,
    pub logs: Vec<String>,
    pub container: Option<String>,
}
fn millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Spec {
    pub fn options(&self) -> Options {
        Options {
            directory: self.build.context.clone(),
            dockerfile: self.build.dockerfile.clone().unwrap_or("Dockerfile".into()),
            port: self.deploy.port,
            image: self.build.image.clone(),
            volumes: self.deploy.volumes.clone(),
            networks: self.deploy.networks.clone(),
        }
    }
    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(bad("El pipeline requiere version: 1."));
        }
        self.options().validate()?;
        if self.tests.len() > 8
            || self
                .tests
                .iter()
                .try_fold(0u64, |sum, t| sum.checked_add(t.timeout_seconds))
                .is_none_or(|sum| sum > 1800)
        {
            return Err(bad(
                "El pipeline admite hasta 8 tests y 1800 segundos de presupuesto total.",
            ));
        }
        if self.build.image.is_some()
            && (self.build.dockerfile.is_some()
                || self.build.target.is_some()
                || self.build.context != ".")
        {
            return Err(bad(
                "build.image no se combina con context, dockerfile o target.",
            ));
        }
        if self.build.target.as_ref().is_some_and(|t| {
            t.is_empty()
                || t.len() > 63
                || t.starts_with('-')
                || !t
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        }) {
            return Err(bad("El target del Dockerfile no es válido."));
        }
        let mut names = std::collections::HashSet::new();
        for test in &self.tests {
            if test.name.trim().is_empty()
                || test.name.len() > 80
                || test.name.chars().any(char::is_control)
                || !names.insert(test.name.clone())
                || !resources::valid_image(&test.image)
                || !deployments::safe_path(&test.directory, true)
                || test.run.trim().is_empty()
                || test.run.len() > 8192
                || test.run.contains('\0')
                || !(1..=900).contains(&test.timeout_seconds)
            {
                return Err(bad(
                    "Revisa nombre, imagen, run, directory y timeout_seconds de los tests.",
                ));
            }
        }
        Ok(())
    }
}
pub fn parse(text: &str) -> Result<Spec> {
    if text.len() > 32768 {
        return Err(bad("El pipeline supera los 32 KB."));
    }
    let options = serde_saphyr::options! { with_snippet:false, strict_booleans:true, reject_unsupported_tags:true,
        budget:serde_saphyr::budget! {max_depth:16,max_documents:1,max_nodes:2048,max_events:8192,max_aliases:0,max_anchors:0,max_merge_keys:0,max_total_scalar_bytes:32768,max_total_comment_bytes:32768},
    };
    let spec:Spec=serde_saphyr::from_str_with_options(text,options).map_err(|_|bad("YAML inválido: revisa el esquema, campos duplicados y tipos del pipeline. No se admiten anchors, includes ni múltiples documentos."))?;
    spec.validate()?;
    Ok(spec)
}
pub fn load(root: &Path) -> Result<Option<Run>> {
    let files = ["actions.yaml", "actions.yml"]
        .into_iter()
        .filter(|file| root.join(file).exists())
        .collect::<Vec<_>>();
    if files.len() > 1 {
        return Err(bad("Usa solo actions.yaml o actions.yml, no ambos."));
    }
    let Some(file) = files.first() else {
        return Ok(None);
    };
    let path = root.join(file);
    let meta = fs::symlink_metadata(&path).map_err(|_| internal())?;
    if !meta.file_type().is_file() || meta.len() > 32768 {
        return Err(bad(
            "El pipeline debe ser un archivo regular de hasta 32 KB.",
        ));
    }
    let text =
        fs::read_to_string(path).map_err(|_| bad("No se pudo leer el pipeline como UTF-8."))?;
    parsed_run(file, &text).map(Some)
}
fn parsed_run(file: &str, text: &str) -> Result<Run> {
    let spec = parse(text)?;
    let mut steps = spec
        .tests
        .iter()
        .enumerate()
        .map(|(i, t)| step(&format!("test-{i}"), &t.name, "test"))
        .collect::<Vec<_>>();
    if steps.is_empty() {
        let mut skipped = step("tests", "Sin tests definidos", "test");
        skipped.status = "skipped".into();
        steps.push(skipped);
    }
    steps.push(step(
        "build",
        if spec.build.image.is_some() {
            "Obtener imagen"
        } else {
            "Construir imagen"
        },
        "build",
    ));
    steps.push(step("deploy", "Desplegar y verificar", "deploy"));
    Ok(Run {
        file: file.to_string(),
        digest: format!("{:x}", Sha256::digest(text.as_bytes())),
        version: 1,
        definition: spec,
        steps,
    })
}
pub async fn fetch(app: &App, job: &Deployment, watch: &monitoring::Watch) -> Result<Option<Run>> {
    let config = app.config().await?;
    let token = app.installation_token(&config, watch).await?;
    fetch_with_token(app, &job.repository, &job.sha, &token).await
}
async fn fetch_with_token(
    app: &App,
    repository: &str,
    sha: &str,
    token: &str,
) -> Result<Option<Run>> {
    let mut found = None;
    for file in ["actions.yaml", "actions.yml"] {
        let mut response = app
            .inner
            .http
            .get(format!(
                "{}/repos/{repository}/contents/{file}",
                app.inner.api_base
            ))
            .query(&[("ref", sha)])
            .bearer_auth(token)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("Accept", "application/vnd.github.object+json")
            .send()
            .await
            .map_err(|_| internal())?;
        if response.status() == StatusCode::NOT_FOUND {
            continue;
        }
        if response.status() != StatusCode::OK {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "No se pudo comprobar el pipeline del commit en GitHub.",
            ));
        }
        let mut bytes = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| internal())? {
            if bytes.len() + chunk.len() > 65536 {
                return Err(bad("El pipeline supera el límite de lectura permitido."));
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| internal())?;
        if value["type"] != "file"
            || value["size"].as_u64().is_none_or(|n| n > 32768)
            || value["encoding"] != "base64"
        {
            return Err(bad(
                "El pipeline de GitHub debe ser un archivo de hasta 32 KB.",
            ));
        }
        let encoded = value["content"]
            .as_str()
            .ok_or_else(internal)?
            .split_whitespace()
            .collect::<String>();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| internal())?;
        let text = String::from_utf8(raw).map_err(|_| bad("El pipeline debe usar UTF-8."))?;
        if found.is_some() {
            return Err(bad("Usa solo actions.yaml o actions.yml, no ambos."));
        }
        found = Some(parsed_run(file, &text)?);
    }
    Ok(found)
}
fn step(id: &str, name: &str, kind: &str) -> Step {
    Step {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
        status: "pending".into(),
        started_at_ms: None,
        finished_at_ms: None,
        logs: vec![],
        container: None,
    }
}
async fn change(app: &App, id: &str, mutate: impl FnOnce(&mut Deployment)) -> Result<()> {
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    let job = next
        .deployments
        .iter_mut()
        .find(|d| d.id == id)
        .ok_or_else(internal)?;
    mutate(job);
    job.updated_at = monitoring::now();
    monitoring::commit(app, &mut store, next)
}
pub async fn install(app: &App, job: &mut Deployment, run: Run) -> Result<()> {
    job.options = run.definition.options();
    job.pipeline = Some(run);
    let snapshot = job.clone();
    change(app, &job.id, |current| {
        current.options = snapshot.options;
        current.pipeline = snapshot.pipeline;
    })
    .await
}
pub async fn begin(
    app: &App,
    id: &str,
    step_id: &str,
    status: &str,
    container: Option<String>,
) -> Result<()> {
    change(app, id, |job| {
        job.status = status.into();
        if let Some(p) = &mut job.pipeline
            && let Some(step) = p.steps.iter_mut().find(|s| s.id == step_id)
        {
            step.status = "running".into();
            step.started_at_ms = Some(millis());
            step.container = container;
        }
    })
    .await
}
pub async fn finish(app: &App, id: &str, step_id: &str) -> Result<()> {
    change(app, id, |job| {
        if let Some(p) = &mut job.pipeline
            && let Some(step) = p.steps.iter_mut().find(|s| s.id == step_id)
        {
            step.status = "passed".into();
            step.finished_at_ms = Some(millis());
        }
    })
    .await
}
pub fn published(job: &mut Deployment) {
    if let Some(run) = &mut job.pipeline
        && let Some(step) = run.steps.iter_mut().find(|s| s.id == "deploy")
    {
        step.status = "passed".into();
        step.finished_at_ms = Some(millis());
        step.logs
            .push("Publicación y comprobación HTTP completadas.".into());
    }
}
fn mark_failed(job: &mut Deployment, interrupted: bool, at: u64) {
    if let Some(p) = &mut job.pipeline {
        for step in &mut p.steps {
            if step.status == "running" {
                step.status = if interrupted { "interrupted" } else { "failed" }.into();
                step.finished_at_ms = Some(at.max(step.started_at_ms.unwrap_or(at)));
            } else if step.status == "pending" {
                step.status = "skipped".into();
            }
        }
    }
}
pub async fn fail(app: &App, id: &str, interrupted: bool) -> Result<()> {
    change(app, id, |job| mark_failed(job, interrupted, millis())).await
}
pub async fn failed(app: &App, id: &str, message: &str) -> Result<()> {
    change(app, id, |job| {
        mark_failed(job, false, millis());
        if job.status != "recovery_pending" {
            job.status = "failed".into();
        }
        if job.logs.last().is_none_or(|line| line != message) {
            job.logs.push(message.chars().take(4096).collect());
            if job.logs.len() > 2000 {
                job.logs.remove(0);
            }
        }
    })
    .await
}
pub async fn reconcile(app: &App) -> Result<()> {
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    let mut changed = false;
    for job in &mut next.deployments {
        if matches!(job.status.as_str(), "failed" | "interrupted")
            && job.pipeline.as_ref().is_some_and(|p| {
                p.steps
                    .iter()
                    .any(|s| matches!(s.status.as_str(), "running" | "pending"))
            })
        {
            mark_failed(job, job.status == "interrupted", job.updated_at * 1000);
            changed = true;
        }
    }
    if changed {
        monitoring::commit(app, &mut store, next)?;
    }
    Ok(())
}
fn copy_tree(source: &Path, dest: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        } else if kind.is_file() {
            fs::copy(entry.path(), dest.join(entry.file_name()))?;
        } else {
            return Err(std::io::Error::other(
                "Archivo no permitido en el workspace de tests.",
            ));
        }
    }
    Ok(())
}
fn workspace(app: &App, job: &Deployment, index: usize) -> PathBuf {
    app.inner
        .data
        .join("test-workspaces")
        .join(&job.id)
        .join(index.to_string())
}
fn test_name(job: &Deployment, index: usize) -> String {
    format!(
        "actions-{:x}",
        Sha256::digest(format!("pipeline-test:{}:{index}", job.id))
    )
}
struct TestWorkspace {
    path: PathBuf,
    keep: bool,
}
impl Drop for TestWorkspace {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
            if let Some(parent) = self.path.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}
pub async fn tests(app: &App, job: &Deployment, root: &Path) -> Result<()> {
    let Some(pipeline) = &job.pipeline else {
        return Ok(());
    };
    for (index, test) in pipeline.definition.tests.iter().enumerate() {
        let dest = workspace(app, job, index);
        let mut cleanup = TestWorkspace {
            path: dest.clone(),
            keep: false,
        };
        let source = root.to_path_buf();
        let destination = dest.clone();
        tokio::task::spawn_blocking(move || copy_tree(&source, &destination))
            .await
            .map_err(|_| internal())?
            .map_err(|_| {
                Error(
                    StatusCode::INSUFFICIENT_STORAGE,
                    "No se pudo preparar el workspace de tests. Comprueba el espacio disponible.",
                )
            })?;
        let name = test_name(job, index);
        let step = format!("test-{index}");
        begin(app, &job.id, &step, "testing", Some(name.clone())).await?;
        deployments::update(
            app,
            &job.id,
            None,
            Some(format!("Test: {} · {}", test.name, test.image)),
        )
        .await?;
        let result = tokio::time::timeout(Duration::from_secs(test.timeout_seconds), async {
            let path = dest.canonicalize().map_err(|_| internal())?;
            if path.to_string_lossy().contains(',') {
                return Err(bad(
                    "El directorio de datos no admite comas para montar el workspace de tests.",
                ));
            }
            let directory = format!("/workspace/{}", test.directory.trim_start_matches("./"));
            let mut args = strings(&[
                "run",
                "--pull=missing",
                "--rm",
                "--name",
                &name,
                "--label",
                "actions.managed=true",
                "--label",
                &format!("actions.pipeline-test={}", job.id),
                "--label",
                &format!("actions.watch={}", job.watch_id),
                "--read-only",
                "--tmpfs",
                "/tmp:rw,exec,nosuid,size=256m",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--memory",
                "512m",
                "--cpus",
                "1",
                "--pids-limit",
                "256",
                "--mount",
                &format!("type=bind,source={},target=/workspace", path.display()),
                "--workdir",
                &directory,
                "-e",
                "CI=true",
                "-e",
                "HOME=/tmp",
                "-e",
                "GOCACHE=/tmp/go-build",
                "-e",
                "GOMODCACHE=/tmp/go-mod",
                "--entrypoint",
                "/bin/sh",
            ]);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let m = fs::metadata(&path).map_err(|_| internal())?;
                args.extend(strings(&["--user", &format!("{}:{}", m.uid(), m.gid())]));
            }
            args.extend(strings(&[&test.image, "-ec", &test.run]));
            deployments::command(app, &job.id, &args, test.timeout_seconds)
                .await
                .map(|_| ())
        })
        .await
        .map_err(|_| {
            Error(
                StatusCode::GATEWAY_TIMEOUT,
                "El test superó timeout_seconds. La construcción y el despliegue se cancelaron.",
            )
        })
        .and_then(|v| v);
        if deployments::remove_owned(app, &name).await.is_err() {
            cleanup.keep = true;
            deployments::update(app,&job.id,Some("recovery_pending"),Some("No se pudo confirmar la retirada del contenedor de tests. El proyecto queda pendiente de recuperación.".into())).await?;
            return Err(internal());
        }
        result?;
        finish(app, &job.id, &step).await?;
    }
    let _ = fs::remove_dir_all(app.inner.data.join("test-workspaces").join(&job.id));
    Ok(())
}
fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}
pub async fn recover(app: &App, job: &Deployment) -> Result<()> {
    if let Some(run) = &job.pipeline {
        for step in &run.steps {
            if let Some(name) = &step.container {
                deployments::remove_owned(app, name).await?;
            }
        }
    }
    let _ = fs::remove_dir_all(app.inner.data.join("test-workspaces").join(&job.id));
    fail(app, &job.id, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID: &str = "version: 1\ntests:\n  - name: Unit\n    image: busybox:1.37\n    run: echo pass\nbuild:\n  dockerfile: Dockerfile\ndeploy:\n  port: 3000\n";
    #[test]
    fn strict_schema_rejects_ambiguous_unsafe_or_excessive_pipelines() {
        let spec = parse(VALID).unwrap();
        assert_eq!(spec.options().port, 3000);
        for yaml in [
            VALID.replace("version: 1", "version: 2"),
            VALID.replace("port: 3000", "port: 3000\n  privileged: true"),
            VALID.replace(
                "run: echo pass",
                "run: echo pass\n    directory: ../outside",
            ),
            VALID.replace("timeout: nope", "invalid: nope") + "\nversion: 1",
            VALID.to_owned() + "\n---\nversion: 1\n",
            VALID.replace("image: busybox:1.37", "image: !include /etc/passwd"),
            VALID.replace("run: echo pass", "run: &cmd echo pass"),
            VALID.replace(
                "run: echo pass",
                "run: echo pass\n    timeout_seconds: 18446744073709551615",
            ),
        ] {
            assert!(parse(&yaml).is_err(), "{yaml}");
        }
        assert!(parse(&"x".repeat(32769)).is_err());
        assert!(parse("version: 1\nbuild:\n  image: nginx:alpine\n  dockerfile: Dockerfile\ndeploy:\n  port: 3000\n").is_err());
        assert!(
            parse("version: 1\nbuild:\n  image: nginx:alpine\ndeploy:\n  port: 3000\n").is_ok()
        );
    }
    #[test]
    fn missing_yaml_preserves_legacy_and_duplicate_names_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).unwrap().is_none());
        fs::write(dir.path().join("actions.yaml"), VALID).unwrap();
        let run = load(dir.path()).unwrap().unwrap();
        assert_eq!(run.steps.len(), 3);
        assert_eq!(run.file, "actions.yaml");
        assert_eq!(run.steps[0].status, "pending");
        fs::write(dir.path().join("actions.yml"), VALID).unwrap();
        assert!(load(dir.path()).is_err());
    }
    #[tokio::test]
    async fn stage_failures_are_persisted_and_skip_unstarted_publication() {
        let (app, dir) = crate::tests::app(None);
        let mut job = crate::analytics::tests::job();
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("actions.yaml"), VALID).unwrap();
        install(&app, &mut job, load(root.path()).unwrap().unwrap())
            .await
            .unwrap();
        begin(&app, &job.id, "test-0", "testing", Some(test_name(&job, 0)))
            .await
            .unwrap();
        deployments::update(&app, &job.id, None, Some("assertion failed".into()))
            .await
            .unwrap();
        fail(&app, &job.id, false).await.unwrap();
        let store = monitoring::load(dir.path()).unwrap();
        let saved = store.deployments[0].pipeline.as_ref().unwrap();
        assert_eq!(saved.steps[0].status, "failed");
        assert_eq!(saved.steps[0].logs, vec!["assertion failed"]);
        assert_eq!(saved.steps[1].status, "skipped");
        assert_eq!(saved.steps[2].status, "skipped");
        assert!(saved.steps[0].finished_at_ms.is_some());
    }
    #[tokio::test]
    #[ignore = "requires Docker; executes disposable bounded test containers"]
    async fn docker_tests_pass_fail_timeout_and_cleanup_without_touching_source_or_runtime_env() {
        for (script, seconds, passed) in [
            (
                r#"cp /bin/busybox /tmp/busybox; /tmp/busybox echo EXEC_OK; test -z "$PRIVATE_RUNTIME_VALUE"; printf modified > source.txt; echo PASS"#,
                30,
                true,
            ),
            ("echo ASSERTION_FAILED; exit 1", 30, false),
            ("sleep 8", 1, false),
        ] {
            let (app, _dir) = crate::tests::app(None);
            let mut job = crate::analytics::tests::job();
            job.id = random();
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("source.txt"), "original").unwrap();
            let yaml = format!(
                "version: 1\ntests:\n  - name: Unit\n    image: busybox:1.37\n    timeout_seconds: {seconds}\n    run: |\n      {script}\nbuild:\n  dockerfile: Dockerfile\ndeploy:\n  port: 3000\n"
            );
            fs::write(root.path().join("actions.yaml"), yaml).unwrap();
            job.environment = serde_json::from_value(json!([{"key":"PRIVATE_RUNTIME_VALUE","ciphertext":"opaque-not-for-tests","updated_at":1}])).unwrap();
            app.inner
                .monitoring
                .lock()
                .await
                .deployments
                .push(job.clone());
            install(&app, &mut job, load(root.path()).unwrap().unwrap())
                .await
                .unwrap();
            let outcome = super::tests(&app, &job, root.path()).await;
            assert_eq!(outcome.is_ok(), passed);
            if !passed {
                fail(&app, &job.id, false).await.unwrap();
            }
            assert_eq!(
                fs::read_to_string(root.path().join("source.txt")).unwrap(),
                "original"
            );
            assert!(!workspace(&app, &job, 0).exists());
            deployments::remove_owned(&app, &test_name(&job, 0))
                .await
                .unwrap();
            let store = app.inner.monitoring.lock().await;
            let stages = &store.deployments[0].pipeline.as_ref().unwrap().steps;
            assert_eq!(stages[0].status, if passed { "passed" } else { "failed" });
            assert_ne!(stages[1].status, "passed");
            assert_ne!(stages[2].status, "passed");
        }
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[tokio::test]
    async fn image_mode_reads_only_bounded_pipeline_files_at_the_exact_commit() {
        use axum::extract::Path as RoutePath;
        use std::sync::atomic::{AtomicUsize, Ordering};
        for mode in ["missing", "present", "denied", "oversized", "both"] {
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let sha = "c".repeat(40);
            let expected = sha.clone();
            let app_router=Router::new().route("/repos/team/demo/contents/{file}",get(move |RoutePath(file):RoutePath<String>,Query(query):Query<HashMap<String,String>>,headers:HeaderMap|{let count=count.clone();let expected=expected.clone();async move{
                count.fetch_add(1,Ordering::SeqCst);assert_eq!(query.get("ref"),Some(&expected));assert_eq!(headers[header::AUTHORIZATION],"Bearer installation-fixture");
                if mode=="denied"{return StatusCode::FORBIDDEN.into_response();}
                if mode=="missing"||file=="actions.yml"&&mode!="both"{return StatusCode::NOT_FOUND.into_response();}
                let yaml="version: 1\nbuild:\n  image: nginx:alpine\ndeploy:\n  port: 3000\n";
                Json(json!({"type":"file","encoding":"base64","size":if mode=="oversized"{32769}else{yaml.len()},"content":base64::engine::general_purpose::STANDARD.encode(yaml)})).into_response()
            }}));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server =
                tokio::spawn(async move { axum::serve(listener, app_router).await.unwrap() });
            let (mut app, _dir) = crate::tests::app(None);
            Arc::get_mut(&mut app.inner).unwrap().api_base = base;
            let result = fetch_with_token(&app, "team/demo", &sha, "installation-fixture").await;
            match mode {
                "missing" => {
                    assert!(result.unwrap().is_none());
                    assert_eq!(calls.load(Ordering::SeqCst), 2);
                }
                "present" => {
                    let run = result.unwrap().unwrap();
                    assert_eq!(run.file, "actions.yaml");
                    assert!(run.definition.tests.is_empty());
                    assert_eq!(run.definition.build.image.as_deref(), Some("nginx:alpine"));
                }
                _ => assert!(result.is_err()),
            }
            server.abort();
        }
    }
    #[tokio::test]
    async fn terminal_failure_and_all_remaining_steps_are_committed_together() {
        let (app, dir) = crate::tests::app(None);
        let mut job = crate::analytics::tests::job();
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("actions.yaml"),
            include_str!("../../../examples/actions.yaml"),
        )
        .unwrap();
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        install(&app, &mut job, load(root.path()).unwrap().unwrap())
            .await
            .unwrap();
        begin(&app, &job.id, "build", "building", None)
            .await
            .unwrap();
        failed(&app, &job.id, "disk operation failed")
            .await
            .unwrap();
        let store = monitoring::load(dir.path()).unwrap();
        assert_eq!(store.deployments[0].status, "failed");
        let run = store.deployments[0].pipeline.as_ref().unwrap();
        assert_eq!(run.steps[1].status, "failed");
        assert_eq!(run.steps[2].status, "skipped");
    }
    #[tokio::test]
    async fn rollback_restores_pinned_image_and_snapshot_and_rejects_duplicates_and_foreign_users()
    {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (app, _dir, server, project) = crate::resources::tests::setup().await;
        let mut job = crate::analytics::tests::job();
        job.watch_id = project;
        job.status = "superseded".into();
        job.image_id = Some(format!("sha256:{}", "a".repeat(64)));
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        let api = router(app.clone());
        for (user, origin, status) in [
            ("other", "http://localhost:5175", 404),
            ("owner", "https://other.example", 403),
            ("owner", "http://localhost:5175", 200),
            ("owner", "http://localhost:5175", 409),
        ] {
            let response = api
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/deployments/{}/rollback", job.id))
                        .header(header::COOKIE, format!("actions_session={user}"))
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
        }
        let store = app.inner.monitoring.lock().await;
        let queued = store.deployments.last().unwrap();
        assert_eq!(queued.sha, job.sha);
        assert_eq!(queued.rollback_of.as_deref(), Some(job.id.as_str()));
        assert_eq!(queued.options.image, job.image_id);
        assert_eq!(queued.options.port, job.options.port);
        assert!(queued.pipeline.is_none());
        assert!(queued.options.validate().is_ok());
        server.abort();
    }

    #[tokio::test]
    async fn retry_keeps_commit_and_snapshot_and_requires_owner_origin_and_no_active_job() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let (app, _dir, server, project) = crate::resources::tests::setup().await;
        let mut job = crate::analytics::tests::job();
        job.watch_id = project;
        job.status = "failed".into();
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        let api = router(app.clone());
        for (user, origin, status) in [
            ("other", "http://localhost:5175", 404),
            ("owner", "https://other.example", 403),
            ("owner", "http://localhost:5175", 200),
            ("owner", "http://localhost:5175", 409),
        ] {
            let response = api
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/deployments/{}/retry", job.id))
                        .header(header::COOKIE, format!("actions_session={user}"))
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
        }
        let store = app.inner.monitoring.lock().await;
        let queued = store.deployments.last().unwrap();
        assert_eq!(queued.sha, job.sha);
        assert_eq!(queued.status, "queued");
        assert_ne!(queued.id, job.id);
        assert!(queued.pipeline.is_none());
        server.abort();
    }
}
