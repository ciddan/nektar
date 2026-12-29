//! Writes to the database take their turn. SQLite lets one connection write at a time and has the
//! others ask again until it is done, with a longer pause each time and in no order: of several
//! writers that keep on, one may find the database taken at every try, and give up. So the store's
//! writers wait in line here first, and only another program's can make one wait in SQLite. (That
//! wait was up to a second for six writers of a hundred rows each, and is 14 ms in line.)
//!
//! The types keep it so. What reads the database takes [`Reads`], which can't write; a helper that
//! writes takes [`Writing`], which only one whose turn it is has. `rusqlite`'s own connection,
//! which could do either, isn't given out.

use std::ops::Deref;
use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;

use parking_lot::{FairMutex, FairMutexGuard};
use rusqlite::{
    Connection, Error, Params, Result, Row, Statement, Transaction, TransactionBehavior,
};

use super::Store;

/// The line of a store's writers: who came first writes first.
pub(super) type Line = Arc<FairMutex<()>>;

/// The database to read. A statement that would write is an error when it is prepared.
pub(super) struct Reads(Connection);

impl Reads {
    pub(super) fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        let statement = self.0.prepare(sql)?;
        if statement.readonly() {
            Ok(statement)
        } else {
            Err(Error::InvalidQuery)
        }
    }

    pub(super) fn query_row<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> Result<T>,
    ) -> Result<T> {
        self.prepare(sql)?.query_row(params, read)
    }

    /// The version of the schema the database has.
    pub(super) fn schema_version(&self) -> Result<i64> {
        self.query_row("PRAGMA user_version", [], |row| row.get(0))
    }
}

/// The turn of a writer that writes nothing: the others wait until it is dropped.
pub struct WritesHeld<'a> {
    _turn: FairMutexGuard<'a, ()>,
}

impl Store {
    /// For tests, by way of [`Running::hold_writes`](crate::Running::hold_writes).
    pub(crate) fn hold_writes(&self) -> WritesHeld<'_> {
        WritesHeld {
            _turn: self.line.lock(),
        }
    }
}

/// A connection to the store's database. What it writes takes its turn: one statement
/// ([`Db::execute`]), or several ([`Db::write`]).
pub(super) struct Db {
    reads: Reads,
    line: Line,
}

impl Db {
    pub(super) fn new(connection: Connection, line: Line) -> Self {
        Self {
            reads: Reads(connection),
            line,
        }
    }

    /// Runs one statement that writes, in its turn.
    pub(super) fn execute(&self, sql: &str, params: impl Params) -> Result<usize> {
        let _turn = self.line.lock();
        self.reads.0.execute(sql, params)
    }

    /// Begins to write: what is written until [`Writing::commit`] is there as a whole, or, when
    /// this is dropped before that, not at all. No one else writes meanwhile, so what is read in it
    /// stays as it is.
    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "a connection has one transaction at a time"
    )]
    pub(super) fn write(&mut self) -> Result<Writing<'_>> {
        let turn = self.line.lock();
        let immediate = TransactionBehavior::Immediate;
        Ok(Writing {
            transaction: Transaction::new_unchecked(&self.reads.0, immediate)?,
            reads: &self.reads,
            _turn: turn,
        })
    }

    /// Begins to read several things as they are at one moment, whatever is written meanwhile.
    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "a connection has one transaction at a time"
    )]
    pub(super) fn snapshot(&mut self) -> Result<Snapshot<'_>> {
        Ok(Snapshot {
            _transaction: Transaction::new_unchecked(&self.reads.0, TransactionBehavior::Deferred)?,
            reads: &self.reads,
        })
    }

    /// Has SQLite write to a log beside the database, so that who reads needn't wait for who
    /// writes. The database remembers it.
    pub(super) fn write_to_a_log(&self) -> Result<()> {
        let _turn = self.line.lock();
        self.reads.0.pragma_update(None, "journal_mode", "WAL")
    }

    /// How long a write waits in SQLite for another program's.
    #[cfg(test)]
    pub(super) fn busy_timeout(&self, time: Duration) -> Result<()> {
        self.reads.0.busy_timeout(time)
    }
}

impl Deref for Db {
    type Target = Reads;

    fn deref(&self) -> &Reads {
        &self.reads
    }
}

/// The database as it was when first read in this.
pub(super) struct Snapshot<'a> {
    _transaction: Transaction<'a>,
    reads: &'a Reads,
}

impl Deref for Snapshot<'_> {
    type Target = Reads;

    fn deref(&self) -> &Reads {
        self.reads
    }
}

/// A transaction that writes, which has its turn until it ends.
pub(super) struct Writing<'a> {
    // (dropped first: the turn is over once the transaction is)
    transaction: Transaction<'a>,
    reads: &'a Reads,
    _turn: FairMutexGuard<'a, ()>,
}

impl Writing<'_> {
    pub(super) fn execute(&self, sql: &str, params: impl Params) -> Result<usize> {
        self.transaction.execute(sql, params)
    }

    pub(super) fn execute_batch(&self, sql: &str) -> Result<()> {
        self.transaction.execute_batch(sql)
    }

    /// As [`Reads::prepare`], for a statement that may write.
    pub(super) fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        self.transaction.prepare(sql)
    }

    /// As [`Reads::query_row`], for a statement that may write.
    pub(super) fn query_row<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> Result<T>,
    ) -> Result<T> {
        self.transaction.query_row(sql, params, read)
    }

    pub(super) fn last_insert_rowid(&self) -> i64 {
        self.transaction.last_insert_rowid()
    }

    pub(super) fn set_schema_version(&self, version: i64) -> Result<()> {
        self.transaction
            .pragma_update(None, "user_version", version)
    }

    pub(super) fn commit(self) -> Result<()> {
        let Writing {
            transaction, _turn, ..
        } = self;
        transaction.commit()
    }
}

impl Deref for Writing<'_> {
    type Target = Reads;

    fn deref(&self) -> &Reads {
        self.reads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no wait in SQLite, a writer that finds another one writing fails at once.
    #[test]
    fn writers_wait_for_each_other_and_not_in_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let write = |writer: usize| {
            for _ in 0..40 {
                let mut db = store.connect().unwrap();
                db.busy_timeout(Duration::ZERO).unwrap();
                let add = "INSERT INTO settings (key, value) VALUES (?1, '1')
                           ON CONFLICT(key) DO UPDATE SET value = value + 1";
                if writer.is_multiple_of(2) {
                    db.execute(add, ["count"]).unwrap();
                } else {
                    let tx = db.write().unwrap();
                    tx.execute(add, ["count"]).unwrap();
                    tx.commit().unwrap();
                }
            }
        };
        std::thread::scope(|scope| {
            for writer in 0..6 {
                scope.spawn(move || write(writer));
            }
        });
        let count: String = store
            .connect()
            .unwrap()
            .query_row("SELECT value FROM settings WHERE key = 'count'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, "240");
    }

    #[test]
    fn what_only_reads_can_t_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let db = store.connect().unwrap();
        let write = "DELETE FROM settings RETURNING value";
        assert!(db.prepare(write).is_err());
        assert!(db.query_row(write, [], |_| Ok(())).is_err());
        assert!(db.prepare("SELECT value FROM settings").is_ok());
    }
}
