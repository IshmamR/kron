use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use futures::channel::{mpsc as async_mpsc, oneshot};
use rusqlite::{Connection, OpenFlags};
use uuid::Uuid;

use super::schema::{DEVICE_MIGRATIONS, KRON_MIGRATIONS};
use super::{
    Change, Changed, DEVICE_DB, Error, FILES_DIRECTORY, KRON_DB, Write, Writer, data_directory,
    device_id, migrate, open_connection, write,
};

/// The databases in one data directory, with no GPUI: the app's `Database`
/// wraps one, and anything else that opens the same directory, like a
/// command, can use one of its own.
pub struct Store {
    /// Read-only: queries take well under a ms.
    reader: Connection,
    /// device.sqlite, read-only too.
    device_reader: Connection,
    device_id: Uuid,
    /// Where both databases and the files are.
    directory: PathBuf,
    writer: WriterThread,
}

impl Store {
    /// Opens the databases in `directory`, migrating them, and starts the
    /// writer thread. What each command changed goes to `changes`, if given.
    pub fn open(
        directory: &Path,
        changes: Option<async_mpsc::UnboundedSender<Changed>>,
    ) -> Result<Self, Error> {
        let opened = Opened::open(directory)?;
        Ok(Self {
            reader: opened.reader,
            device_reader: opened.device_reader,
            device_id: opened.device_id,
            directory: opened.directory,
            writer: WriterThread::spawn(opened.writer, changes),
        })
    }

    /// `open` in the user's data directory, the one the app opens: so a
    /// command needs no copy of where that is.
    pub fn open_data_directory(
        changes: Option<async_mpsc::UnboundedSender<Changed>>,
    ) -> Result<Self, Error> {
        Self::open(&data_directory()?, changes)
    }

    /// For queries. Read-only: changes go through the writer.
    pub fn connection(&self) -> &Connection {
        &self.reader
    }

    /// For queries of this device's tables, like `device_settings`.
    pub fn device_connection(&self) -> &Connection {
        &self.device_reader
    }

    pub fn device_id(&self) -> Uuid {
        self.device_id
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Runs `command` on the writer thread, after any queued before it, and
    /// waits on this thread for what it returned once committed.
    #[cfg_attr(not(test), allow(dead_code))] // For a command line, next.
    pub fn run<R: Send + 'static>(
        &self,
        command: impl FnOnce(&mut Write) -> Result<R, Error> + Send + 'static,
    ) -> Result<R, Error> {
        let outcome = self.submit(move |writer| writer.execute(command));
        futures::executor::block_on(outcome).unwrap_or(Err(Error::WriterStopped))
    }

    /// Runs `task` with the writer: a command, or an undo. Resolves to its
    /// outcome, or is cancelled if the writer stopped before running it.
    pub fn submit<R: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Writer) -> Result<(R, Vec<Change>), Error> + Send + 'static,
    ) -> oneshot::Receiver<Result<R, Error>> {
        self.writer.submit(task)
    }

    /// Lets the queued commands finish, then stops the writer thread.
    pub fn close(&mut self) {
        self.writer.close();
    }
}

/// Both databases opened and migrated, before the writer thread starts.
pub(super) struct Opened {
    pub(super) reader: Connection,
    pub(super) device_reader: Connection,
    pub(super) writer: Writer,
    pub(super) device_id: Uuid,
    pub(super) directory: PathBuf,
}

impl Opened {
    pub(super) fn open(directory: &Path) -> Result<Self, Error> {
        std::fs::create_dir_all(directory)
            .map_err(|error| Error::Directory(directory.to_path_buf(), error))?;
        let kron_path = directory.join(KRON_DB);
        let device_path = directory.join(DEVICE_DB);
        let mut kron = open_connection(&kron_path, OpenFlags::default())?;
        let mut device = open_connection(&device_path, OpenFlags::default())?;
        migrate(&mut kron, KRON_DB, KRON_MIGRATIONS)?;
        migrate(&mut device, DEVICE_DB, DEVICE_MIGRATIONS)?;
        let device_id = device_id(&device)?;
        // Opened after migrating, so the files and their WALs exist, which a
        // read-only connection can't create.
        let read_only = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let reader = open_connection(&kron_path, read_only)?;
        reader.set_prepared_statement_cache_capacity(write::STATEMENT_CACHE);
        Ok(Self {
            reader,
            device_reader: open_connection(&device_path, read_only)?,
            writer: Writer::new(kron, device, Some(directory.join(FILES_DIRECTORY)))?,
            device_id,
            directory: directory.to_path_buf(),
        })
    }
}

type Command = Box<dyn FnOnce(&mut Writer) + Send>;

/// Runs commands one at a time, in the order queued, on a thread of its own,
/// so a write never holds up a frame.
pub(super) struct WriterThread {
    /// `None` once closed.
    queue: Option<mpsc::Sender<Command>>,
    thread: Option<JoinHandle<()>>,
    /// Where what each command changed goes; `None` when nobody listens.
    changes: Option<async_mpsc::UnboundedSender<Changed>>,
}

impl WriterThread {
    pub(super) fn spawn(
        mut writer: Writer,
        changes: Option<async_mpsc::UnboundedSender<Changed>>,
    ) -> Self {
        let (queue, commands) = mpsc::channel::<Command>();
        let thread = std::thread::Builder::new()
            .name("database writer".into())
            .spawn(move || {
                for command in commands {
                    command(&mut writer);
                }
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                eprintln!("couldn't start the database writer: {error}");
                None
            }
        };
        Self {
            queue: thread.is_some().then_some(queue),
            thread,
            changes,
        }
    }

    /// Runs `task` with the writer: a command, or an undo. Resolves to its
    /// outcome, or is cancelled if the writer stopped before running it.
    pub(super) fn submit<R: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Writer) -> Result<(R, Vec<Change>), Error> + Send + 'static,
    ) -> oneshot::Receiver<Result<R, Error>> {
        let (outcome, receiver) = oneshot::channel();
        let changes = self.changes.clone();
        let queued: Command = Box::new(move |writer| {
            let result = task(writer).map(|(value, changed)| {
                // Fails only once the listener is gone, with nobody left to tell.
                if !changed.is_empty()
                    && let Some(changes) = &changes
                    && changes
                        .unbounded_send(Changed { changes: changed })
                        .is_err()
                {
                    eprintln!("database changes after the database closed");
                }
                value
            });
            // Nobody waits when the caller dropped its task. Its changes went
            // out above, to the listener if there is one, so only a failure
            // needs logging.
            if let Err(Err(error)) = outcome.send(result) {
                eprintln!("a command nobody waited for failed: {error}");
            }
        });
        if let Some(queue) = &self.queue
            && queue.send(queued).is_err()
        {
            eprintln!("the database writer has stopped");
        }
        receiver
    }

    /// Lets the queued commands finish, then stops the thread.
    pub(super) fn close(&mut self) {
        self.queue.take();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            eprintln!("the database writer panicked");
        }
    }
}

impl Drop for WriterThread {
    fn drop(&mut self) {
        self.close();
    }
}
