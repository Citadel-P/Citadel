//! Revisions are immutable. Resolve them only for a detail read or operation.
use citadel_primitives::config_file::{ConfigFile, validate};
use citadel_primitives::file_binding::{self, FileBinding};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;
pub(super) enum Owner {
    Deployment(Uuid),
    Service(Uuid),
}
impl Owner {
    fn ids(&self) -> (Option<Uuid>, Option<Uuid>) {
        match self {
            Self::Deployment(id) => (Some(*id), None),
            Self::Service(id) => (None, Some(*id)),
        }
    }
    pub(super) async fn save(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        files: &mut Option<Vec<ConfigFile>>,
        destinations: Vec<String>,
    ) -> Result<(), String> {
        let Some(list) = files else { return Ok(()) };
        validate(list, destinations)?;
        let (deployment, service) = self.ids();
        let mut bytes = 0;
        for file in list.iter_mut() {
            let (previous, saved) = match file.revision {
                Some(id) => {
                    let (text, links) = self.read(tx, id).await?;
                    (Some(text), links)
                }
                None => (None, Vec::new()),
            };
            let changed = file
                .content
                .as_ref()
                .is_some_and(|s| Some(s) != previous.as_ref());
            if changed && !saved.is_empty() && file.bindings.is_none() {
                return Err(file_binding::INVALID.into());
            }
            let links = file.bindings.take().unwrap_or_else(|| saved.clone());
            let text = file
                .content
                .take()
                .or(previous)
                .ok_or("Provide file content.")?;
            file_binding::validate_config(&text, &links)?;
            bytes += text.len();
            if bytes > 4 * 1024 * 1024 {
                return Err("Configuration files exceed 4 MiB.".into());
            }
            if changed || saved != links {
                let (scope, owner) = match self {
                    Self::Deployment(id) => ("Deployment", *id),
                    Self::Service(id) => ("SwarmService", *id),
                };
                super::bindings::files::validate(tx, scope, owner, &links).await?;
                let id = Uuid::now_v7();
                sqlx::query("INSERT INTO workloadconfigfiles(id,deploymentid,swarmserviceid,content,bindings) VALUES($1,$2,$3,$4,$5)")
                    .bind(id).bind(deployment).bind(service).bind(text).bind(sqlx::types::Json(links)).execute(&mut **tx).await.map_err(|_|"Could not store the configuration file.")?;
                file.revision = Some(id);
            }
        }
        if list.is_empty() {
            *files = None;
        }
        Ok(())
    }
    async fn read(
        &self,
        conn: &mut PgConnection,
        id: Uuid,
    ) -> Result<(String, Vec<FileBinding>), String> {
        let (deployment, service) = self.ids();
        sqlx::query_as::<_, (String,sqlx::types::Json<Vec<FileBinding>>)>("SELECT content,bindings FROM workloadconfigfiles WHERE id=$1 AND (deploymentid=$2 OR swarmserviceid=$3)")
            .bind(id).bind(deployment).bind(service).fetch_optional(conn).await.map_err(|_|"Could not read the configuration file.")?.map(|(text,links)|(text,links.0)).ok_or("Unknown configuration file revision for this workload.".into())
    }
    pub(super) async fn load(
        &self,
        conn: &mut PgConnection,
        files: &mut Option<Vec<ConfigFile>>,
    ) -> Result<(), String> {
        for file in files.iter_mut().flatten() {
            let (text, links) = self
                .read(conn, file.revision.ok_or("Missing file revision.")?)
                .await?;
            file.content = Some(text);
            file.bindings = (!links.is_empty()).then_some(links);
        }
        Ok(())
    }
}
