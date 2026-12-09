//! SQLite persistence. Complex execution snapshots retain their versioned JSON fields;
//! projects, deployments, logs, environment and analytics have separate indexed rows.
use super::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
pub type DbResult<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub fn open(data: &Path) -> DbResult<Connection> {
    let path = data.join("actions.sqlite3");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
    )?;
    let current: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current == 2 {
        return Ok(connection);
    }
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 2 {
        return Err("La base de datos requiere una versión más reciente de Actions.".into());
    }
    if version == 0 {
        // Parse every legacy source before creating or importing any persistent rows.
        let mut legacy = HashMap::new();
        for name in ["monitoring.json", "analytics.json", "admin.json"] {
            match fs::read(data.join(name)) {
                Ok(bytes) => {
                    legacy.insert(name, bytes);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        let monitoring = legacy
            .get("monitoring.json")
            .map(|b| serde_json::from_slice::<monitoring::Store>(b))
            .transpose()?
            .unwrap_or_default();
        let analytics = legacy
            .get("analytics.json")
            .map(|b| serde_json::from_slice::<analytics::Store>(b))
            .transpose()?
            .unwrap_or_default();
        let admin = legacy
            .get("admin.json")
            .map(|b| serde_json::from_slice::<admin::Credentials>(b))
            .transpose()?;
        if let Some(value) = &admin {
            admin::validate_credentials(value).map_err(std::io::Error::other)?;
        }
        if !legacy.is_empty() {
            let backup = data.join(format!("legacy-json-backup-{}", random()));
            fs::create_dir(&backup)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&backup, fs::Permissions::from_mode(0o700))?;
            }
            for (name, bytes) in &legacy {
                private_file(&backup.join(name), bytes)?;
            }
        }
        tx.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);
            CREATE TABLE projects(id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL, payload TEXT NOT NULL CHECK(json_valid(payload)));
            CREATE TABLE changes(id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL, payload TEXT NOT NULL CHECK(json_valid(payload)));
            CREATE TABLE deployments(id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL, project_id TEXT NOT NULL, status TEXT NOT NULL, sha TEXT NOT NULL, created_at INTEGER NOT NULL, payload TEXT NOT NULL CHECK(json_valid(payload)));
            CREATE INDEX deployments_project_status ON deployments(project_id,status,created_at);
            CREATE TABLE deployment_logs(deployment_id TEXT NOT NULL REFERENCES deployments(id) ON DELETE CASCADE, sequence INTEGER NOT NULL, line TEXT NOT NULL, PRIMARY KEY(deployment_id,sequence));
            CREATE TABLE project_environment(project_id TEXT PRIMARY KEY, payload TEXT NOT NULL CHECK(json_valid(payload)));
            CREATE TABLE analytics_events(sequence INTEGER PRIMARY KEY, project_id TEXT NOT NULL, deployment_id TEXT NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL CHECK(json_valid(payload)));
            CREATE INDEX analytics_project_time ON analytics_events(project_id,at);
            CREATE INDEX analytics_deployment_time ON analytics_events(deployment_id,at);
            CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            CREATE TABLE admin_credentials(username TEXT PRIMARY KEY CHECK(username='admin'), password_hash TEXT NOT NULL);")?;
        write_monitoring(&tx, &serde_json::to_value(monitoring)?)?;
        write_analytics(&tx, &serde_json::to_value(analytics)?)?;
        if let Some(admin) = admin {
            let value = serde_json::to_value(admin)?;
            tx.execute(
                "INSERT INTO admin_credentials VALUES(?1,?2)",
                params![value["username"].as_str(), value["password_hash"].as_str()],
            )?;
        }
        tx.execute(
            "INSERT INTO schema_migrations VALUES(1,?1)",
            [monitoring::now() as i64],
        )?;
        tx.pragma_update(None, "user_version", 1)?;
    }
    if version < 2 {
        tx.execute_batch("CREATE TABLE retention_policies(project_id TEXT PRIMARY KEY,payload TEXT NOT NULL CHECK(json_valid(payload))); ")?;
        tx.execute(
            "INSERT INTO schema_migrations VALUES(2,?1)",
            [monitoring::now() as i64],
        )?;
        tx.pragma_update(None, "user_version", 2)?;
    }
    tx.commit()?;
    Ok(connection)
}
fn rows(connection: &Connection, table: &str) -> DbResult<Vec<Value>> {
    // Table identifiers are internal constants, never supplied by requests.
    let mut statement =
        connection.prepare(&format!("SELECT payload FROM {table} ORDER BY ordinal"))?;
    statement
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|r| Ok(serde_json::from_str(&r?)?))
        .collect()
}
fn prune(connection: &Connection, table: &str, key: &str, ids: &Value) -> DbResult<()> {
    connection.execute(
        &format!("DELETE FROM {table} WHERE {key} NOT IN (SELECT value FROM json_each(?1))"),
        [ids.to_string()],
    )?;
    Ok(())
}
fn write_monitoring(connection: &Connection, value: &Value) -> DbResult<()> {
    for (table, field) in [
        ("projects", "watches"),
        ("changes", "changes"),
        ("deployments", "deployments"),
    ] {
        let items = value[field]
            .as_array()
            .ok_or("Estado de supervisión inválido")?;
        let ids: Vec<_> = items.iter().map(|v| v["id"].clone()).collect();
        let unique: std::collections::HashSet<_> =
            items.iter().filter_map(|v| v["id"].as_str()).collect();
        if unique.len() != items.len() {
            return Err("Identificadores duplicados o inválidos en el estado persistente.".into());
        }

        prune(connection, table, "id", &json!(ids))?;
        for (ordinal, item) in items.iter().enumerate() {
            let id = item["id"].as_str().ok_or("Identificador inválido")?;
            if table == "deployments" {
                let mut payload = item.clone();
                payload
                    .as_object_mut()
                    .ok_or("Despliegue inválido")?
                    .remove("logs");
                connection.execute("INSERT INTO deployments VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET ordinal=excluded.ordinal,project_id=excluded.project_id,status=excluded.status,sha=excluded.sha,created_at=excluded.created_at,payload=excluded.payload WHERE deployments.payload!=excluded.payload OR deployments.ordinal!=excluded.ordinal",params![id,ordinal as i64,item["watch_id"].as_str(),item["status"].as_str(),item["sha"].as_str(),item["created_at"].as_i64(),payload.to_string()])?;
                let logs = item["logs"].as_array().ok_or("Logs inválidos")?;
                connection.execute(
                    "DELETE FROM deployment_logs WHERE deployment_id=?1 AND sequence>=?2",
                    params![id, logs.len() as i64],
                )?;
                let mut statement=connection.prepare_cached("INSERT INTO deployment_logs VALUES(?1,?2,?3) ON CONFLICT(deployment_id,sequence) DO UPDATE SET line=excluded.line WHERE deployment_logs.line!=excluded.line")?;
                for (sequence, line) in logs.iter().enumerate() {
                    statement.execute(params![
                        id,
                        sequence as i64,
                        line.as_str().ok_or("Línea inválida")?
                    ])?;
                }
            } else {
                connection.execute(&format!("INSERT INTO {table} VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET ordinal=excluded.ordinal,payload=excluded.payload WHERE {table}.payload!=excluded.payload OR {table}.ordinal!=excluded.ordinal"),params![id,ordinal as i64,item.to_string()])?;
            }
        }
    }
    let environment = value["environment"]
        .as_object()
        .ok_or("Variables inválidas")?;
    prune(
        connection,
        "project_environment",
        "project_id",
        &json!(environment.keys().collect::<Vec<_>>()),
    )?;
    for (id, secrets) in environment {
        connection.execute("INSERT INTO project_environment VALUES(?1,?2) ON CONFLICT(project_id) DO UPDATE SET payload=excluded.payload WHERE project_environment.payload!=excluded.payload",params![id,secrets.to_string()])?;
    }
    Ok(())
}
pub fn monitoring_load(data: &Path) -> DbResult<monitoring::Store> {
    let connection = open(data)?;
    let tx = connection.unchecked_transaction()?;
    let mut jobs = rows(&tx, "deployments")?;
    for job in &mut jobs {
        let mut statement = tx
            .prepare("SELECT line FROM deployment_logs WHERE deployment_id=?1 ORDER BY sequence")?;
        let lines: Vec<String> = statement
            .query_map([job["id"].as_str()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        job["logs"] = json!(lines);
    }
    let mut environment = serde_json::Map::new();
    let mut statement = tx.prepare("SELECT project_id,payload FROM project_environment")?;
    for row in statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, payload) = row?;
        environment.insert(id, serde_json::from_str(&payload)?);
    }
    Ok(serde_json::from_value(
        json!({"watches":rows(&tx,"projects")?,"changes":rows(&tx,"changes")?,"deployments":jobs,"environment":environment}),
    )?)
}
pub fn monitoring_save(data: &Path, value: &monitoring::Store) -> DbResult<()> {
    let mut connection = open(data)?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    write_monitoring(&tx, &serde_json::to_value(value)?)?;
    tx.commit()?;
    Ok(())
}
fn write_analytics(connection: &Connection, value: &Value) -> DbResult<()> {
    let events = value["events"].as_array().ok_or("Analítica inválida")?;
    connection.execute(
        "DELETE FROM analytics_events WHERE sequence>=?1",
        [events.len() as i64],
    )?;
    let mut statement=connection.prepare_cached("INSERT INTO analytics_events VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(sequence) DO UPDATE SET project_id=excluded.project_id,deployment_id=excluded.deployment_id,at=excluded.at,kind=excluded.kind,payload=excluded.payload WHERE analytics_events.payload!=excluded.payload")?;
    for (sequence, event) in events.iter().enumerate() {
        statement.execute(params![
            sequence as i64,
            event["project"].as_str(),
            event["deployment"].as_str(),
            event["at"].as_i64(),
            event["kind"].as_str(),
            event.to_string()
        ])?;
    }
    connection.execute("INSERT INTO metadata VALUES('analytics_discarded',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[value["discarded"].to_string()])?;
    Ok(())
}
pub fn analytics_load(data: &Path) -> DbResult<analytics::Store> {
    let connection = open(data)?;
    let tx = connection.unchecked_transaction()?;
    let mut statement = tx.prepare("SELECT payload FROM analytics_events ORDER BY sequence")?;
    let events: Vec<Value> = statement
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|r| Ok(serde_json::from_str(&r?)?))
        .collect::<DbResult<_>>()?;
    let discarded: String = tx.query_row(
        "SELECT value FROM metadata WHERE key='analytics_discarded'",
        [],
        |r| r.get(0),
    )?;
    Ok(serde_json::from_value(
        json!({"events":events,"discarded":serde_json::from_str::<Value>(&discarded)?}),
    )?)
}
pub fn analytics_save(data: &Path, bytes: &[u8]) -> DbResult<()> {
    let mut connection = open(data)?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    write_analytics(&tx, &serde_json::from_slice(bytes)?)?;
    tx.commit()?;
    Ok(())
}
pub fn admin_load(data: &Path) -> DbResult<Option<admin::Credentials>> {
    let connection = open(data)?;
    let value: Option<(String, String)> = connection
        .query_row(
            "SELECT username,password_hash FROM admin_credentials",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    value
        .map(|(username, password_hash)| {
            Ok(serde_json::from_value(
                json!({"username":username,"password_hash":password_hash}),
            )?)
        })
        .transpose()
}
pub fn admin_save(data: &Path, credentials: &admin::Credentials, replace: bool) -> DbResult<()> {
    let connection = open(data)?;
    let value = serde_json::to_value(credentials)?;
    if replace {
        if connection.execute(
            "UPDATE admin_credentials SET password_hash=?1 WHERE username='admin'",
            [value["password_hash"].as_str()],
        )? != 1
        {
            return Err("El administrador no existe.".into());
        }
    } else {
        connection.execute(
            "INSERT INTO admin_credentials VALUES(?1,?2)",
            params![value["username"].as_str(), value["password_hash"].as_str()],
        )?;
    }
    Ok(())
}

pub fn backup(data: &Path, destination: &Path) -> DbResult<()> {
    let connection = open(data)?;
    // Never overwrite a user's existing backup. SQLite backup includes committed WAL pages.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let _file = options.open(destination)?;
    if let Err(error) =
        connection.backup("main", destination, None::<fn(rusqlite::backup::Progress)>)
    {
        let _ = fs::remove_file(destination);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_migration_is_lossless_atomic_idempotent_and_backs_up_originals() {
        let dir = tempfile::tempdir().unwrap();
        let mut job = crate::analytics::tests::job();
        job.logs = vec!["first".into(), "failure diagnostic".into()];
        let source = json!({"watches":[],"changes":[],"deployments":[job],"environment":{"project":[{"key":"TOKEN","ciphertext":"already-encrypted","updated_at":123}]}});
        let analytics = json!({"events":[{"project":"project","deployment":"job","at":monitoring::now(),"kind":"http","path":"/api","method":"GET","status":200,"ms":12.0,"session":"","referrer":"","device":"","event_id":""}],"discarded":7});
        fs::write(dir.path().join("monitoring.json"), source.to_string()).unwrap();
        fs::write(dir.path().join("analytics.json"), analytics.to_string()).unwrap();
        let before: monitoring::Store = serde_json::from_value(source.clone()).unwrap();
        let loaded = monitoring_load(dir.path()).unwrap();
        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        assert_eq!(
            serde_json::to_value(analytics_load(dir.path()).unwrap()).unwrap(),
            analytics
        );
        let connection = open(dir.path()).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM deployment_logs", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            connection
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert!(fs::read_dir(dir.path()).unwrap().any(|p| {
            p.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("legacy-json-backup-")
        }));
        fs::write(
            dir.path().join("monitoring.json"),
            "invalid stale legacy file",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(monitoring_load(dir.path()).unwrap()).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        let mut invalid = loaded;
        invalid.deployments[0].created_at = u64::MAX;
        invalid.environment.clear();
        assert!(monitoring_save(dir.path(), &invalid).is_err());
        assert_eq!(
            serde_json::to_value(monitoring_load(dir.path()).unwrap()).unwrap(),
            serde_json::to_value(before).unwrap()
        );
        let destination = dir.path().join("backup.sqlite3");
        backup(dir.path(), &destination).unwrap();
        assert!(backup(dir.path(), &destination).is_err());
        let backup = Connection::open(destination).unwrap();
        assert_eq!(
            backup
                .query_row("SELECT count(*) FROM deployment_logs", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
    #[test]
    fn existing_admin_hash_is_imported_without_reenabling_bootstrap() {
        use argon2::PasswordHasher;
        let dir = tempfile::tempdir().unwrap();
        let salt = argon2::password_hash::SaltString::encode_b64(b"disposable-salt").unwrap();
        let hash = argon2::Argon2::default()
            .hash_password(b"disposable-password", &salt)
            .unwrap()
            .to_string();
        let legacy = json!({"username":"admin","password_hash":hash});
        fs::write(dir.path().join("admin.json"), legacy.to_string()).unwrap();
        let value = admin_load(dir.path()).unwrap().unwrap();
        assert_eq!(serde_json::to_value(value).unwrap(), legacy);
        admin::load(dir.path()).unwrap();
        assert!(!dir.path().join("initial-admin-password").exists());
        let credentials: admin::Credentials = serde_json::from_value(legacy).unwrap();
        assert!(admin_save(dir.path(), &credentials, false).is_err());
    }

    #[test]
    fn duplicate_legacy_ids_abort_instead_of_silently_losing_rows() {
        let dir = tempfile::tempdir().unwrap();
        let job = crate::analytics::tests::job();
        let value =
            json!({"watches":[],"changes":[],"deployments":[job.clone(),job],"environment":{}});
        fs::write(dir.path().join("monitoring.json"), value.to_string()).unwrap();
        assert!(open(dir.path()).is_err());
        let connection = Connection::open(dir.path().join("actions.sqlite3")).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn upgrades_schema_one_without_changing_existing_deployment_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = monitoring::Store::default();
        store.deployments.push(crate::analytics::tests::job());
        monitoring_save(dir.path(), &store).unwrap();
        let c = open(dir.path()).unwrap();
        c.execute_batch("DROP TABLE retention_policies; DELETE FROM schema_migrations WHERE version=2; PRAGMA user_version=1;").unwrap();
        let c = open(dir.path()).unwrap();
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            serde_json::to_value(monitoring_load(dir.path()).unwrap()).unwrap(),
            serde_json::to_value(store).unwrap()
        );
    }

    #[test]
    fn malformed_import_can_be_retried_and_future_schema_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("monitoring.json"), "not JSON").unwrap();
        assert!(open(dir.path()).is_err());
        let connection = Connection::open(dir.path().join("actions.sqlite3")).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        fs::write(
            dir.path().join("monitoring.json"),
            serde_json::to_vec(&monitoring::Store::default()).unwrap(),
        )
        .unwrap();
        open(dir.path()).unwrap();
        connection.pragma_update(None, "user_version", 99).unwrap();
        assert!(open(dir.path()).is_err());
    }
}

pub fn monitoring_save_with_retention(
    data: &Path,
    value: &monitoring::Store,
    project: &str,
    report: &Value,
) -> DbResult<()> {
    let mut connection = open(data)?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    write_monitoring(&tx, &serde_json::to_value(value)?)?;
    tx.execute("INSERT INTO retention_policies VALUES(?1,?2) ON CONFLICT(project_id) DO UPDATE SET payload=excluded.payload",params![project,report.to_string()])?;
    tx.commit()?;
    Ok(())
}
