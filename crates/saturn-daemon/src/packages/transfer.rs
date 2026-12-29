//! Host-initiated exports and transfers. Scripts cannot enumerate stores or
//! supply the destination of a transfer. The source remains read-only.
use super::*;
use saturn_plugin_store::{
    Export, Format, ImportPreview, ImportTarget, Statement, Storage, StoreInfo, StoreKey,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Transfer {
    id: String,
    format: String,
    version: u32,
    source_id: Option<String>,
    records: Option<Export>,
    confirmation: Option<ImportPreview>,
}

impl Lock {
    fn formats(&self, store: &StoreInfo) -> Result<Vec<package::Portable>> {
        ensure!(store.machine == self.machine, "Unexpected store owner");
        if let Some(installed) = self
            .installed
            .get(&store.plugin)
            .filter(|p| p.identity == store.identity)
        {
            let manifest = installed.release.release()?.manifest;
            return Ok(manifest
                .databases
                .into_iter()
                .find(|db| db.name == store.name)
                .map(|d| d.formats)
                .unwrap_or_default());
        }
        Ok(self
            .receipts
            .get(&store.identity)
            .and_then(|r| r.formats.get(&store.name))
            .cloned()
            .unwrap_or_default())
    }
    fn portable(&self, store: &StoreInfo, format: &Format) -> Result<package::Portable> {
        self.formats(store)?
            .into_iter()
            .find(|f| f.name == format.name && f.version == format.version)
            .context("No common format and version")
    }
}

impl Core {
    pub(super) fn managed_stores(&self, storage: &Storage) -> Result<Value> {
        let state = self.packages.current();
        let mut out = Vec::new();
        for store in storage.list()? {
            let mut item = json!(store);
            let formats = state.lock.formats(&store).unwrap_or_default();
            item["formats"]=Value::Array(formats.iter().map(|f|json!({
                "name":f.name,"version":f.version,"export":f.export.is_some(),"import":f.table.is_some() && store.state=="active"
            })).collect());
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    pub(super) fn transfer_records(
        &self,
        storage: &Storage,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let request: Transfer = serde_json::from_value(params)?;
        let state = self.packages.current();
        let format = Format {
            name: request.format,
            version: request.version,
        };
        let stores = storage.list()?;
        let find = |id: &str| {
            stores
                .iter()
                .find(|s| s.id == id && s.machine == state.lock.machine)
                .context("Unknown store on this machine")
        };
        let store = find(&request.id)?;
        let export = |source: &StoreInfo| -> Result<Export> {
            let sql = state
                .lock
                .portable(source, &format)?
                .export
                .context("No export for this record type")?;
            Ok(storage.export(
                &source.id,
                &format,
                &Statement {
                    sql,
                    params: vec![],
                },
            )?)
        };
        if method == "storage.export" {
            return Ok(json!(export(store)?));
        }
        let source = match (request.source_id, request.records) {
            (Some(source), None) if source != store.id => export(find(&source)?)?,
            (None, Some(records)) => records,
            _ => anyhow::bail!("Select one other store or a portable export"),
        };
        ensure!(
            store.state == "active" && source.format == format,
            "Choose a compatible active target"
        );
        let item = state.lock.portable(store, &format)?;
        let target = ImportTarget {
            format,
            table: item.table.context("No import for this record type")?,
            fields: item.fields,
        };
        let live = state
            .generation
            .active
            .iter()
            .find(|p| p.identity == store.identity)
            .context("Enable the target before importing")?;
        let key = StoreKey {
            machine: store.machine.clone(),
            workspace: store.workspace.clone(),
            plugin: store.plugin.clone(),
            identity: store.identity.clone(),
            name: store.name.clone(),
        };
        let db = storage.active(&key, live.release.manifest.can(saturn_plugin_store::GRANT))?;
        ensure!(db.id() == request.id, "Destination changed");
        match method {
            "storage.previewImport" => Ok(json!(db.preview_import(&source, &target)?)),
            "storage.import" => {
                let confirmation = request.confirmation.context("Preview the transfer first")?;
                let count = db.import(&source, &target, &confirmation)?;
                Ok(json!({"imported":count,"id":store.id}))
            }
            _ => anyhow::bail!("Unsupported transfer"),
        }
    }
}
