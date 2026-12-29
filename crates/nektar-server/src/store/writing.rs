//! Writes to the database take their turn. SQLite lets one connection write at a time and has the
//! others ask again until it is done, with a longer pause each time and in no order: of several
//! writers that keep on, one may find the database taken at every try, and give up. So the store's
//! writers wait in line here first, and only another program's can make one wait in SQLite. (That
//! wait was up to a second for six writers of a hundred rows each, and is 14 ms in line.)

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use parking_lot::{FairMutex, FairMutexGuard};
use rusqlite::{Connection, Params, Transaction, TransactionBehavior};

/// The line of a store's writers: who came first writes first.
pub(super) type Line = Arc<FairMutex<()>>;

/// A connection to the store's database. What it writes takes its turn: one statement
/// ([`Db::execute`]), or several ([`Db::write`]).
pub(super) struct Db {
    connection: Connection,
    line: Line,
}

impl Db {
    pub(super) fn new(connection: Connection, line: Line) -> Self {
        Self { connection, line }
    }

    /// Runs one statement that writes, in its turn.
    pub(super) fn execute(&self, sql: &str, params: impl Params) -> rusqlite::Result<usize> {
        let _turn = self.line.lock();
        self.connection.execute(sql, params)
    }

    /// Begins to write: what is written until [`Writing::commit`] is there as a whole, or, when
    /// this is dropped before that, not at all. No one else writes meanwhile, so what is read in it
    /// stays as it is.
    pub(super) fn write(&mut self) -> rusqlite::Result<Writing<'_>> {
        let turn = self.line.lock();
        let immediate = TransactionBehavior::Immediate;
        Ok(Writing {
            transaction: self.connection.transaction_with_behavior(immediate)?,
            _turn: turn,
        })
    }
}

impl Deref for Db {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

impl DerefMut for Db {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }
}

/// A transaction that writes, which has its turn until it ends.
pub(super) struct Writing<'a> {
    // (dropped first: the turn is over once the transaction is)
    transaction: Transaction<'a>,
    _turn: FairMutexGuard<'a, ()>,
}

impl Writing<'_> {
    pub(super) fn commit(self) -> rusqlite::Result<()> {
        let Writing { transaction, _turn } = self;
        transaction.commit()
    }
}

impl<'a> Deref for Writing<'a> {
    type Target = Transaction<'a>;

    fn deref(&self) -> &Transaction<'a> {
        &self.transaction
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::Store;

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
}
