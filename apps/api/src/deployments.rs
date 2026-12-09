use super::monitoring::{Watch, commit, now};
use super::*;
use std::{path::Component, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub directory: String,
    pub dockerfile: String,
    pub port: u16,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub volumes: Vec<resources::Mount>,
    #[serde(default)]
    pub networks: Vec<String>,
}
impl Options {
    pub fn validate(&self) -> Result<()> {
        if self.port == 0
            || !safe_path(&self.directory, true)
            || !safe_path(&self.dockerfile, false)
        {
            return Err(bad(
                "Usa rutas relativas dentro del repositorio y un puerto válido.",
            ));
        }
        if self
            .image
            .as_ref()
            .is_some_and(|v| !resources::valid_image(v))
            || self.volumes.len() > 8
            || self.networks.len() > 4
        {
            return Err(bad("La imagen, los volúmenes o las redes no son válidos."));
        }
        let mut names = std::collections::HashSet::new();
        let mut targets = vec![];
        for v in &self.volumes {
            if !resources::valid_name(&v.name)
                || !resources::valid_target(&v.target)
                || targets.iter().any(|p: &String| {
                    *p == v.target
                        || p.starts_with(&format!("{}/", v.target))
                        || v.target.starts_with(&format!("{p}/"))
                })
            {
                return Err(bad(
                    "Usa volúmenes del proyecto con rutas absolutas independientes; no se admiten rutas del sistema.",
                ));
            }
            targets.push(v.target.clone());
        }
        for name in &self.networks {
            if !resources::valid_name(name) || !names.insert(name) {
                return Err(bad(
                    "Las redes deben pertenecer al proyecto y no repetirse.",
                ));
            }
        }
        Ok(())
    }
}
pub(super) fn safe_path(value: &str, root: bool) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.contains(['\\', '\0'])
        && !value.starts_with('-')
        && Path::new(value)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        && (root || value != "." && value != "./")
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Deployment {
    pub id: String,
    pub watch_id: String,
    pub user_id: u64,
    pub repository: String,
    pub sha: String,
    pub status: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub options: Options,
    pub logs: Vec<String>,
    pub container: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub image_id: Option<String>,
    #[serde(default)]
    pub image_reference: Option<String>,
    #[serde(default)]
    pub paused_predecessors: Vec<String>,
    #[serde(default)]
    pub environment: Vec<projects::Secret>,
    #[serde(default)]
    pub pipeline: Option<pipeline::Run>,
    #[serde(default)]
    pub rollback_of: Option<String>,
    #[serde(default)]
    pub logs_expired: bool,
}
impl Deployment {
    pub fn queued(watch: &Watch, sha: &str, options: Options) -> Self {
        Self {
            id: random(),
            watch_id: watch.id.clone(),
            user_id: watch.user_id,
            repository: watch.full_name.clone(),
            sha: sha.into(),
            status: "queued".into(),
            created_at: now(),
            updated_at: now(),
            options,
            logs: vec!["Commit detectado. Despliegue en cola.".into()],
            container: None,
            url: None,
            source_url: None,
            image_id: None,
            image_reference: None,
            paused_predecessors: vec![],
            environment: vec![],
            pipeline: None,
            rollback_of: None,
            logs_expired: false,
        }
    }
}
pub(super) async fn update(
    app: &App,
    id: &str,
    status: Option<&str>,
    line: Option<String>,
) -> Result<()> {
    let mut store = app.inner.monitoring.lock().await;
    let mut next = store.clone();
    let job = next
        .deployments
        .iter_mut()
        .find(|j| j.id == id)
        .ok_or_else(internal)?;
    if let Some(status) = status {
        job.status = status.into();
    }
    job.updated_at = now();
    if let Some(line) = line {
        if let Some(p) = &mut job.pipeline
            && let Some(step) = p.steps.iter_mut().find(|s| s.status == "running")
        {
            step.logs.push(line.chars().take(1024).collect());
            if step.logs.len() > 200 {
                step.logs.remove(0);
            }
        }
        job.logs.push(line.chars().take(4096).collect());
        if job.logs.len() > 2000 {
            job.logs.drain(..job.logs.len() - 2000);
        }
    }
    commit(app, &mut store, next)
}
async fn bounded_line<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    pending: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    let remaining = 4096usize.saturating_sub(pending.len());
    let count = (&mut *reader)
        .take(remaining as u64)
        .read_until(b'\n', pending)
        .await?;
    if count == 0 && pending.is_empty() {
        return Ok(None);
    }
    let line = String::from_utf8_lossy(pending)
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    pending.clear();
    Ok(Some(line))
}
pub(super) async fn command(app: &App, id: &str, args: &[String], timeout: u64) -> Result<String> {
    let mut child = Command::new("docker")
        .args(args)
        .env("DOCKER_BUILDKIT", "1")
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| {
            Error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Docker no está disponible en el servidor.",
            )
        })?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut out = BufReader::new(stdout);
    let mut err = BufReader::new(stderr);
    let mut out_pending = Vec::with_capacity(4096);
    let mut err_pending = Vec::with_capacity(4096);
    let mut output = String::new();
    let work = async {
        let (mut out_done, mut err_done) = (false, false);
        loop {
            let line = tokio::select! {
                line=bounded_line(&mut out,&mut out_pending),if !out_done=>match line {Ok(Some(s))=>Some(s),_=>{out_done=true;None}},
                line=bounded_line(&mut err,&mut err_pending),if !err_done=>match line {Ok(Some(s))=>Some(s),_=>{err_done=true;None}},
                else=>break,
            };
            if let Some(line) = line {
                if output.len() < 65536 {
                    output.push_str(&line);
                    output.push('\n');
                }
                update(app, id, None, Some(line)).await?;
            }
        }
        let exit = child.wait().await.map_err(|_| internal())?;
        if !exit.success() {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "El comando Docker falló. Revisa los logs del despliegue.",
            ));
        }
        Ok(output)
    };
    tokio::time::timeout(Duration::from_secs(timeout), work)
        .await
        .map_err(|_| {
            Error(
                StatusCode::GATEWAY_TIMEOUT,
                "La operación Docker superó el tiempo máximo.",
            )
        })?
}
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| s.to_string()).collect()
}
fn candidate(job: &Deployment) -> String {
    format!("actions-{}", job.id)
}
async fn control(binary: &std::ffi::OsStr, args: &[&str]) -> Result<std::process::Output> {
    tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(binary).args(args).kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| internal())?
    .map_err(|_| internal())
}
async fn absent(binary: &std::ffi::OsStr, name: &str) -> Result<bool> {
    let output = control(
        binary,
        &[
            "container",
            "ls",
            "-a",
            "--filter",
            &format!("name=^/{name}$"),
            "--format",
            "{{.ID}}",
        ],
    )
    .await?;
    if !output.status.success() {
        return Err(internal());
    }
    Ok(output.stdout.iter().all(u8::is_ascii_whitespace))
}
async fn remove_owned_with(binary: &std::ffi::OsStr, name: &str) -> Result<()> {
    if !name
        .strip_prefix("actions-")
        .is_some_and(|id| id.len() == 64 && id.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(internal());
    }
    if absent(binary, name).await? {
        return Ok(());
    }
    let output = control(
        binary,
        &[
            "container",
            "inspect",
            "--format",
            "{{index .Config.Labels \"actions.managed\"}}",
            name,
        ],
    )
    .await?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != "true" {
        return Err(internal());
    }
    let output = control(binary, &["rm", "-f", name]).await?;
    if !output.status.success() || !absent(binary, name).await? {
        return Err(internal());
    }
    Ok(())
}
pub(super) async fn remove_owned(_app: &App, name: &str) -> Result<()> {
    remove_owned_with(std::ffi::OsStr::new("docker"), name).await
}
fn unpack(bytes: &[u8], dest: &Path) -> Result<()> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let mut total = 0u64;
    let mut count = 0;
    for entry in archive.entries().map_err(|_| internal())? {
        let mut entry = entry.map_err(|_| internal())?;
        count += 1;
        total += entry.size();
        if count > 20000 || total > 256 * 1024 * 1024 {
            return Err(bad(
                "El repositorio supera el límite de extracción de 256 MB o 20000 archivos.",
            ));
        }
        let original = entry.path().map_err(|_| internal())?.into_owned();
        if !original
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(bad("El archivo contiene rutas no permitidas."));
        }
        let relative: PathBuf = original.components().skip(1).collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(relative);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(target).map_err(|_| internal())?;
        } else if kind.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|_| internal())?;
            }
            entry.unpack(target).map_err(|_| internal())?;
        } else {
            return Err(bad(
                "Los enlaces y archivos especiales no están permitidos en el contexto Docker.",
            ));
        }
    }
    Ok(())
}
async fn download(app: &App, job: &Deployment, watch: &Watch, dest: &Path) -> Result<()> {
    let config = app.config().await?;
    let token = app.installation_token(&config, watch).await?;
    if !(40..=64).contains(&job.sha.len()) || !job.sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(internal());
    }
    let response = app
        .inner
        .http
        .get(format!(
            "{}/repos/{}/tarball/{}",
            app.inner.api_base, watch.full_name, job.sha
        ))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| internal())?;
    if response.status() != StatusCode::FOUND {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "GitHub no pudo preparar el código del commit.",
        ));
    }
    let url = url::Url::parse(
        response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(internal)?,
    )
    .map_err(|_| internal())?;
    if url.scheme() != "https"
        || url.host_str() != Some("codeload.github.com")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "GitHub devolvió una dirección de archivo no permitida.",
        ));
    }
    // Signed archive URL only; the installation token is never sent to the archive host or Docker.
    let mut response = app
        .inner
        .http
        .get(url)
        .send()
        .await
        .map_err(|_| internal())?;
    if !response.status().is_success() {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "No se pudo descargar el código.",
        ));
    }
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.map_err(|_| internal())? {
        if bytes.len() + chunk.len() > 64 * 1024 * 1024 {
            return Err(bad("El archivo comprimido supera los 64 MB."));
        }
        bytes.extend_from_slice(&chunk);
    }
    unpack(&bytes, dest)
}
async fn deploy(app: &App, job: &Deployment, watch: &Watch) -> Result<()> {
    let mut job = job.clone();
    job.options.validate()?;
    if app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .any(|d| d.watch_id == job.watch_id && d.status == "recovery_pending")
    {
        return Err(bad(
            "Hay una recuperación pendiente en este proyecto. Revisa Docker y reinicia Actions antes de volver a desplegar.",
        ));
    }
    update(
        app,
        &job.id,
        Some("downloading"),
        Some(if job.options.image.is_some() {
            format!(
                "Preparando imagen para {} en commit {}",
                job.repository,
                &job.sha[..7]
            )
        } else {
            format!("Descargando {} en commit {}", job.repository, &job.sha[..7])
        }),
    )
    .await?;
    let work = app.inner.data.join("builds").join(&job.id);
    fs::create_dir_all(&work).map_err(|_| internal())?;
    let mut stopped: Vec<(String, String)> = vec![];
    let result=async {
        let run=if job.rollback_of.is_some() {None}else if job.options.image.is_some() {
            let run=pipeline::fetch(app,&job,watch).await?;
            if run.as_ref().is_some_and(|run|!run.definition.tests.is_empty()||run.definition.build.image.is_none()){download(app,&job,watch,&work).await?;}
            run
        }else{download(app,&job,watch,&work).await?;pipeline::load(&work)?};
        if let Some(run)=run {pipeline::install(app,&mut job,run).await?;update(app,&job.id,None,Some("Pipeline del commit cargado. La configuración YAML sustituye la del formulario para esta ejecución.".into())).await?;}
        resources::validate_existing(app,&job.watch_id,&job.options).await?;
        pipeline::tests(app,&job,&work).await?;
        if job.pipeline.is_some(){pipeline::begin(app,&job.id,"build","building",None).await?;}
        let name=candidate(&job);
        let image = if job.rollback_of.is_some() {
            let image=job.options.image.clone().ok_or_else(internal)?;
            update(app,&job.id,Some("building"),Some("Rollback: reutilizando la imagen inmutable publicada, sin reconstruir ni ejecutar tests.".into())).await?;
            image
        } else if let Some(image) = &job.options.image {
            update(app,&job.id,Some("building"),Some(format!("Obteniendo imagen {image}. No se ejecuta Dockerfile ni tests del repositorio."))).await?;
            command(app,&job.id,&strings(&["pull",image]),900).await?;
            image.clone()
        } else {
            let context=work.join(&job.options.directory);let dockerfile=context.join(&job.options.dockerfile);
            if !dockerfile.is_file(){return Err(bad("No se encontró el Dockerfile en el directorio configurado."));}
            let image=format!("actions-build:{}",job.id);
            update(app,&job.id,Some("building"),Some("Construyendo imagen Docker. Los tests definidos en el Dockerfile se ejecutan durante esta etapa.".into())).await?;
            let mut args=strings(&["build","--progress=plain","--label","actions.managed=true","--label",&format!("actions.project={}",job.watch_id),"--label",&format!("actions.installation={}",app.inner.instance_id),"--label",&format!("actions.deployment={}",job.id),"-t",&image,"-f",dockerfile.to_str().ok_or_else(internal)?]);
            if let Some(target)=job.pipeline.as_ref().and_then(|p|p.definition.build.target.as_ref()){args.extend(strings(&["--target",target]));}
            args.push(context.to_str().ok_or_else(internal)?.into());command(app,&job.id,&args,900).await?;
            image
        };
        let image_id=command(app,&job.id,&strings(&["image","inspect","--format","{{.Id}}",&image]),20).await?.trim().to_owned();
        if !image_id.strip_prefix("sha256:").is_some_and(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())){return Err(internal());}
        {
            let mut store=app.inner.monitoring.lock().await;let mut next=store.clone();
            let current=next.deployments.iter_mut().find(|d|d.id==job.id).ok_or_else(internal)?;
            current.image_id=Some(image_id.clone());current.image_reference=Some(image.clone());
            commit(app,&mut store,next)?;
        }
        if job.pipeline.is_some(){pipeline::finish(app,&job.id,"build").await?;pipeline::begin(app,&job.id,"deploy","starting",None).await?;}
        let predecessors=app.inner.monitoring.lock().await.deployments.iter().filter(|old|old.watch_id==job.watch_id&&old.status=="ready"&&resources::conflicts(&old.options,&job.options)).cloned().collect::<Vec<_>>();
        for previous in predecessors {
            if let Some(container)=previous.container {
                update(app,&job.id,None,Some("El volumen de escritura requiere reinicio controlado: deteniendo la versión anterior para evitar escrituras simultáneas.".into())).await?;
                {
                    let mut store=app.inner.monitoring.lock().await;let mut next=store.clone();
                    next.deployments.iter_mut().find(|d|d.id==job.id).ok_or_else(internal)?.paused_predecessors.push(previous.id.clone());
                    commit(app,&mut store,next)?;
                }
                stopped.push((previous.id,container.clone()));
                command(app,&job.id,&strings(&["stop","--time","15",&container]),30).await?;
            }
        }
        update(app,&job.id,Some("starting"),Some("Iniciando el contenedor candidato.".into())).await?;
        let env_file=projects::runtime_file(app,&job)?;
        let mut run_args=strings(&["run","-d","--name",&name,"--label","actions.managed=true","--label",&format!("actions.watch={}",job.watch_id),"--label",&format!("actions.installation={}",app.inner.instance_id),"--restart","unless-stopped","--read-only","--tmpfs","/tmp:rw,noexec,nosuid,size=64m","--cap-drop","ALL","--security-opt","no-new-privileges","--memory","256m","--cpus","1","--pids-limit","128","--log-opt","max-size=10m","--log-opt","max-file=3","-e",&format!("PORT={}",job.options.port),"-p",&format!("127.0.0.1::{}",job.options.port),&image_id]);
        run_args.splice(1..1,resources::run_flags(app,&job.watch_id,&job.options));
        if let Some(file)=&env_file {run_args.splice(1..1,strings(&["--env-file",file.path.to_str().ok_or_else(internal)?]));}
        command(app,&job.id,&run_args,60).await?;
        let inspect=command(app,&job.id,&strings(&["inspect","--format","{{json .NetworkSettings.Ports}}",&name]),15).await?;
        let ports:Value=serde_json::from_str(inspect.trim()).map_err(|_|internal())?;
        let port=ports[format!("{}/tcp",job.options.port)][0]["HostPort"].as_str().and_then(|v|v.parse::<u16>().ok()).ok_or_else(internal)?;
        let url=format!("http://127.0.0.1:{port}");
        update(app,&job.id,Some("checking"),Some(format!("Comprobando respuesta HTTP en {url}"))).await?;
        let client=reqwest::Client::builder().timeout(Duration::from_secs(2)).redirect(reqwest::redirect::Policy::none()).build().map_err(|_|internal())?;
        let mut healthy=false;
        for _ in 0..30 {if client.get(&url).send().await.is_ok_and(|r|r.status().is_success()){healthy=true;break}tokio::time::sleep(Duration::from_secs(1)).await;}
        if !healthy {let _=command(app,&job.id,&strings(&["logs","--tail","100",&name]),10).await;return Err(Error(StatusCode::BAD_GATEWAY,"El contenedor no respondió correctamente al control HTTP."));}
        let published=gateway::start(app,&job,&url,None).await?;
        let old={
            let mut store=app.inner.monitoring.lock().await;let mut next=store.clone();
            let old=next.deployments.iter().filter(|d|d.watch_id==job.watch_id && d.status=="ready").filter_map(|d|d.container.clone()).collect::<Vec<_>>();
            for previous in &mut next.deployments {if previous.watch_id==job.watch_id && previous.status=="ready"{previous.status="superseded".into();}}
            let current=next.deployments.iter_mut().find(|d|d.id==job.id).ok_or_else(internal)?;
            current.status="ready".into();pipeline::published(current);current.paused_predecessors.clear();current.updated_at=now();current.container=Some(name.clone());current.url=Some(published.clone());current.source_url=Some(url.clone());current.image_id=Some(image_id.clone());current.image_reference=Some(image.clone());current.logs.push(format!("Despliegue listo con analítica HTTP: {published}"));commit(app,&mut store,next)?;old
        };
        gateway::retire_superseded(app).await;
        for previous in old {if remove_owned(app,&previous).await.is_err(){let _=update(app,&job.id,None,Some("La nueva versión está lista, pero no se pudo retirar un contenedor anterior.".into())).await;}}
        Ok(())
    }.await;
    let _ = fs::remove_dir_all(work);
    if let Err(error) = &result {
        let _ = update(app, &job.id, None, Some(error.1.into())).await;
        let _ = pipeline::fail(app, &job.id, false).await;
        gateway::retire(app, &job.id).await;
        if remove_owned(app, &candidate(&job)).await.is_err() {
            let _=update(app,&job.id,Some("recovery_pending"),Some("No se pudo confirmar la eliminación del candidato. Recuperación pendiente; las versiones anteriores con datos compartidos permanecen detenidas para evitar dos escritores.".into())).await;
            for (previous_id, _) in stopped {
                let _ = update(
                    app,
                    &previous_id,
                    Some("interrupted"),
                    Some("Esperando la retirada segura del candidato antes de reiniciar.".into()),
                )
                .await;
            }
            return result;
        }
        for (previous_id, container) in stopped {
            if command(app, &job.id, &strings(&["start", &container]), 30)
                .await
                .is_err()
            {
                let _=update(app,&previous_id,Some("interrupted"),Some("No se pudo reiniciar la versión anterior. Revisa Docker antes de volver a desplegar.".into())).await;
            } else {
                let _ = update(
                    app,
                    &job.id,
                    None,
                    Some("La versión anterior se reinició tras el fallo del candidato.".into()),
                )
                .await;
            }
        }
    }
    result
}
pub async fn recover(app: &App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    // No command from a prior process still owns these temporary plaintext files.
    for entry in fs::read_dir(&app.inner.data)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name
            .strip_prefix("runtime-env-")
            .is_some_and(|id| id.len() == 64 && id.chars().all(|c| c.is_ascii_hexdigit()))
        {
            fs::remove_file(entry.path())?;
        }
    }

    let interrupted = app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .filter(|d| {
            !matches!(
                d.status.as_str(),
                "queued" | "ready" | "failed" | "superseded" | "interrupted"
            )
        })
        .map(|d| (d.id.clone(), candidate(d)))
        .collect::<Vec<_>>();
    for (id, name) in interrupted {
        let _ = fs::remove_file(app.inner.data.join(format!("runtime-env-{id}")));
        let interrupted_job = app
            .inner
            .monitoring
            .lock()
            .await
            .deployments
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .unwrap();
        pipeline::recover(app, &interrupted_job)
            .await
            .map_err(|_| "No se pudo retirar un contenedor de tests interrumpido")?;
        remove_owned(app, &name)
            .await
            .map_err(|_| "No se pudo recuperar el estado de Docker")?;
        let restore = {
            let store = app.inner.monitoring.lock().await;
            let interrupted = store.deployments.iter().find(|d| d.id == id).unwrap();
            store
                .deployments
                .iter()
                .filter(|d| {
                    interrupted.paused_predecessors.contains(&d.id)
                        || (d.watch_id == interrupted.watch_id
                            && d.status == "ready"
                            && resources::conflicts(&d.options, &interrupted.options))
                })
                .filter_map(|d| {
                    d.container
                        .as_ref()
                        .map(|name| (d.id.clone(), name.clone()))
                })
                .collect::<Vec<_>>()
        };
        for (previous_id, container) in restore {
            if command(app, &id, &strings(&["start", &container]), 30)
                .await
                .is_err()
            {
                let _=update(app,&previous_id,Some("interrupted"),Some("No se pudo recuperar el contenedor anterior tras el reinicio del servidor.".into())).await;
            } else {
                let _ = update(
                    app,
                    &previous_id,
                    Some("ready"),
                    Some("Contenedor recuperado después de retirar el candidato.".into()),
                )
                .await;
            }
        }
        update(
            app,
            &id,
            Some("interrupted"),
            Some(
                "El servidor se reinició durante el despliegue; la versión anterior se conserva."
                    .into(),
            ),
        )
        .await
        .map_err(|_| "No se pudo guardar recuperación")?;
    }
    pipeline::reconcile(app)
        .await
        .map_err(|_| "No se pudo reconciliar el estado final del pipeline")?;
    Ok(())
}
pub async fn run(app: App) {
    loop {
        let maintenance = app.inner.maintenance.read().await;
        let work = {
            let store = app.inner.monitoring.lock().await;
            store
                .deployments
                .iter()
                .find(|d| d.status == "queued")
                .cloned()
                .map(|job| {
                    let watch = store.watches.iter().find(|w| w.id == job.watch_id).cloned();
                    (job, watch)
                })
        };
        if let Some((job, watch)) = work {
            let outcome = if let Some(watch) = watch {
                deploy(&app, &job, &watch).await
            } else {
                Err(bad("La supervisión se detuvo antes del despliegue."))
            };
            if let Err(error) = outcome
                && pipeline::failed(&app, &job.id, error.1).await.is_err()
            {
                eprintln!(
                    "No se pudo persistir el resultado final del despliegue {}.",
                    job.id
                );
            }
        } else {
            drop(maintenance);
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}
pub(super) fn public(job: &Deployment) -> Value {
    let mut value = serde_json::to_value(job).unwrap();
    value.as_object_mut().unwrap().remove("environment");
    value.as_object_mut().unwrap().remove("source_url");
    value
}
pub async fn list(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let (_, session) = app.session(&headers).await?;
    // Reuse the repository permission check used by the monitoring page.
    let authorized = monitoring::list(State(app.clone()), headers).await?.0;
    let ids = authorized["watches"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["id"].as_str())
        .collect::<Vec<_>>();
    let store = app.inner.monitoring.lock().await;
    let jobs = store
        .deployments
        .iter()
        .rev()
        .filter(|d| d.user_id == session.user_id && ids.contains(&d.watch_id.as_str()))
        .take(50)
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"deployments":jobs.iter().map(|d|public(d)).collect::<Vec<_>>()}),
    ))
}
pub async fn rollback(
    State(app): State<App>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>> {
    enqueue_previous(app, headers, id, true).await
}
pub async fn retry(
    State(app): State<App>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>> {
    enqueue_previous(app, headers, id, false).await
}
async fn enqueue_previous(
    app: App,
    headers: HeaderMap,
    id: String,
    rollback: bool,
) -> Result<Json<Value>> {
    same_origin(&app, &headers)?;
    let (_, session) = app.session(&headers).await?;
    let _maintenance = app.inner.maintenance.read().await;
    let original = app
        .inner
        .monitoring
        .lock()
        .await
        .deployments
        .iter()
        .find(|d| d.id == id && d.user_id == session.user_id)
        .cloned()
        .ok_or(Error(StatusCode::NOT_FOUND, "El despliegue no existe."))?;
    if rollback && (original.status != "superseded" || original.image_id.is_none()) {
        return Err(Error(
            StatusCode::CONFLICT,
            "Solo se puede restaurar un despliegue publicado anteriormente con imagen disponible.",
        ));
    }
    if !rollback && !matches!(original.status.as_str(), "failed" | "interrupted") {
        return Err(Error(
            StatusCode::CONFLICT,
            "Solo se pueden reintentar despliegues fallidos o interrumpidos.",
        ));
    }
    projects::authorize(&app, headers, &original.watch_id).await?;
    let mut store = app.inner.monitoring.lock().await;
    if store.deployments.iter().any(|d| {
        d.watch_id == original.watch_id
            && !matches!(
                d.status.as_str(),
                "ready" | "failed" | "interrupted" | "superseded"
            )
    }) {
        return Err(Error(
            StatusCode::CONFLICT,
            "Ya hay un despliegue activo o una recuperación pendiente en este proyecto.",
        ));
    }
    let watch = store
        .watches
        .iter()
        .find(|w| w.id == original.watch_id)
        .ok_or(Error(
            StatusCode::NOT_FOUND,
            "El proyecto ya no está supervisado.",
        ))?;
    let mut job = Deployment::queued(watch, &original.sha, original.options.clone());
    job.environment = original.environment.clone();
    job.rollback_of = original.rollback_of.clone();
    if rollback {
        job.rollback_of = Some(original.id.clone());
        job.options.image = original.image_id.clone();
        job.logs = vec![format!(
            "Rollback del despliegue {}. Se restauran su imagen y configuración; los datos de volúmenes no se revierten.",
            original.id
        )];
    }
    if !rollback {
        job.logs
            .push(format!("Reintento del despliegue {}.", original.id));
    }
    let value = public(&job);
    let mut next = store.clone();
    next.deployments.push(job);
    commit(&app, &mut store, next)?;
    Ok(Json(json!({"deployment":value})))
}
pub async fn runtime_logs(
    State(app): State<App>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>> {
    let authorized = list(State(app.clone()), headers).await?.0;
    let job = authorized["deployments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"].as_str() == Some(&id))
        .ok_or(Error(StatusCode::NOT_FOUND, "El despliegue no existe."))?;
    let name = job["container"]
        .as_str()
        .ok_or(bad("El contenedor todavía no está disponible."))?;
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        Command::new("docker")
            .args(["logs", "--timestamps", "--tail", "200", name])
            .output(),
    )
    .await
    .map_err(|_| internal())?
    .map_err(|_| internal())?;
    if !output.status.success() {
        return Err(bad("El contenedor ya no está disponible."));
    }
    Ok(Json(
        json!({"logs":format!("{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr))}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires Docker and ACTIONS_TEST_ROLLBACK_IMAGE pointing to a local HTTP image on port 3000"]
    async fn rollback_runs_saved_image_without_fetching_repository_or_building() {
        let image = std::env::var("ACTIONS_TEST_ROLLBACK_IMAGE").unwrap();
        assert!(image.starts_with("sha256:"));
        let (app, _dir, server, project) = crate::resources::tests::setup().await;
        let watch = app
            .inner
            .monitoring
            .lock()
            .await
            .watches
            .iter()
            .find(|w| w.id == project)
            .unwrap()
            .clone();
        let options = Options {
            directory: ".".into(),
            dockerfile: "Dockerfile".into(),
            port: 3000,
            image: Some(image.clone()),
            volumes: vec![],
            networks: vec![],
        };
        let mut job = Deployment::queued(&watch, &"b".repeat(40), options);
        job.rollback_of = Some("previous-publication".into());
        app.inner
            .monitoring
            .lock()
            .await
            .deployments
            .push(job.clone());
        let outcome = deploy(&app, &job, &watch).await;
        let stored = app
            .inner
            .monitoring
            .lock()
            .await
            .deployments
            .last()
            .unwrap()
            .clone();
        if let Some(container) = stored.container.as_ref() {
            remove_owned(&app, container).await.unwrap();
        }
        server.abort();
        assert!(outcome.is_ok());
        assert_eq!(stored.status, "ready");
        assert_eq!(stored.image_id.as_deref(), Some(image.as_str()));
        assert!(stored.pipeline.is_none());
        assert!(
            stored
                .logs
                .iter()
                .any(|l| l.contains("Rollback: reutilizando"))
        );
        assert!(
            !stored
                .logs
                .iter()
                .any(|l| l.contains("Pipeline del commit cargado"))
        );
    }

    #[tokio::test]
    async fn candidate_cleanup_requires_success_and_confirmed_absence() {
        use std::os::unix::fs::PermissionsExt;
        for (mode, success) in [
            ("absent", true),
            ("removed", true),
            ("rm-fails", false),
            ("still-present", false),
            ("daemon-down", false),
            ("foreign", false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let script = dir.path().join("docker-test");
            let source = format!(
                r#"#!/bin/sh
mode='{mode}'
state="$(dirname "$0")/removed"
if [ "$1 $2" = "container ls" ]; then
  [ "$mode" = "daemon-down" ] && exit 1
  [ "$mode" = "absent" ] && exit 0
  [ -f "$state" ] && exit 0
  printf 'container-id\n'; exit 0
fi
if [ "$1 $2" = "container inspect" ]; then
  if [ "$mode" = "foreign" ]; then printf 'false\n'; else printf 'true\n'; fi
  exit 0
fi
if [ "$1" = "rm" ]; then
  [ "$mode" = "rm-fails" ] && exit 1
  [ "$mode" = "removed" ] && : > "$state"
  exit 0
fi
exit 99
"#
            );
            fs::write(&script, source).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            let name = format!("actions-{}", "a".repeat(64));
            assert_eq!(
                remove_owned_with(script.as_os_str(), &name).await.is_ok(),
                success,
                "{mode}"
            );
        }
    }
    #[tokio::test]
    async fn command_output_lines_are_bounded_and_invalid_utf8_does_not_hide_logs() {
        let mut raw = vec![b'x'; 10000];
        raw.extend([b'\n', 255, b'\n']);
        let mut reader = BufReader::new(raw.as_slice());
        let mut lengths = vec![];
        let mut pending = vec![];
        while let Some(line) = bounded_line(&mut reader, &mut pending).await.unwrap() {
            assert!(line.chars().count() <= 4096);
            lengths.push(line.chars().count());
        }
        assert_eq!(lengths, vec![4096, 4096, 1808, 1]);
    }
    #[tokio::test]
    async fn interleaved_streams_keep_partial_stdout_when_stderr_wins_select() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(64);
        let (mut err_writer, err_reader) = tokio::io::duplex(64);
        let mut out = BufReader::new(reader);
        let mut err = BufReader::new(err_reader);
        let mut out_pending = vec![];
        let mut err_pending = vec![];
        writer.write_all(b"part").await.unwrap();
        tokio::select! {biased;
            _=bounded_line(&mut out,&mut out_pending)=>panic!("stdout should still be waiting for its newline"),
            line=async {tokio::time::sleep(Duration::from_millis(10)).await;err_writer.write_all(b"warning\n").await.unwrap();bounded_line(&mut err,&mut err_pending).await.unwrap()}=>assert_eq!(line.as_deref(),Some("warning")),
        }
        assert_eq!(out_pending, b"part");
        writer.write_all(b"ial\n").await.unwrap();
        assert_eq!(
            bounded_line(&mut out, &mut out_pending)
                .await
                .unwrap()
                .as_deref(),
            Some("partial")
        );
    }
    #[test]
    fn build_paths_stay_inside_context() {
        for path in ["../x", "/etc/passwd", "x/../../y", "-f", "a\\b"] {
            assert!(!safe_path(path, false));
        }
        assert!(safe_path("./", true));
        assert!(safe_path("docker/Dockerfile", false));
    }
    #[test]
    fn rejects_symlinks_in_source_archive() {
        let mut builder = tar::Builder::new(vec![]);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_mode(0o777);
        h.set_link_name("/etc/passwd").unwrap();
        h.set_cksum();
        builder
            .append_data(&mut h, "root/escape", std::io::empty())
            .unwrap();
        let tar = builder.into_inner().unwrap();
        let mut encoder = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        encoder.write_all(&tar).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(unpack(&encoder.finish().unwrap(), dir.path()).is_err());
    }
}
