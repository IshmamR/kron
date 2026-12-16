pub mod schema;
mod store;
mod write;

use std::fmt;
use std::path::{Path, PathBuf};

use futures::StreamExt;
use futures::channel::mpsc as async_mpsc;
use gpui_kit::{App, AppContext, Context, Entity, EventEmitter, Subscription, Task};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use uuid::Uuid;

use schema::{Key, Table};

pub use store::Store;
use write::Replayed;
pub use write::{Write, Writer};

/// DB names
const KRON_DB: &str = "kron.sqlite";
const DEVICE_DB: &str = "device.sqlite";
/// Imported files and templates, by hash, in the data directory.
const FILES_DIRECTORY: &str = "files";
/// The example's databases, inside the user's data directory.
const EXAMPLE_DIRECTORY: &str = "example";
/// The folder in the platform's data directory. Debug builds use their own,
/// so development never touches real data and resets by deleting it.
#[cfg(not(debug_assertions))]
const DATA_DIRECTORY: &str = "kron";
#[cfg(debug_assertions)]
const DATA_DIRECTORY: &str = "kron-dev";

/// Opens the databases in the data directory, migrating them, and starts the
/// writer thread.
pub fn open(cx: &mut App) -> Result<Entity<Database>, Error> {
    let (changes, changed) = async_mpsc::unbounded();
    let store = Store::open_data_directory(Some(changes))?;
    Ok(cx.new(|cx| Database::new(store, changed, cx)))
}

/// Opens databases for the example, empty, in `directory`
/// (`Database::example_directory`): nothing done in the example reaches the
/// user's data. What an example opened before left there is removed first.
pub fn open_example(directory: PathBuf, cx: &mut App) -> Result<Entity<Database>, Error> {
    match std::fs::remove_dir_all(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Directory(directory, error)),
    }
    Database::open(&directory, cx)
}

/// `open` in a directory of the test's own.
#[cfg(test)]
pub fn open_in(directory: &TemporaryDirectory, cx: &mut App) -> Result<Entity<Database>, Error> {
    Database::open(&directory.0, cx)
}

/// The only state shared between views: the `Store`, read on the main
/// thread, telling views what each command changed. It knows nothing about
/// résumés: the domain modules own their tables and write them through
/// commands, and each view runs its own queries on `connection`.
pub struct Database {
    store: Store,
    _changes: Task<()>,
    _quit: Subscription,
}

impl EventEmitter<Changed> for Database {}

impl Database {
    fn open(directory: &Path, cx: &mut App) -> Result<Entity<Self>, Error> {
        let (changes, changed) = async_mpsc::unbounded();
        let store = Store::open(directory, Some(changes))?;
        Ok(cx.new(|cx| Self::new(store, changed, cx)))
    }

    fn new(
        store: Store,
        mut changed: async_mpsc::UnboundedReceiver<Changed>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store,
            _changes: cx.spawn(async move |this, cx| {
                while let Some(event) = changed.next().await {
                    if this.update(cx, |_, cx| cx.emit(event)).is_err() {
                        break;
                    }
                }
            }),
            // Finishes the queued writes before the process exits.
            _quit: cx.on_app_quit(|this, _| {
                this.store.close();
                async {}
            }),
        }
    }

    /// For queries. Read-only: changes go through `write`.
    pub fn connection(&self) -> &Connection {
        self.store.connection()
    }

    /// For queries of this device's tables, like `device_settings`.
    pub fn device_connection(&self) -> &Connection {
        self.store.device_connection()
    }

    /// Where `open_example` opens the example's databases: a folder of their
    /// own inside this one's.
    pub fn example_directory(&self) -> PathBuf {
        self.store.directory().join(EXAMPLE_DIRECTORY)
    }

    pub fn device_id(&self) -> Uuid {
        self.store.device_id()
    }

    /// Queues `command` on the writer thread, after any queued before it,
    /// and resolves to what it returned once committed. Dropping the task
    /// only stops waiting: the command still runs, and views still hear of
    /// what it changed.
    pub fn write<R: Send + 'static>(
        &self,
        cx: &App,
        command: impl FnOnce(&mut Write) -> Result<R, Error> + Send + 'static,
    ) -> Task<Result<R, Error>> {
        let outcome = self.store.submit(move |writer| writer.execute(command));
        cx.background_spawn(async move { outcome.await.unwrap_or(Err(Error::WriterStopped)) })
    }

    /// Undoes the last command that changed anything, after those queued.
    /// Resolves to whether it undid one: not if another process wrote first,
    /// which clears the history.
    pub fn undo(&self, cx: &App) -> Task<Result<bool, Error>> {
        self.history(cx, Writer::undo)
    }

    /// Does again what the last undo undid. Resolves as `undo` does.
    pub fn redo(&self, cx: &App) -> Task<Result<bool, Error>> {
        self.history(cx, Writer::redo)
    }

    fn history(
        &self,
        cx: &App,
        step: fn(&mut Writer) -> Result<Replayed, Error>,
    ) -> Task<Result<bool, Error>> {
        let outcome = self.store.submit(step);
        cx.background_spawn(async move { outcome.await.unwrap_or(Err(Error::WriterStopped)) })
    }

    /// `write` for a command whose result nobody needs: views hear of its
    /// changes through `Changed`, and the writer logs a failure.
    pub fn queue(&self, command: impl FnOnce(&mut Write) -> Result<(), Error> + Send + 'static) {
        drop(self.store.submit(move |writer| writer.execute(command)));
    }

    /// Asks the writer whether another process, like a `kron` command,
    /// wrote since the last check. If so, views hear of it through `Changed`
    /// and undo starts over.
    pub fn check_for_other_writes(&self) {
        drop(
            self.store
                .submit(|writer| Ok(((), writer.check_for_other_writes()?))),
        );
    }

    /// Waits for the commands queued so far to commit. Their `Changed` events
    /// are sent by then, for the test to deliver.
    #[cfg(test)]
    pub fn flush(&self) {
        let flushed = self.store.run(|_| Ok(()));
        assert!(flushed.is_ok(), "the writer has stopped");
    }
}

/// What a committed command changed, so each view can tell whether it shows
/// any of it and query again.
#[derive(Clone, Debug)]
pub struct Changed {
    pub changes: Vec<Change>,
}

impl Changed {
    pub fn touches<T: Table>(&self, _table: T) -> bool {
        self.changes.iter().any(|change| change.table == T::NAME)
    }

    pub fn touches_row<T: Table>(&self, _table: T, key: impl Key<T::Key>) -> bool {
        // Fails only for a value no key column holds, so no row of it changed.
        write::row_key(&key.values()).is_ok_and(|key| {
            self.changes.iter().any(|change| {
                change.table == T::NAME && (change.key.is_empty() || *change.key == *key)
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub table: &'static str,
    /// The row's primary key values joined, as in `outbox.row_key`; empty
    /// for every row of the table.
    pub key: Box<[u8]>,
    /// `None`: the row was added, or removed from device.sqlite.
    pub field: Option<&'static str>,
}

#[derive(Debug)]
pub enum Error {
    NoDataDirectory,
    Directory(PathBuf, std::io::Error),
    File(PathBuf, std::io::Error),
    Sqlite(rusqlite::Error),
    /// A newer Kron migrated it further than this one knows; opening it
    /// anyway could write what that version doesn't expect.
    NewerSchema {
        database: &'static str,
        version: u32,
    },
    /// A command named a table or column that doesn't exist, gave the wrong
    /// key, or tried to write around `Write`. A bug, never the user's doing.
    Misuse(String),
    RowNotFound {
        table: &'static str,
    },
    /// The writer thread is gone, after the app started quitting or a
    /// command panicked.
    WriterStopped,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NoDataDirectory => write!(formatter, "this platform has no data directory"),
            Error::Directory(path, error) | Error::File(path, error) => {
                write!(formatter, "{}: {error}", path.display())
            }
            Error::Sqlite(error) => write!(formatter, "{error}"),
            Error::NewerSchema { database, version } => write!(
                formatter,
                "{database} is at schema version {version}, made by a newer Kron"
            ),
            Error::Misuse(message) => write!(formatter, "database misuse: {message}"),
            Error::RowNotFound { table } => write!(formatter, "no such row in {table}"),
            Error::WriterStopped => write!(formatter, "the database writer has stopped"),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Sqlite(error)
    }
}

/// `~/.local/share/kron` on Linux, `~/Library/Application Support/kron` on
/// macOS, `%APPDATA%\kron` on Windows; `kron-dev` in debug builds.
fn data_directory() -> Result<PathBuf, Error> {
    dirs::data_dir()
        .map(|directory| directory.join(DATA_DIRECTORY))
        .ok_or(Error::NoDataDirectory)
}

/// A directory of its own, removed when dropped.
#[cfg(test)]
pub struct TemporaryDirectory(PathBuf);

#[cfg(test)]
impl TemporaryDirectory {
    pub fn new() -> Self {
        Self(std::env::temp_dir().join(format!("kron-test-{}", Uuid::now_v7())))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("couldn't remove {}: {error}", self.0.display());
        }
    }
}

fn open_connection(path: &Path, flags: OpenFlags) -> Result<Connection, Error> {
    let connection = Connection::open_with_flags(path, flags)?;
    if !flags.contains(OpenFlags::SQLITE_OPEN_READ_ONLY) {
        // WAL lets the UI read while a write is in progress, and with it
        // NORMAL only risks the last commits on power loss, never corruption.
        let journal_mode = switch_to_wal(&connection)?;
        if journal_mode != "wal" {
            eprintln!(
                "{}: journal mode is {journal_mode}, not wal",
                path.display()
            );
        }
        connection.pragma_update(None, "synchronous", "normal")?;
    }
    Ok(connection)
}

/// Sets WAL mode and returns the mode the database is in. Switching a new
/// file needs a lock that SQLite fails at once rather than waiting for, so
/// when another process opens the directory at the same moment, it tries
/// again for up to the 5 s a busy write would wait.
fn switch_to_wal(connection: &Connection) -> Result<String, Error> {
    let mut attempts = 0;
    loop {
        match connection.pragma_update_and_check(None, "journal_mode", "wal", |row| row.get(0)) {
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::DatabaseBusy && attempts < 500 =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            result => return Ok(result?),
        }
    }
}

/// Applies the migrations the database hasn't had, each in its own
/// transaction with the version bump, so a crash leaves it at a version.
/// Each step takes the write lock before reading the version, so when two
/// processes open one directory together, the second sees what the first
/// applied rather than applying it again.
fn migrate(
    connection: &mut Connection,
    database: &'static str,
    migrations: &[&str],
) -> Result<(), Error> {
    loop {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version as usize > migrations.len() {
            return Err(Error::NewerSchema { database, version });
        }
        let Some(migration) = migrations.get(version as usize) else {
            break;
        };
        transaction.execute_batch(migration)?;
        transaction.pragma_update(None, "user_version", version + 1)?;
        transaction.commit()?;
    }
    // After migrating: a future migration that rebuilds a table needs them
    // off, and the pragma does nothing inside a transaction.
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

/// This install's ID, made on first open. `OR IGNORE`: another process
/// opening the directory at the same moment may have made it first.
fn device_id(device: &Connection) -> Result<Uuid, Error> {
    device.execute(
        "INSERT OR IGNORE INTO device (singleton, id, clock) VALUES (1, ?1, 0)",
        [Uuid::now_v7().as_bytes().as_slice()],
    )?;
    let bytes: [u8; 16] = device.query_row("SELECT id FROM device", [], |row| row.get(0))?;
    Ok(Uuid::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Barrier, mpsc};
    use std::time::Duration;

    use futures::executor::block_on;
    use gpui_kit::TestAppContext;

    use super::*;
    use schema::{
        DEVICE_MIGRATIONS, DeviceSettings, Documents, Facts, Jobs, KRON_MIGRATIONS,
        device_settings, documents, jobs,
    };
    use store::{Opened, WriterThread};

    fn add_note(write: &mut Write, id: Uuid) -> Result<(), Error> {
        let now = write.now();
        write.insert(Documents, id, &[documents::ADDED_AT.value(&now)])
    }

    fn add_job(write: &mut Write, id: Uuid) -> Result<(), Error> {
        write.insert(
            Jobs,
            id,
            &[
                jobs::TITLE.value(&"Staff engineer"),
                jobs::COMPANY.value(&"Acme"),
                jobs::CREATED_AT.value(&0),
                jobs::BOARD_SORT_KEY.value(&"a"),
            ],
        )
    }

    fn count(connection: &Connection, table: &str) -> rusqlite::Result<i64> {
        connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
    }

    // The directory `Store::open_data_directory` opens, for the app and a
    // command alike: a debug build must never touch the real one.
    #[cfg(debug_assertions)]
    #[test]
    fn the_data_directory_is_kron_dev_in_debug_builds() -> Result<(), Error> {
        let directory = data_directory()?;
        assert_eq!(
            directory.file_name(),
            Some(std::ffi::OsStr::new("kron-dev"))
        );
        assert_eq!(directory.parent(), dirs::data_dir().as_deref());
        Ok(())
    }

    #[test]
    fn migrates_to_the_latest_version_with_the_one_row_tables() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let opened = Opened::open(&directory.0)?;
        let version: u32 = opened
            .reader
            .pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version as usize, KRON_MIGRATIONS.len());
        let device = opened.writer.device();
        let version: u32 = device.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version as usize, DEVICE_MIGRATIONS.len());
        assert_eq!(count(&opened.reader, "settings")?, 1);
        assert_eq!(count(device, "device")?, 1);
        assert_eq!(count(device, "device_settings")?, 1);
        Ok(())
    }

    #[test]
    fn reopening_keeps_the_device_id() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let first = Opened::open(&directory.0)?.device_id;
        let second = Opened::open(&directory.0)?.device_id;
        assert_eq!(first, second);
        Ok(())
    }

    #[test]
    fn writes_use_wal_and_foreign_keys_and_the_reader_cannot_write() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let opened = Opened::open(&directory.0)?;
        let kron = opened.writer.kron();
        let journal_mode: String =
            kron.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        let foreign_keys: bool = kron.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        assert_eq!(journal_mode, "wal");
        assert!(foreign_keys);
        let written = opened.reader.execute("DELETE FROM settings", []);
        assert!(matches!(
            written,
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ReadOnly
        ));
        Ok(())
    }

    /// Kron has one migration until it ships; these stand in for the ones
    /// after it, which an older database runs from where it is.
    #[test]
    fn a_database_from_an_older_version_migrates_and_keeps_its_rows() -> Result<(), Error> {
        let migrations = [
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL)",
            "ALTER TABLE notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
        ];
        let mut connection = Connection::open_in_memory()?;
        migrate(&mut connection, "test", &migrations[..1])?;
        connection.execute("INSERT INTO notes (text) VALUES ('kept')", [])?;
        migrate(&mut connection, "test", &migrations)?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, 2);
        let note: (String, i64) =
            connection.query_row("SELECT text, pinned FROM notes", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        assert_eq!(note, ("kept".to_owned(), 0));
        Ok(())
    }

    #[test]
    fn an_install_on_orchid_by_default_moves_to_graphite() -> Result<(), Error> {
        // Migration 6 moved it.
        let before_graphite = 5;
        let palette = |chosen: Option<&str>| -> Result<String, Error> {
            let mut connection = Connection::open_in_memory()?;
            migrate(
                &mut connection,
                "kron.sqlite",
                &KRON_MIGRATIONS[..before_graphite],
            )?;
            if let Some(chosen) = chosen {
                connection.execute("UPDATE settings SET dark_palette = ?1", [chosen])?;
            }
            migrate(&mut connection, "kron.sqlite", KRON_MIGRATIONS)?;
            Ok(connection.query_row("SELECT dark_palette FROM settings", [], |row| row.get(0))?)
        };
        assert_eq!(palette(None)?, "graphite");
        assert_eq!(palette(Some("moss"))?, "moss", "a palette chosen stays");
        Ok(())
    }

    #[test]
    fn a_run_recorded_whole_keeps_its_calls_with_their_step_when_it_had_one() -> Result<(), Error> {
        // Migration 9 recorded calls apart.
        let before_calls = 8;
        let mut connection = Connection::open_in_memory()?;
        migrate(
            &mut connection,
            "kron.sqlite",
            &KRON_MIGRATIONS[..before_calls],
        )?;
        connection.execute_batch(
            "INSERT INTO documents (id, added_at) VALUES (x'd0', 0);
             INSERT INTO llm_runs (id, task, started_at, duration, outcome, provider, vendor,
                                   model, calls, input_tokens, cached_input_tokens,
                                   cache_written_tokens, output_tokens, reasoning_tokens, cost,
                                   unpriced_calls, document_id)
             VALUES (x'01', 'extract_facts', 0, 900, 'done', 'DeepSeek', 'deepseek',
                     'deepseek-flash', 1, 3000, 0, 0, 800, 0, 0.002, 0, x'd0'),
                    (x'02', 'extract_facts', 1, 700, 'done', 'DeepSeek', 'deepseek',
                     'deepseek-flash', 2, 5000, 0, 0, 900, 0, 0.003, 1, x'd0');",
        )?;
        migrate(&mut connection, "kron.sqlite", KRON_MIGRATIONS)?;
        let calls = connection
            .prepare(
                "SELECT run_id, step, duration, output_tokens, cost FROM llm_calls ORDER BY run_id",
            )?
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<f64>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            calls,
            vec![
                (
                    vec![1],
                    Some("extract_facts".to_owned()),
                    900,
                    Some(800),
                    Some(0.002)
                ),
                (vec![2], None, 700, Some(900), None),
            ],
            "two calls together can't be split, and a lower bound isn't a cost"
        );
        Ok(())
    }

    #[test]
    fn refuses_a_newer_schema() -> Result<(), Error> {
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "user_version", 99)?;
        let result = migrate(&mut connection, "kron.sqlite", KRON_MIGRATIONS);
        assert!(matches!(
            result,
            Err(Error::NewerSchema { version: 99, .. })
        ));
        Ok(())
    }

    #[test]
    fn the_reader_sees_a_command_once_it_resolves_and_views_hear_of_it() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let opened = Opened::open(&directory.0)?;
        let (changes, mut changed) = async_mpsc::unbounded();
        let writer = WriterThread::spawn(opened.writer, Some(changes));
        let id = Uuid::now_v7();
        block_on(writer.submit(move |writer| writer.execute(|write| add_note(write, id))))
            .unwrap_or(Err(Error::WriterStopped))?;
        assert_eq!(count(&opened.reader, "documents")?, 1);
        let event = block_on(changed.next());
        assert!(event.is_some_and(|event| event.touches_row(Documents, id)));
        Ok(())
    }

    #[test]
    fn a_write_from_another_database_on_the_directory_is_heard() {
        let mut app = TestAppContext::single();
        let app = &mut app;
        let directory = TemporaryDirectory::new();
        let (app_database, other) =
            app.update(|cx| (open_in(&directory, cx), open_in(&directory, cx)));
        let (Ok(app_database), Ok(other)) = (app_database, other) else {
            panic!("couldn't open the databases");
        };
        let heard = Rc::new(RefCell::new(Vec::new()));
        let _subscription = app.update(|cx| {
            let heard = heard.clone();
            cx.subscribe(&app_database, move |_, changed: &Changed, _| {
                heard.borrow_mut().push(changed.clone())
            })
        });
        let check = |app: &mut TestAppContext| {
            app_database.read_with(app, |database, _| {
                database.check_for_other_writes();
                database.flush();
            });
            app.run_until_parked();
        };

        let own = Uuid::now_v7();
        app_database.read_with(app, |database, _| {
            database.queue(move |write| add_note(write, own))
        });
        check(app);
        assert_eq!(
            heard.borrow().len(),
            1,
            "the app's own write, and nothing from the check"
        );
        assert!(!heard.borrow()[0].touches(Jobs));

        let job = Uuid::now_v7();
        other.read_with(app, |database, _| {
            database.queue(move |write| add_job(write, job));
            database.flush();
        });
        check(app);
        assert_eq!(heard.borrow().len(), 2);
        assert!(heard.borrow()[1].touches(Jobs));
        assert!(heard.borrow()[1].touches_row(Jobs, job));
        assert!(heard.borrow()[1].touches(DeviceSettings));

        // device.sqlite has a data_version of its own.
        other.read_with(app, |database, _| {
            database.queue(|write| write.set(device_settings::SIDEBAR_COLLAPSED, 1, &true));
            database.flush();
        });
        check(app);
        assert_eq!(heard.borrow().len(), 3, "a write to device.sqlite only");
        assert!(heard.borrow()[2].touches(DeviceSettings));
    }

    #[test]
    fn undo_and_redo_leave_a_row_another_store_changed_since() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let app = Store::open(&directory.0, None)?;
        let other = Store::open(&directory.0, None)?;
        let job = Uuid::now_v7();
        let set_title = |store: &Store, title: &'static str| {
            store.run(move |write| write.set(jobs::TITLE, job, &title))
        };
        let replay = |step: fn(&mut Writer) -> Result<Replayed, Error>| {
            block_on(app.submit(step)).unwrap_or(Err(Error::WriterStopped))
        };
        let title = || -> Result<String, Error> {
            Ok(app.connection().query_row(
                "SELECT title FROM jobs WHERE id = ?1",
                [job],
                |row| row.get(0),
            )?)
        };
        app.run(move |write| add_job(write, job))?;

        set_title(&app, "Mine")?;
        set_title(&other, "Theirs")?;
        // No check ran in between: the undo itself notices.
        assert!(!replay(Writer::undo)?);
        assert_eq!(title()?, "Theirs");

        set_title(&app, "Mine again")?;
        assert!(replay(Writer::undo)?);
        set_title(&other, "Theirs again")?;
        assert!(!replay(Writer::redo)?);
        assert_eq!(title()?, "Theirs again");
        Ok(())
    }

    // rusqlite gives every connection a 5 s busy timeout, which is what lets
    // a store wait out another connection's lock.
    #[test]
    fn a_store_waits_out_another_connections_write_lock() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let holder = Opened::open(&directory.0)?;
        let store = Store::open(&directory.0, None)?;
        let (locked, is_locked) = mpsc::channel();
        let holding = std::thread::spawn(move || -> Result<(), Error> {
            let kron = holder.writer.kron();
            kron.execute_batch("BEGIN IMMEDIATE")?;
            if locked.send(()).is_err() {
                return Err(Error::WriterStopped);
            }
            std::thread::sleep(Duration::from_millis(200));
            kron.execute_batch("COMMIT")?;
            Ok(())
        });
        is_locked.recv().map_err(|_| Error::WriterStopped)?;
        let id = Uuid::now_v7();
        store.run(move |write| add_note(write, id))?;
        holding.join().map_err(|_| Error::WriterStopped)??;
        assert_eq!(count(store.connection(), "documents")?, 1);
        Ok(())
    }

    #[test]
    fn two_stores_on_one_directory_both_write_and_see_each_others_rows() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let store_a = Store::open(&directory.0, None)?;
        let store_b = Store::open(&directory.0, None)?;
        let start = Arc::new(Barrier::new(2));
        let writing = [store_a, store_b].map(|store| {
            let start = start.clone();
            std::thread::spawn(move || -> Result<Store, Error> {
                start.wait();
                for _ in 0..50 {
                    let id = Uuid::now_v7();
                    store.run(move |write| add_note(write, id))?;
                }
                Ok(store)
            })
        });
        let mut stores = Vec::new();
        for handle in writing {
            stores.push(handle.join().map_err(|_| Error::WriterStopped)??);
        }
        for store in &stores {
            assert_eq!(count(store.connection(), "documents")?, 100);
        }
        Ok(())
    }

    #[test]
    fn two_stores_opening_a_new_directory_together_both_migrate_it() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let start = Arc::new(Barrier::new(2));
        let opening: Vec<_> = (0..2)
            .map(|_| {
                let path = directory.0.clone();
                let start = start.clone();
                std::thread::spawn(move || -> Result<Store, Error> {
                    start.wait();
                    Store::open(&path, None)
                })
            })
            .collect();
        let mut device_ids = Vec::new();
        for handle in opening {
            let store = handle.join().map_err(|_| Error::WriterStopped)??;
            let id = Uuid::now_v7();
            store.run(move |write| add_note(write, id))?;
            device_ids.push(store.device_id());
            let version: u32 =
                store
                    .connection()
                    .pragma_query_value(None, "user_version", |row| row.get(0))?;
            assert_eq!(version as usize, KRON_MIGRATIONS.len());
            let device = store.device_connection();
            let version: u32 = device.pragma_query_value(None, "user_version", |row| row.get(0))?;
            assert_eq!(version as usize, DEVICE_MIGRATIONS.len());
            assert_eq!(count(store.connection(), "settings")?, 1);
            assert_eq!(count(device, "device")?, 1);
            assert_eq!(count(device, "device_settings")?, 1);
        }
        assert_eq!(device_ids[0], device_ids[1]);
        Ok(())
    }

    #[test]
    fn commands_run_in_order_and_closing_finishes_the_queue() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let opened = Opened::open(&directory.0)?;
        let (changes, _changed) = async_mpsc::unbounded();
        let mut writer = WriterThread::spawn(opened.writer, Some(changes));
        let ids: Vec<Uuid> = (0..50).map(|_| Uuid::now_v7()).collect();
        // Nobody waits for these: dropping the receiver doesn't cancel them.
        for &id in &ids {
            drop(writer.submit(move |writer| writer.execute(|write| add_note(write, id))));
        }
        writer.close();
        let written: Vec<[u8; 16]> = opened
            .reader
            .prepare("SELECT id FROM documents ORDER BY rowid")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let expected: Vec<[u8; 16]> = ids.iter().map(|id| *id.as_bytes()).collect();
        assert_eq!(written, expected);
        Ok(())
    }

    #[test]
    fn a_closed_writer_reports_it() -> Result<(), Error> {
        let directory = TemporaryDirectory::new();
        let opened = Opened::open(&directory.0)?;
        let (changes, _changed) = async_mpsc::unbounded();
        let mut writer = WriterThread::spawn(opened.writer, Some(changes));
        writer.close();
        let outcome = block_on(writer.submit(|writer| writer.execute(|_| Ok(()))));
        assert!(outcome.is_err());
        Ok(())
    }

    #[test]
    fn changed_tells_tables_and_rows_apart() {
        let id = Uuid::now_v7();
        let changed = Changed {
            changes: vec![Change {
                table: "facts",
                key: id.as_bytes().as_slice().into(),
                field: Some("text"),
            }],
        };
        assert!(changed.touches(Facts));
        assert!(!changed.touches(Jobs));
        assert!(changed.touches_row(Facts, id));
        assert!(!changed.touches_row(Facts, Uuid::now_v7()));
        assert!(!changed.touches_row(Jobs, id));
    }
}
