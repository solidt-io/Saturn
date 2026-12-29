use std::{fs, path::Path};

use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use crate::*;

fn key() -> StoreKey {
    StoreKey {
        plugin: "example.cycle".into(),
        identity: "locally-pinned-installation".into(),
        machine: "machine-1".into(),
        workspace: "workspace-1".into(),
        name: "planner".into(),
    }
}

fn setup() -> (TempDir, Storage) {
    let dir = tempdir().unwrap();
    let storage = Storage::open(dir.path().join("stores")).unwrap();
    (dir, storage)
}

fn migrations(sql: &[&str]) -> Vec<Migration> {
    sql.iter()
        .enumerate()
        .map(|(index, sql)| Migration {
            version: index as u32 + 1,
            sql: sql.to_string(),
        })
        .collect()
}

fn stmt(sql: &str, params: Vec<Value>) -> Statement {
    Statement {
        sql: sql.to_string(),
        params,
    }
}

fn execute(db: &Database, sql: &str) -> Result<Output> {
    Ok(db.transaction(&[stmt(sql, vec![])])?.remove(0))
}

fn scalar(db: &Database, sql: &str) -> Value {
    execute(db, sql).unwrap().rows[0][0].clone()
}

const ITEMS: &str = "CREATE TABLE items (id INTEGER PRIMARY KEY, title TEXT NOT NULL UNIQUE);";
const CYCLES: &str = "
    CREATE TABLE cycles (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
    CREATE TABLE cards (
        id INTEGER PRIMARY KEY,
        cycle_id INTEGER NOT NULL REFERENCES cycles(id),
        title TEXT NOT NULL,
        position INTEGER NOT NULL
    );
    CREATE INDEX cards_in_cycle ON cards(cycle_id,position);
    CREATE VIEW plan AS SELECT title,name FROM cards JOIN cycles ON cards.cycle_id = cycles.id;
    CREATE TABLE events(title TEXT NOT NULL);
    CREATE TRIGGER move_event AFTER UPDATE OF cycle_id ON cards BEGIN
        INSERT INTO events(title) VALUES('moved; ' || NEW.title);
    END;";

#[tokio::test]
async fn cycle_planner_survives_reload_restart_and_failed_upgrade() {
    let (dir, storage) = setup();
    let v1 = migrations(&[CYCLES]);
    let db = storage.activate(key(), &v1, true).unwrap();
    let result = db
        .run(vec![
            stmt(
                "INSERT INTO cycles(name) VALUES (?1),(?2)",
                vec![json!("Nu"), json!("Næste")],
            ),
            stmt(
                "INSERT INTO cards(cycle_id,title,position) VALUES (?1,?2,?3) RETURNING id",
                vec![json!(1), json!("Kør prøven 🪐"), json!(0)],
            ),
            stmt(
                "UPDATE cards SET cycle_id=?1 WHERE id=?2",
                vec![json!(2), json!(1)],
            ),
            stmt("SELECT title,name FROM plan", vec![]),
        ])
        .await
        .unwrap();
    assert_eq!(result[0].changes, 2);
    assert_eq!(result[1].rows, vec![vec![json!(1)]]);
    assert_eq!(result[1].last_insert_id, Some(1));
    assert_eq!(result[2].changes, 1);
    assert_eq!(result[3].columns, ["title", "name"]);
    assert_eq!(
        result[3].rows,
        vec![vec![json!("Kør prøven 🪐"), json!("Næste")]]
    );
    assert_eq!(
        scalar(&db, "SELECT title FROM events"),
        "moved; Kør prøven 🪐"
    );
    assert!(execute(&db, "INSERT INTO cards VALUES(99,999,'broken FK',0)").is_err());

    let again = storage.activate(key(), &v1, true).unwrap();
    assert_eq!(again.id(), db.id());
    assert_eq!(scalar(&db, "SELECT count(*) FROM cards"), 1);
    assert!(storage.list().unwrap()[0].backups.is_empty());
    drop((again, db, storage));

    let storage = Storage::open(dir.path().join("stores")).unwrap();
    let old = storage.active(&key(), true).unwrap();
    assert_eq!(scalar(&old, "SELECT name FROM plan"), "Næste");
    let v2_sql = "ALTER TABLE cards ADD COLUMN done INTEGER NOT NULL DEFAULT 0;";
    let current = storage
        .activate(key(), &migrations(&[CYCLES, v2_sql]), true)
        .unwrap();
    assert!(matches!(execute(&old, "SELECT 1"), Err(Error::Inactive)));
    assert_eq!(scalar(&current, "SELECT done FROM cards"), 0);
    let broken = migrations(&[
        CYCLES,
        v2_sql,
        "UPDATE cards SET done=1; INSERT INTO missing VALUES(1);",
    ]);
    assert!(matches!(
        storage.activate(key(), &broken, true),
        Err(Error::Migration { version: 3, .. })
    ));
    assert_eq!(scalar(&current, "SELECT done FROM cards"), 0);
    let info = &storage.list().unwrap()[0];
    assert_eq!(info.version, 2);
    assert_eq!(info.backups.len(), 1);
    assert_eq!(info.backups[0].version, 1);
    assert!(info.last_used > 0 && info.bytes > info.backups[0].bytes);
    assert!(matches!(
        storage.activate(key(), &v1, true),
        Err(Error::History(2))
    ));
    assert!(matches!(
        storage.activate(key(), &migrations(&[ITEMS, v2_sql]), true),
        Err(Error::History(1))
    ));
    storage.restore(current.id(), &info.backups[0].id).unwrap();
    assert!(matches!(storage.active(&key(), true), Err(Error::Inactive)));
    let restored = storage.activate(key(), &v1, true).unwrap();
    assert_eq!(scalar(&restored, "SELECT count(*) FROM cards"), 1);
    assert!(execute(&restored, "SELECT done FROM cards").is_err());
    assert!(execute(&current, "SELECT name FROM plan").is_err());
}

#[test]
fn types_parameter_binding_and_rollback_preserve_data() {
    let (_dir, storage) = setup();
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    let title = json!("x'); DROP TABLE items; --");
    let params = vec![
        title.clone(),
        json!(1),
        json!(-2),
        json!(0.25),
        Value::Null,
        json!({"blob":"AQIDAA=="}),
    ];
    let outputs = db
        .transaction(&[
            stmt("INSERT INTO items(title) VALUES (?)", vec![title.clone()]),
            stmt("SELECT ?1,?2,?3,?4,?5,?6", params.clone()),
        ])
        .unwrap();
    assert_eq!(outputs[1].rows[0], params);
    assert_eq!(scalar(&db, "SELECT title FROM items"), title);
    let failed = db.transaction(&[
        stmt("DELETE FROM items", vec![]),
        stmt("INSERT INTO items DEFAULT VALUES", vec![]),
    ]);
    assert!(failed.is_err());
    assert_eq!(scalar(&db, "SELECT title FROM items"), title);
    assert!(
        db.transaction(&[stmt("SELECT ?1", vec![json!(true)])])
            .unwrap()[0]
            .rows[0][0]
            == 1
    );
    for value in [
        json!({"blob":"!!"}),
        json!({"blob":"AQ==","extra":1}),
        json!([1]),
        json!(u64::MAX),
    ] {
        assert!(db.transaction(&[stmt("SELECT ?1", vec![value])]).is_err());
    }
    for sql in [
        "",
        "/* nothing */",
        "SELECT ?",
        "SELECT 1; SELECT 2",
        "SELECT 1\0;DELETE FROM items",
        "SELECT CAST(X'ff' AS TEXT)",
        "SELECT 1e999",
    ] {
        assert!(execute(&db, sql).is_err(), "{sql}");
    }
}

#[test]
fn identity_machine_workspace_and_scope_never_alias() {
    let (_dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    assert!(matches!(
        storage.activate(key(), &schema, false),
        Err(Error::Denied)
    ));
    assert!(storage.list().unwrap().is_empty());
    let keys = [
        key(),
        StoreKey {
            name: "other".into(),
            ..key()
        },
        StoreKey {
            identity: "new owner".into(),
            ..key()
        },
        StoreKey {
            workspace: "workspace-2".into(),
            ..key()
        },
        StoreKey {
            machine: "machine-2".into(),
            ..key()
        },
        StoreKey {
            plugin: "example.extra".into(),
            ..key()
        },
    ];
    let mut ids = std::collections::BTreeSet::new();
    for (i, key) in keys.iter().enumerate() {
        let db = storage.activate(key.clone(), &schema, true).unwrap();
        assert!(ids.insert(db.id().to_owned()));
        execute(&db, &format!("INSERT INTO items VALUES(1, 'record-{i}')")).unwrap();
    }
    for (i, key) in keys.iter().enumerate() {
        assert!(matches!(storage.active(key, false), Err(Error::Denied)));
        assert_eq!(
            scalar(
                &storage.active(key, true).unwrap(),
                "SELECT title FROM items"
            ),
            format!("record-{i}")
        );
    }
    for name in ["..", "other/../store", "", "nul\0sql"] {
        assert!(
            storage
                .activate(
                    StoreKey {
                        name: name.into(),
                        ..key()
                    },
                    &schema,
                    true
                )
                .is_err()
        );
    }
    assert_eq!(storage.list().unwrap().len(), keys.len());
}

#[test]
fn package_activation_is_all_or_nothing_across_databases() {
    let (dir, storage) = setup();
    let first = key();
    let second = StoreKey {
        name: "index".into(),
        ..key()
    };
    let schema = migrations(&[ITEMS]);
    let invalid = migrations(&[ITEMS, "DROP TABLE missing"]);
    assert!(
        storage
            .activate_all(
                &[
                    (first.clone(), schema.clone()),
                    (second.clone(), invalid.clone())
                ],
                true
            )
            .is_err()
    );
    assert!(storage.list().unwrap().is_empty());
    assert_eq!(
        fs::read_dir(dir.path().join("stores"))
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_dir())
            .count(),
        0
    );
    let old = storage
        .activate_all(
            &[
                (first.clone(), schema.clone()),
                (second.clone(), schema.clone()),
            ],
            true,
        )
        .unwrap();
    let next = migrations(&[ITEMS, "ALTER TABLE items RENAME COLUMN title TO item;"]);
    assert!(
        storage
            .activate_all(
                &[(first.clone(), next.clone()), (second.clone(), invalid)],
                true
            )
            .is_err()
    );
    assert!(
        storage
            .list()
            .unwrap()
            .iter()
            .all(|s| s.version == 1 && s.backups.is_empty())
    );
    for db in &old {
        execute(db, "INSERT INTO items(title) VALUES('original')").unwrap();
    }
    let upgraded = storage
        .activate_all(&[(first, next.clone()), (second, next)], true)
        .unwrap();
    for db in upgraded {
        assert_eq!(scalar(&db, "SELECT item FROM items"), "original");
    }
    assert!(
        old.iter()
            .all(|db| execute(db, "SELECT * FROM items").is_err())
    );
}

#[test]
fn disable_uninstall_and_reenable_revoke_every_handle() {
    let (dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let first = storage.activate(key(), &schema, true).unwrap();
    execute(&first, "INSERT INTO items VALUES (1,'kept')").unwrap();
    let peer = Storage::open(dir.path().join("stores")).unwrap();
    let clone = peer.active(&key(), true).unwrap();
    storage.disable(first.id()).unwrap();
    assert!(execute(&clone, "SELECT 1").is_err());
    assert_eq!(peer.list().unwrap()[0].state, "disabled");
    let second = peer.activate(key(), &schema, true).unwrap();
    assert_eq!(first.id(), second.id());
    assert!(execute(&first, "INSERT INTO items VALUES(2,'bad')").is_err());
    assert!(execute(&clone, "SELECT 1").is_err());
    storage.uninstall(first.id()).unwrap();
    assert_eq!(peer.list().unwrap()[0].state, "uninstalled");
    assert!(peer.activate(key(), &schema, false).is_err());
    let third = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&third, "SELECT title FROM items"), "kept");
    assert!(execute(&second, "SELECT 1").is_err());
}

fn image_path(root: &Path, id: &str) -> std::path::PathBuf {
    let catalog = Connection::open(root.join("catalog.sqlite")).unwrap();
    let image: String = catalog
        .query_row("SELECT image FROM stores WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    root.join(id).join(format!("{image}.sqlite"))
}

#[test]
fn backups_are_consistent_and_scoped_and_cleanup_is_confirmed() {
    let (dir, storage) = setup();
    let root = dir.path().join("stores");
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let other = storage
        .activate(
            StoreKey {
                workspace: "other".into(),
                ..key()
            },
            &schema,
            true,
        )
        .unwrap();
    execute(&other, "INSERT INTO items VALUES(1,'other')").unwrap();
    let external = Connection::open(image_path(&root, db.id())).unwrap();
    external.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO items VALUES (1,'in wal')").unwrap();
    let snapshot = storage.backup(db.id()).unwrap();
    drop(external);
    execute(&db, "UPDATE items SET title='after'").unwrap();
    assert!(storage.restore(other.id(), &snapshot.id).is_err());
    storage.restore(db.id(), &snapshot.id).unwrap();
    let db = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&db, "SELECT title FROM items"), "in wal");
    let backup = storage
        .preview_delete_backup(db.id(), &snapshot.id)
        .unwrap();
    assert_eq!(backup.bytes, snapshot.bytes);
    storage.delete(&backup).unwrap();
    assert!(storage.restore(db.id(), &snapshot.id).is_err());
    let stale = storage.preview_delete(db.id()).unwrap();
    execute(&db, "UPDATE items SET title='edited'").unwrap();
    assert!(matches!(storage.delete(&stale), Err(Error::Changed)));
    let mut forged = storage.preview_delete(db.id()).unwrap();
    forged.store.machine = "wrong".into();
    assert!(matches!(storage.delete(&forged), Err(Error::Changed)));
    let markdown = root.join(db.id()).join("tasks.md");
    fs::write(&markdown, "keep me").unwrap();
    let preview = storage.preview_delete(db.id()).unwrap();
    assert_eq!(preview.store.backups.len(), 1);
    assert_eq!(preview.store.workspace, key().workspace);
    assert_eq!(preview.bytes, preview.store.bytes);
    let data = image_path(&root, db.id());
    storage.delete(&preview).unwrap();
    assert!(!data.exists());
    assert_eq!(fs::read_to_string(markdown).unwrap(), "keep me");
    assert_eq!(scalar(&other, "SELECT title FROM items"), "other");
    assert!(execute(&db, "SELECT 1").is_err());
    let replacement = storage.activate(key(), &schema, true).unwrap();
    assert_ne!(replacement.id(), db.id());
    assert_eq!(scalar(&replacement, "SELECT count(*) FROM items"), 0);
}

#[test]
fn export_preview_rejects_conflicts_and_verifies_destination() {
    let (_dir, storage) = setup();
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    let dest = storage
        .activate(
            StoreKey {
                plugin: "target".into(),
                ..key()
            },
            &migrations(&["CREATE TABLE replacement(id INTEGER PRIMARY KEY, label TEXT UNIQUE);"]),
            true,
        )
        .unwrap();
    execute(&db, "INSERT INTO items(title) VALUES('one'),('two')").unwrap();
    let format = Format {
        name: "portable.cards".into(),
        version: 1,
    };
    let select = stmt(
        "SELECT id,title,'ignore' AS notes FROM items ORDER BY id",
        vec![],
    );
    let export = db.export(&format, &select).unwrap();
    assert!(
        db.export(&format, &stmt("DELETE FROM items RETURNING *", vec![]))
            .is_err()
    );
    let saved = serde_json::to_string(&export).unwrap();
    storage.uninstall(db.id()).unwrap();
    assert!(db.export(&format, &select).is_err());
    let retained = storage.export(db.id(), &format, &select).unwrap();
    assert_eq!(retained, serde_json::from_str::<Export>(&saved).unwrap());
    assert!(
        storage
            .export(
                db.id(),
                &format,
                &stmt("UPDATE items SET title='bad'", vec![])
            )
            .is_err()
    );

    let mut target = ImportTarget {
        format: format.clone(),
        table: "replacement".into(),
        fields: [("id".into(), "id".into()), ("title".into(), "label".into())].into(),
    };
    let preview = dest.preview_import(&export, &target).unwrap();
    assert_eq!(preview.skipped_fields, vec!["notes"]);
    assert_eq!((preview.records, preview.before, preview.after), (2, 0, 2));
    assert!(preview.conflicts.is_empty());
    assert_eq!(scalar(&dest, "SELECT count(*) FROM replacement"), 0);
    let mut changed = export.clone();
    changed.rows[0][1] = json!("different");
    assert!(matches!(
        dest.import(&changed, &target, &preview),
        Err(Error::Changed)
    ));
    execute(&dest, "INSERT INTO replacement VALUES(2,'two')").unwrap();
    assert!(matches!(
        dest.import(&export, &target, &preview),
        Err(Error::Changed)
    ));
    let collision = dest.preview_import(&export, &target).unwrap();
    assert_eq!(collision.conflicts[0].row, 2);
    assert!(matches!(
        dest.import(&export, &target, &collision),
        Err(Error::Conflict)
    ));
    assert_eq!(scalar(&dest, "SELECT count(*) FROM replacement"), 1);
    execute(&dest, "DELETE FROM replacement").unwrap();
    target.format.version = 2;
    assert!(dest.preview_import(&export, &target).is_err());
    target.format.version = 1;
    let preview = dest.preview_import(&export, &target).unwrap();
    assert_eq!(dest.import(&export, &target, &preview).unwrap(), 2);
    assert_eq!(
        scalar(&dest, "SELECT label FROM replacement WHERE id=2"),
        "two"
    );
    assert_eq!(storage.export(db.id(), &format, &select).unwrap(), retained);
    assert!(dest.import(&export, &target, &preview).is_err());

    target.table = "replacement\"; DROP TABLE replacement;--".into();
    assert!(dest.preview_import(&export, &target).is_err());
    target.table = "__saturn_migrations".into();
    target.fields = [
        ("id".into(), "version".into()),
        ("title".into(), "checksum".into()),
    ]
    .into();
    assert!(dest.preview_import(&export, &target).is_err());
    assert_eq!(scalar(&dest, "SELECT count(*) FROM replacement"), 2);
}

#[test]
fn transfer_preview_catches_hidden_trigger_effects_and_deferred_fk() {
    let (_dir, storage) = setup();
    let schema = migrations(&["
        CREATE TABLE parent(id INTEGER PRIMARY KEY);
        CREATE TABLE child(parent INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TABLE tags(tag INTEGER);
        CREATE TRIGGER extra AFTER INSERT ON tags BEGIN INSERT INTO tags VALUES(NEW.tag + 1); END;
    "]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let export = Export {
        format: Format {
            name: "numbers".into(),
            version: 1,
        },
        columns: vec!["n".into()],
        rows: vec![vec![json!(1)]],
    };
    for (table, column) in [("tags", "tag"), ("child", "parent")] {
        let target = ImportTarget {
            format: export.format.clone(),
            table: table.into(),
            fields: [("n".into(), column.into())].into(),
        };
        let preview = db.preview_import(&export, &target).unwrap();
        assert_eq!(preview.conflicts[0].row, 0);
        assert!(db.import(&export, &target, &preview).is_err());
        assert_eq!(scalar(&db, &format!("SELECT count(*) FROM {table}")), 0);
    }
}

#[test]
fn deny_schema_transactions_file_and_ledger_access_including_indirect_reads() {
    let (dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let sentinel = dir.path().join("unmanaged.sqlite");
    let other = storage
        .activate(
            StoreKey {
                identity: "other".into(),
                ..key()
            },
            &schema,
            true,
        )
        .unwrap();
    let private = image_path(&dir.path().join("stores"), other.id());
    let readonly_attacks = [
        "PRAGMA database_list",
        "PRAGMA foreign_keys=OFF",
        "PRAGMA writable_schema=ON",
        "PRAGMA journal_mode=WAL",
        "PRAGMA max_page_count=999999",
        "PRAGMA temp_store_directory='/tmp'",
        "SELECT * FROM pragma_database_list",
        "SELECT * FROM sqlite_dbpage",
        "SELECT * FROM pragma_table_info('__saturn_migrations')",
        "SELECT COUNT(*) FROM __SATURN_migrations",
        "SELECT checksum FROM [__saturn_migrations]",
        "DELETE FROM __saturn_migrations",
        "UPDATE __saturn_migrations SET checksum='forged'",
        "INSERT INTO __saturn_migrations VALUES(999,'invented')",
        "DROP TABLE __saturn_migrations",
        "ALTER TABLE __saturn_migrations RENAME TO ledger",
        "CREATE TRIGGER corrupt BEFORE INSERT ON __saturn_migrations BEGIN DELETE FROM items; END",
        "CREATE INDEX corrupt ON __saturn_migrations(checksum)",
        "CREATE TEMP TABLE scratch(x)",
        "CREATE VIRTUAL TABLE scratch USING fts5(title)",
        "SELECT load_extension('/no')",
        "SELECT writefile('/no',X'00')",
        "SELECT readfile('/no')",
        "SELECT fts3_tokenizer('simple')",
        "SELECT eval('SELECT 1')",
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT s",
        "RELEASE s",
        "VACUUM",
        "ATTACH DATABASE ':memory:' AS scratch",
        "DETACH main",
        "ANALYZE",
    ];
    for sql in readonly_attacks.iter().map(|s| s.to_string()).chain([
        format!("ATTACH '{}' AS other", private.display()),
        format!("ATTACH DATABASE '{}' AS outside", sentinel.display()),
        format!("VACUUM INTO '{}'", sentinel.display()),
    ]) {
        assert!(
            execute(&db, &sql).is_err(),
            "ordinary operation allowed {sql}"
        );
        let attack = migrations(&[ITEMS, &sql]);
        assert!(
            storage.activate(key(), &attack, true).is_err(),
            "migration allowed {sql}"
        );
    }
    for sql in [
        "CREATE TABLE another(id)",
        "ALTER TABLE items ADD COLUMN x",
        "CREATE VIEW names AS SELECT * FROM items",
        "DROP TABLE items",
        "CREATE INDEX titles ON items(title)",
        "CREATE TRIGGER t AFTER INSERT ON items BEGIN SELECT 1; END",
    ] {
        assert!(execute(&db, sql).is_err(), "{sql}");
    }
    assert!(
        db.transaction(&[stmt("VACUUM INTO ?1", vec![json!(sentinel)])])
            .is_err()
    );
    assert!(!sentinel.exists());
    assert_eq!(scalar(&db, "SELECT count(*) FROM items"), 0);
    let hiding = migrations(&[
        ITEMS,
        "
        CREATE VIEW ledger_leak AS SELECT * FROM __saturn_migrations;
        CREATE TRIGGER hidden AFTER INSERT ON items BEGIN DELETE FROM __saturn_migrations; END;
    ",
    ]);
    let upgraded = storage.activate(key(), &hiding, true).unwrap();
    assert!(execute(&upgraded, "SELECT * FROM ledger_leak").is_err());
    assert!(execute(&upgraded, "INSERT INTO items VALUES (1,'bad')").is_err());
    assert_eq!(scalar(&upgraded, "SELECT count(*) FROM items"), 0);
    assert!(storage.activate(key(), &hiding, true).is_ok());
}

#[test]
fn normal_schema_changes_indexes_triggers_and_cascades_are_supported() {
    let (_dir, storage) = setup();
    let initial="
        CREATE TABLE items(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, obsolete TEXT);
        CREATE TABLE linked(item_id INTEGER REFERENCES items(id) ON DELETE CASCADE);
        CREATE INDEX ix_title ON items(title);
        CREATE VIEW item_names AS SELECT title FROM items;
    ";
    let db = storage
        .activate(key(), &migrations(&[initial]), true)
        .unwrap();
    let id = execute(&db, "INSERT INTO items(title) VALUES ('keep')")
        .unwrap()
        .last_insert_id
        .unwrap();
    db.transaction(&[stmt("INSERT INTO linked VALUES (?)", vec![json!(id)])])
        .unwrap();
    let v2 = "
        DROP INDEX ix_title;
        ALTER TABLE items DROP COLUMN obsolete;
        ALTER TABLE items RENAME TO cards;
        ALTER TABLE cards RENAME COLUMN title TO label;
    ";
    let upgraded = storage
        .activate(key(), &migrations(&[initial, v2]), true)
        .unwrap();
    assert_eq!(scalar(&upgraded, "SELECT * FROM item_names"), "keep");
    execute(&upgraded, "DELETE FROM cards").unwrap();
    assert_eq!(scalar(&upgraded, "SELECT count(*) FROM linked"), 0);
}

#[test]
fn resource_limits_abort_and_roll_back_an_entire_batch() {
    let (dir, storage) = setup();
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    let start = std::time::Instant::now();
    for sql in [
        "WITH RECURSIVE t(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM t) SELECT sum(i) FROM t",
        "WITH RECURSIVE t(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM t WHERE i<5000) SELECT * FROM t",
        "WITH RECURSIVE t(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM t WHERE i<100) SELECT zeroblob(60000) FROM t",
        "WITH RECURSIVE t(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM t WHERE i<3) SELECT zeroblob(60000) FROM t",
        "SELECT zeroblob(900000)",
        "SELECT ?99999",
    ] {
        assert!(
            db.transaction(&[
                stmt("INSERT INTO items(title) VALUES('rolled back')", vec![]),
                stmt(sql, vec![])
            ])
            .is_err(),
            "{sql}"
        );
        assert_eq!(scalar(&db, "SELECT count(*) FROM items"), 0);
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(8));
    assert!(execute(&db, &format!("SELECT '{}'", "a".repeat(65536))).is_err());
    assert!(db.transaction(&vec![stmt("SELECT 1", vec![]); 65]).is_err());
    let root = dir.path().join("stores");
    let file = image_path(&root, db.id());
    let conn = files::image(
        &root,
        db.id(),
        file.file_stem().unwrap().to_str().unwrap(),
        false,
    )
    .unwrap();
    let pages: i64 = conn
        .query_row("PRAGMA max_page_count", [], |row| row.get(0))
        .unwrap();
    let size: i64 = conn
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .unwrap();
    assert_eq!(pages * size, 64 * 1024 * 1024);
    let mut locked = Connection::open(file).unwrap();
    let _transaction = locked
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(matches!(
        execute(&db, "DELETE FROM items"),
        Err(Error::Busy)
    ));
}

#[test]
fn profile_transition_activates_and_revokes_at_one_commit_point() {
    let (_dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let first = storage.activate(key(), &schema, true).unwrap();
    let second = storage
        .activate(
            StoreKey {
                name: "second".into(),
                ..key()
            },
            &schema,
            true,
        )
        .unwrap();
    let third = StoreKey {
        name: "third".into(),
        ..key()
    };
    let activate = [(third.clone(), schema.clone())];
    assert!(
        storage
            .transition(&activate, &[first.id()], &["missing"], true)
            .is_err()
    );
    assert_eq!(storage.list().unwrap().len(), 2);
    assert!(storage.active(&third, true).is_err());
    assert_eq!(scalar(&first, "SELECT 1"), 1);
    assert!(
        storage
            .transition(&[(key(), schema)], &[], &[first.id()], true)
            .is_err()
    );
    assert!(
        storage
            .transition(&activate, &[first.id()], &[first.id()], true)
            .is_err()
    );
    assert!(
        storage
            .transition(&activate, &[first.id()], &[second.id()], false)
            .is_err()
    );
    assert_eq!(scalar(&second, "SELECT 1"), 1);
    let enabled = storage
        .transition(&activate, &[first.id()], &[second.id()], true)
        .unwrap();
    assert_eq!(scalar(&enabled[0], "SELECT 1"), 1);
    assert!(execute(&first, "SELECT 1").is_err());
    assert!(execute(&second, "SELECT 1").is_err());
    let info = storage.list().unwrap();
    assert_eq!(
        info.iter().find(|r| r.id == first.id()).unwrap().state,
        "disabled"
    );
    assert_eq!(
        info.iter().find(|r| r.id == second.id()).unwrap().state,
        "uninstalled"
    );
}

#[test]
fn restart_discards_only_unpublished_candidates_and_resumes_partial_deletion() {
    let (dir, storage) = setup();
    let root = dir.path().join("stores");
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    execute(&db, "INSERT INTO items(title) VALUES('safe')").unwrap();
    let other = storage
        .activate(
            StoreKey {
                workspace: "other".into(),
                ..key()
            },
            &schema,
            true,
        )
        .unwrap();
    let unpublished = {
        // Recreate a process disappearing after a successful SQLite migration,
        // before publication. No process-local cleanup guard runs here.
        let catalog = storage.catalog(true).unwrap();
        let old = catalog.get(db.id()).unwrap();
        let source = catalog.current(&old, None).unwrap();
        let (image, mut candidate) = catalog.stage(db.id(), Some(&source)).unwrap();
        let upgraded = migrations(&[ITEMS, "UPDATE items SET title='invisible'"]);
        sql::migrate(
            &mut candidate,
            db.id(),
            Some(1),
            &upgraded,
            &sql::history(&upgraded).unwrap(),
        )
        .unwrap();
        root.join(db.id()).join(format!("{image}.sqlite"))
    };
    assert!(unpublished.exists());
    drop(storage);
    let storage = Storage::open(&root).unwrap();
    assert!(!unpublished.exists());
    assert_eq!(scalar(&db, "SELECT title FROM items"), "safe");
    let backup = storage.backup(db.id()).unwrap();
    let current = image_path(&root, db.id());
    let user_file = dir.path().join("project.md");
    fs::write(&user_file, "project").unwrap();
    {
        // The confirmation was durable and the first backup was removed,
        // but the owning process disappeared before deleting the live image.
        let catalog = Connection::open(root.join("catalog.sqlite")).unwrap();
        catalog
            .execute("UPDATE stores SET state='deleting' WHERE id=?1", [db.id()])
            .unwrap();
        fs::remove_file(root.join(db.id()).join(format!("{}.sqlite", backup.id))).unwrap();
    }
    assert!(execute(&db, "SELECT 1").is_err());
    assert!(storage.active(&key(), true).is_err());
    assert!(current.exists());
    drop(storage);
    let recovered = Storage::open(&root).unwrap();
    recovered.retry_pending().unwrap();
    assert!(!current.exists());
    assert_eq!(recovered.list().unwrap().len(), 1);
    assert_eq!(scalar(&other, "SELECT count(*) FROM items"), 0);
    assert_eq!(fs::read_to_string(user_file).unwrap(), "project");
}

#[test]
fn restore_handles_wal_reader_and_retains_prior_committed_writes() {
    let (dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let root = dir.path().join("stores");
    let reader = Connection::open(image_path(&root, db.id())).unwrap();
    reader
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        INSERT INTO items VALUES(1,'snapshot')",
        )
        .unwrap();
    let snapshot = storage.backup(db.id()).unwrap();
    let active = storage.list().unwrap()[0].revision;
    assert!(matches!(
        storage.restore_if_current(db.id(), &snapshot.id, active),
        Err(Error::Changed)
    ));
    reader
        .execute_batch("UPDATE items SET title='live'; BEGIN")
        .unwrap();
    let read = || {
        reader
            .query_row("SELECT title FROM items", [], |row| row.get::<_, String>(0))
            .unwrap()
    };
    assert_eq!(read(), "live");
    storage.disable(db.id()).unwrap();
    let inactive = storage.list().unwrap()[0].revision;
    assert!(matches!(
        storage.restore_if_current(db.id(), &snapshot.id, active),
        Err(Error::Changed)
    ));
    storage
        .restore_if_current(db.id(), &snapshot.id, inactive)
        .unwrap();
    assert_eq!(read(), "live");
    let restored = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&restored, "SELECT title FROM items"), "snapshot");
    assert!(execute(&db, "SELECT 1").is_err());
    reader.execute_batch("ROLLBACK").unwrap();
    drop(reader);
    let state = &storage.list().unwrap()[0];
    let prior = state.backups.iter().find(|b| b.id != snapshot.id).unwrap();
    storage.restore(db.id(), &prior.id).unwrap();
    let restored = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&restored, "SELECT title FROM items"), "live");
}

#[test]
fn restore_waits_for_an_inflight_host_writer_and_revokes_old_handles() {
    use std::{sync::mpsc, thread, time::Duration};
    let (dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let snapshot = storage.backup(db.id()).unwrap();
    let second = Storage::open(dir.path().join("stores")).unwrap();
    let peer = second.active(&key(), true).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let writer = thread::spawn(move || {
        peer.access(true, None, |conn, _| {
            sql::execute(
                conn,
                sql::Mode::Write,
                &[stmt("INSERT INTO items VALUES(1,'writer')", vec![])],
            )?;
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(())
        })
        .unwrap();
    });
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let id = db.id().to_owned();
    let restore = thread::spawn(move || {
        let result = second.restore(&id, &snapshot.id);
        done_tx.send(result).unwrap();
        snapshot.id
    });
    assert!(done_rx.recv_timeout(Duration::from_millis(35)).is_err());
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    done_rx
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
        .unwrap();
    let original = restore.join().unwrap();
    assert!(matches!(execute(&db, "SELECT 1"), Err(Error::Inactive)));
    let restored = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&restored, "SELECT count(*) FROM items"), 0);
    let state = &storage.list().unwrap()[0];
    let prior = state.backups.iter().find(|b| b.id != original).unwrap();
    storage.restore(db.id(), &prior.id).unwrap();
    let current = storage.activate(key(), &schema, true).unwrap();
    assert_eq!(scalar(&current, "SELECT title FROM items"), "writer");
}

#[cfg(unix)]
#[test]
fn symlink_hardlink_and_forged_catalog_paths_fail_closed() {
    use std::os::unix::fs::symlink;
    let (dir, storage) = setup();
    let root = dir.path().join("stores");
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    let approval = storage.preview_delete(db.id()).unwrap();
    let outside = dir.path().join("project.md");
    fs::write(&outside, "keep").unwrap();
    let active = image_path(&root, db.id());
    let original = root.join(db.id()).join("original");
    fs::rename(&active, &original).unwrap();
    symlink(&outside, &active).unwrap();
    assert!(storage.list().unwrap()[0].problem.is_some());
    assert!(matches!(execute(&db, "SELECT 1"), Err(Error::Ownership)));
    assert!(matches!(storage.delete(&approval), Err(Error::Ownership)));
    fs::remove_file(&active).unwrap();
    fs::hard_link(&outside, &active).unwrap();
    assert!(matches!(execute(&db, "SELECT 1"), Err(Error::Ownership)));
    assert!(matches!(storage.delete(&approval), Err(Error::Ownership)));
    fs::remove_file(&active).unwrap();
    fs::rename(original, &active).unwrap();
    let sidecar = active.with_extension("sqlite-wal");
    symlink(&outside, &sidecar).unwrap();
    assert!(matches!(execute(&db, "SELECT 1"), Err(Error::Ownership)));
    assert!(matches!(storage.delete(&approval), Err(Error::Ownership)));
    fs::remove_file(sidecar).unwrap();
    let replacement = root.join("elsewhere");
    fs::rename(root.join(db.id()), &replacement).unwrap();
    symlink(dir.path(), root.join(db.id())).unwrap();
    assert!(matches!(storage.delete(&approval), Err(Error::Ownership)));
    fs::remove_file(root.join(db.id())).unwrap();
    fs::rename(replacement, root.join(db.id())).unwrap();
    let catalog = Connection::open(root.join("catalog.sqlite")).unwrap();
    catalog
        .execute(
            "INSERT INTO pending(store,image) VALUES (?1,?2)",
            ("..", "project.md"),
        )
        .unwrap();
    assert!(matches!(storage.retry_pending(), Err(Error::Ownership)));
    assert_eq!(fs::read_to_string(outside).unwrap(), "keep");
    assert_eq!(scalar(&db, "SELECT 1"), 1);
}

#[test]
fn insert_metadata_never_leaks_a_previous_statements_id() {
    let (_dir, storage) = setup();
    let schema=migrations(&["
        CREATE TABLE first(id INTEGER PRIMARY KEY);
        CREATE TABLE second(id INTEGER PRIMARY KEY);
        CREATE TABLE key_value(key TEXT PRIMARY KEY) WITHOUT ROWID;
        CREATE TRIGGER record_id AFTER UPDATE ON first BEGIN INSERT INTO second(id) VALUES(NULL); END;
    "]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let output = db
        .transaction(&[
            stmt("INSERT INTO first VALUES(1)", vec![]),
            stmt("INSERT INTO second VALUES(1)", vec![]),
            stmt("INSERT OR IGNORE INTO second VALUES(1)", vec![]),
            stmt("UPDATE first SET id=2", vec![]),
            stmt("INSERT INTO key_value VALUES('demo')", vec![]),
            stmt("INSERT INTO first VALUES(0)", vec![]),
        ])
        .unwrap();
    assert_eq!(
        output.iter().map(|o| o.last_insert_id).collect::<Vec<_>>(),
        [Some(1), Some(1), None, None, None, Some(0)]
    );
}

#[test]
fn backups_do_not_expire_or_grow_without_a_limit() {
    let (_dir, storage) = setup();
    let schema = migrations(&[ITEMS]);
    let db = storage.activate(key(), &schema, true).unwrap();
    let mut snapshots = Vec::new();
    for _ in 0..8 {
        snapshots.push(storage.backup(db.id()).unwrap());
    }
    assert!(matches!(storage.backup(db.id()), Err(Error::Limit(_))));
    assert_eq!(storage.list().unwrap()[0].backups.len(), 8);
    let next = migrations(&[ITEMS, "ALTER TABLE items ADD COLUMN value"]);
    assert!(matches!(
        storage.activate(key(), &next, true),
        Err(Error::Limit(_))
    ));
    assert_eq!(scalar(&db, "SELECT count(*) FROM items"), 0);
    let approved = storage
        .preview_delete_backup(db.id(), &snapshots[0].id)
        .unwrap();
    storage.delete(&approved).unwrap();
    let updated = storage.activate(key(), &next, true).unwrap();
    assert_eq!(scalar(&updated, "SELECT count(value) FROM items"), 0);
    assert_eq!(storage.list().unwrap()[0].backups.len(), 8);
}

#[tokio::test]
async fn cancelled_async_writes_rollback_without_blocking_the_runtime() {
    use std::{
        fs::File,
        time::{Duration, Instant},
    };
    let (dir, storage) = setup();
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    let root = dir.path().join("stores");
    let mut lock = Connection::open(image_path(&root, db.id())).unwrap();
    let guard = lock
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let queued = db.clone();
    let request = tokio::spawn(async move {
        queued
            .run(vec![stmt(
                "INSERT INTO items(title) VALUES('cancelled')",
                vec![],
            )])
            .await
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let catalog = File::open(root.join("catalog.lock")).unwrap();
        if catalog.try_lock().is_err() {
            break;
        }
        drop(catalog);
        assert!(
            Instant::now() < deadline,
            "storage worker did not acquire the lease"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    drop(guard);
    storage.disable(db.id()).unwrap();
    let db = storage
        .activate(key(), &migrations(&[ITEMS]), true)
        .unwrap();
    assert_eq!(scalar(&db, "SELECT count(*) FROM items"), 0);
}
