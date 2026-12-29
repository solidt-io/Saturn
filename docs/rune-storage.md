# Private SQLite databases for Rune packages

A package can create its own tables, indexes, views, triggers and foreign keys. Two packages can both call a table `items`. Each installation gets a separate database on its owning machine, with an optional workspace scope. Disabling a package keeps its data. A new package with the same name starts with a new installation identity.

The [manifest parser](../crates/saturn-rune/src/package.rs), [Rune bindings](../crates/saturn-rune/src/actions.rs), [daemon](../crates/saturn-daemon/src/packages/storage.rs) and [storage service](../crates/saturn-plugin-store/src/lib.rs) share this contract. The `storage.sqlite` grant covers only declared private stores. Connecting to an external database, touching a user document or starting an agent requires separate authority.

## Write a package

For a project-specific list of cards, create `my-cards/plugin.toml` in the local package directory.

```toml
api = 1
id = "my-cards"
name = "My cards"
version = "1.0.0"
grants = ["commands.publish", "storage.sqlite"]

[entry]
actions = "actions.rn"

[[databases]]
name = "planner"
scope = "workspace"
migrations = ["001.sql"]
```

Use `workspace` for an explicitly selected Saturn project and `machine` for one database on the daemon. A `device` store belongs to a local client. The daemon refuses to resolve it. The host chooses the machine, installation identity and approved workspace. A script supplies only a declared logical database name.

Put the first schema in `001.sql`.

```sql
CREATE TABLE cards (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL UNIQUE,
    position INTEGER NOT NULL
);
CREATE INDEX cards_by_position ON cards(position, id);
```

Register a command in `actions.rn`. A single `sql::transaction` can combine writes and reads, with one result per statement.

```rust
pub fn setup() {
    saturn::command("add", "Add a card", add);
}

pub async fn add(ctx) {
    let result = sql::transaction("planner", [
        #{ sql: "INSERT INTO cards(title,position) VALUES (?1,?2)",
           params: [ctx.args.title, ctx.args.position] },
        #{ sql: "SELECT id,title FROM cards ORDER BY position,id LIMIT 50",
           params: [] }
    ]).await?;
    Ok(result[1].rows)
}
```

For one statement, use `sql::query("planner", "SELECT id FROM cards WHERE title=?1", [title]).await?`. Bind user input as parameters. Each statement returns `columns`, `rows`, `changes` and `lastInsertId`. Fields in a row follow the order of `columns`. Prefer `INSERT ... RETURNING id` when you need an exact key. Values support nulls, signed 64-bit integers, finite reals, UTF-8 text and blobs encoded as `{"blob":"AQID"}`. Boolean inputs bind as integers.

Preview the local installation and inspect its grants and code before approving. Replace `PROJECT_ID` and `HASH` with the project ID and approval from your own preview.

```sh
saturn package install my-cards --workspace PROJECT_ID
saturn package install my-cards --workspace PROJECT_ID --approve HASH
saturn package run my-cards add --workspace PROJECT_ID --args '{"title":"First card","position":1}'
saturn package storage list
```

For an upgrade, append `"002.sql"` to the migration list and put `ALTER TABLE cards ADD COLUMN done INTEGER NOT NULL DEFAULT 0;` in that file. Keep every previous migration byte-for-byte identical. The file order defines the version, starting at one. Use the normal package upgrade preview and approval. Opening a view, reconnecting or editing a command never runs a migration.

## Manage data

| Goal | Action |
| --- | --- |
| Inspect | `saturn package storage list` shows opaque store IDs, owners, scopes, states, schema versions, sizes including backups, revision and last use in Unix milliseconds. A missing or unreadable image has a `problem`. |
| Back up | `saturn package storage backup STORE` creates a consistent SQLite snapshot. |
| Disable or uninstall | Use the package operation with preview and approval. The service revokes all old handles. Enabling again needs the verified installation and a current grant. A removed local installation can be explicitly reconnected using its retained receipt. |
| Restore | Disable the package, list stores, then use `saturn package storage restore STORE BACKUP REVISION`. The host rechecks the revision and inactive state. It keeps both the selected backup and the pre-restore database. Enable a package with compatible migration history. |
| Delete one backup | `saturn package storage delete STORE --backup BACKUP` previews that backup only. Repeat with `--approve HASH` after review. |
| Delete a store | Disable or uninstall first. Run `saturn package storage delete STORE`, inspect machine, workspace, bytes and affected backups, then repeat with `--approve HASH` if intended. |

**Deleting a store includes its managed backups.** A restore or package rollback cannot recover a purged database. User documents, portable exports, other installations, other projects and daemon history are outside storage cleanup. Switching providers starts with separate data. Re-enabling the previous provider reconnects its retained data. To use an older schema, explicitly restore a matching backup while the package is disabled.

## Host contract and recovery

- Pass a dedicated local directory to `Storage::open`. On the daemon this is `paths.data/rune-stores`. Keep it outside source code, managed documents and synchronization. The storage catalog and files are owner-controlled. The API does not expose a path or a raw SQLite connection to scripts.
- Resolve a `StoreKey` from the verified package ID, installation identity, machine, approved scope and logical database name. Verify the current grant and generation on every dispatch. Scripts cannot grant themselves permission by supplying a familiar ID. `Storage::active` can only reopen an active generation.
- Use `Storage::transition` to activate, disable and uninstall a set together. The service takes an exclusive lease, verifies checksums against the protected ledger and uses SQLite's online backup API to prepare candidate images. The original databases stay intact. Pending migrations and ledger entries commit together on each candidate. One catalog transaction publishes the entire set, retains previous images as backups and revokes superseded handles. A failed operation leaves existing handles usable. Retrying the same active schema is idempotent.
- Call `Database::run` from asynchronous handlers. It uses a bounded blocking worker pool and signals cancellation if the future is dropped. Use `Database::transaction` on a blocking worker. All operations hold a shared lease until SQLite connections close. A disable or restore waits for in-flight transactions and invalidates old handles across clients. If acknowledgement was lost, inspect the data before repeating a write.
- Preview a purge on the owning machine. Check explicit owner consent before passing the complete `Deletion` back to `Storage::delete`. The service compares the store, revision, selection and sizes under the exclusive lease, persists deletion intent, then removes only catalog-owned SQLite files and sidecars. It checks canonical IDs and rejects symbolic links and Unix hard links. Startup and `retry_pending` resume interrupted cleanup without loading any plugin. Treat an unreachable owner as pending until it confirms completion.

### Portable transfer for host integrations

The [Rust transfer API](../crates/saturn-plugin-store/src/transfer.rs) transfers one bounded record set. A host must establish a common `Format { name, version }` and obtain explicit consent. A SQLite backup restores a single installation. Use a portable `Export` to copy data between compatible installations.

1. Call `Database::export` with a read-only query that aliases fields to the agreed format. An owner can use `Storage::export` to read a retained store without executing a missing plugin. The export contains only the format, columns and typed rows.
2. Build an `ImportTarget` from the destination's supported table and mapping from portable fields to destination columns. Call `Database::preview_import`. It executes the inserts, checks constraints and row counts, then rolls back. Show skipped fields, conflicts, destination and counts.
3. On explicit confirmation, call `Database::import` with the same records, mapping and preview. It verifies the destination revision and payload fingerprint, rechecks counts and refuses any conflict. Switch providers only after success. No SQL or filesystem path is accepted from a portable export.

## Limits and testing

- Each live image is limited to 64 MiB with up to eight retained backups. An operation that needs an additional backup stops until the owner removes one. Staging copies, SQLite journals, temporary query files and the catalog also need disk space.
- Each transaction allows 64 statements, 256 parameters per statement, 64 KiB of SQL per statement, 128 KiB per SQLite value or row, 4,096 returned rows and a 256 KiB serialized reply. The query service also bounds aggregate request data, result data, connection waits, instructions and elapsed time. Errors and oversized replies roll back the batch.
- The authorizer denies file attachment, extension loading, pragmas, explicit transaction control, access to the private ledger and unsupported functions. Schema changes are restricted to migrations. Trust decisions still belong to the host. A SQLite authorizer cannot contain a process-wide failure or protect files from unrelated code running with the same OS privileges.
- Run `cargo test --locked -p saturn-plugin-store`. [The tests](../crates/saturn-plugin-store/src/tests.rs) cover Cycle Planner, isolated identities, SQL and filesystem abuse, migration failure, partial cleanup recovery, cancellation, overlapping WAL clients, profile changes, backup limits and conflict-safe transfers.
