//! Trainings asked for in a chat: the user's approval of them, and the notes that tell the chat
//! what became of them (runpod/tell.rs, turns/notes.rs).

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::Value;

use super::rentals::insert_rental;
use super::trainings::{ON_POD, STOPPED};
use super::{Error, NewRental, Result, Store};

/// Why a training ended that the user didn't approve.
pub const NOT_APPROVED: &str = "You didn't approve it.";
const CHAT_GONE: &str = "Its chat was deleted before it was approved.";

/// One call of `train_loras`.
#[derive(Clone, Debug)]
pub struct Ask {
    pub id: String,
    pub conversation: String,
    /// the reply that made the call, and its step there
    pub message: String,
    pub step: u32,
    /// what the reply was written with
    pub settings: Value,
}

/// What the user's approval is of.
pub enum Approve {
    /// a pod to rent
    Rent(NewRental),
    /// the pod there is, with a higher cap when one is given
    Join { cap_usd: Option<u32> },
}

/// Something the user did about the trainings a reply asked for, for the model to be told.
#[derive(Clone, Debug)]
pub struct AskNews {
    pub message: String,
    pub at: i64,
    pub said: String,
}

/// A note on its way to a chat.
#[derive(Clone, Debug)]
pub struct TrainingNote {
    pub key: String,
    pub ask: Ask,
    pub note: Value,
}

const COLUMNS: &str = "a.id, a.conversation, a.message, a.step, a.settings";

pub(super) fn insert_ask(db: &Connection, ask: &Ask, now: i64) -> Result<()> {
    db.execute(
        "INSERT INTO training_asks (id, conversation, message, step, settings, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            ask.id,
            ask.conversation,
            ask.message,
            ask.step,
            ask.settings.to_string(),
            now
        ],
    )?;
    Ok(())
}

impl Store {
    /// The user approves an ask: its trainings wait for the pod from now on.
    pub fn approve_ask(&self, id: &str, approve: &Approve, now: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        waits(&tx, id)?;
        match approve {
            Approve::Rent(new) => {
                insert_rental(&tx, new, now)?;
            }
            Approve::Join { cap_usd } => {
                let open: Option<String> = tx
                    .query_row("SELECT id FROM rentals WHERE closed IS NULL", [], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let open = open.ok_or_else(|| {
                    Error::Conflict("The pod is over. Approve another for these.".to_owned())
                })?;
                if let Some(cap) = cap_usd {
                    tx.execute(
                        "UPDATE rentals SET cap_usd = ?2 WHERE id = ?1 AND cap_usd < ?2",
                        params![open, cap],
                    )?;
                }
            }
        }
        tx.execute(
            "UPDATE trainings SET state = 'waiting' WHERE ask = ?1 AND state = 'asked'",
            [id],
        )?;
        settle(&tx, id, true, now)?;
        tx.commit()?;
        Ok(())
    }

    /// The user doesn't approve an ask: what of it has no pod is over.
    pub fn reject_ask(&self, id: &str, now: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        waits(&tx, id)?;
        tx.execute(
            "UPDATE trainings SET state = 'stopped', why = ?2, ended = ?3
             WHERE ask = ?1 AND state IN ('asked', 'waiting')",
            params![id, NOT_APPROVED, now],
        )?;
        settle(&tx, id, false, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Lets a rental cost more, while it is open.
    pub fn raise_cap(&self, rental: &str, cap_usd: u32) -> Result<()> {
        let raised = self.connect()?.execute(
            "UPDATE rentals SET cap_usd = ?2 WHERE id = ?1 AND closed IS NULL AND cap_usd < ?2",
            params![rental, cap_usd],
        )?;
        if raised == 0 {
            return Err(Error::Conflict(
                "Only a pod that isn't over can cost more, and more than it may now.".to_owned(),
            ));
        }
        Ok(())
    }

    /// Ends the trainings that still wait for an approval in a chat that is gone.
    pub fn end_orphan_asks(&self, now: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET state = 'stopped', why = ?1, ended = ?2
             WHERE state = 'asked' AND ask IN (SELECT id FROM training_asks
                 WHERE conversation NOT IN (SELECT id FROM conversations))",
            params![CHAT_GONE, now],
        )?;
        Ok(())
    }

    /// What the user did about these asks: approved them or not, and stopped trainings of theirs.
    pub fn ask_news(&self, asks: &[String]) -> Result<Vec<AskNews>> {
        let db = self.connect()?;
        let mut news = Vec::new();
        for id in asks {
            let ask: Option<(String, Option<i64>, Option<bool>)> = db
                .query_row(
                    "SELECT message, settled, approved FROM training_asks WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((message, settled, approved)) = ask else {
                continue;
            };
            let mut stmt = db.prepare(
                "SELECT name, ended, why FROM trainings WHERE ask = ?1 ORDER BY created, rowid",
            )?;
            let trainings: Vec<(String, Option<i64>, Option<String>)> = stmt
                .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let of = |why: Option<&str>| -> String {
                let named = trainings
                    .iter()
                    .filter(|(_, _, ended_as)| why.is_none() || ended_as.as_deref() == why)
                    .map(|(name, _, _)| name.as_str());
                named.collect::<Vec<_>>().join(", ")
            };
            if let (Some(at), Some(approved)) = (settled, approved) {
                let said = if approved {
                    format!("the user approved training {}", of(None))
                } else {
                    let names = of(Some(NOT_APPROVED));
                    format!("the user didn't approve training {names}: it won't be trained")
                };
                news.push(AskNews {
                    message: message.clone(),
                    at,
                    said,
                });
            }
            for (name, ended, why) in &trainings {
                if let Some(at) = ended
                    && why.as_deref() == Some(STOPPED)
                {
                    news.push(AskNews {
                        message: message.clone(),
                        at: *at,
                        said: format!("the training {name} was stopped"),
                    });
                }
            }
        }
        Ok(news)
    }

    pub fn ask(&self, id: &str) -> Result<Option<Ask>> {
        Ok(self
            .connect()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM training_asks a WHERE id = ?1"),
                [id],
                ask_row,
            )
            .optional()?)
    }

    /// The latest ask of each chat with something for the pod that is rented, waiting or on it.
    pub fn asks_for_the_pod(&self) -> Result<Vec<Ask>> {
        self.asks_where(&format!("t.state = 'waiting' OR t.state IN {ON_POD}"), None)
    }

    /// The latest ask of each chat with something a rental that closed was for.
    pub fn asks_of_rental(&self, rental: &str) -> Result<Vec<Ask>> {
        let of = "t.pod IN (SELECT name FROM pods WHERE rental_id = ?1)
             OR t.state = 'waiting'
                AND t.created <= (SELECT closed FROM rentals WHERE id = ?1)";
        self.asks_where(of, Some(rental))
    }

    fn asks_where(&self, training: &str, with: Option<&str>) -> Result<Vec<Ask>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM training_asks a
             WHERE EXISTS (SELECT 1 FROM trainings t WHERE t.ask = a.id AND ({training}))
             ORDER BY a.created DESC, a.rowid DESC"
        ))?;
        let asks: Vec<Ask> = stmt
            .query_map(rusqlite::params_from_iter(with), ask_row)?
            .collect::<rusqlite::Result<_>>()?;
        let mut latest: Vec<Ask> = Vec::new();
        for ask in asks {
            if !latest.iter().any(|a| a.conversation == ask.conversation) {
                latest.push(ask);
            }
        }
        Ok(latest)
    }

    /// Keeps a note for the chat of an ask, unless one of its `key` was kept before. Whether it
    /// was.
    pub fn add_training_note(&self, key: &str, ask: &str, note: &Value, now: i64) -> Result<bool> {
        let added = self.connect()?.execute(
            "INSERT OR IGNORE INTO training_notes (key, ask, note, created)
             VALUES (?1, ?2, ?3, ?4)",
            params![key, ask, note.to_string(), now],
        )?;
        Ok(added == 1)
    }

    /// The chat was told another way: no note of this `key` is to come, and one that waits, as
    /// the watcher looked meanwhile, is withdrawn.
    pub fn told_without_note(&self, key: &str, ask: &str, now: i64) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO training_notes (key, ask, created, posted) VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT (key) DO UPDATE SET posted = excluded.posted WHERE posted IS NULL",
            params![key, ask, now],
        )?;
        Ok(())
    }

    /// Whether a note is still to be put in its chat: not once the chat was told another way.
    pub fn training_note_waits(&self, key: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS (SELECT 1 FROM training_notes WHERE key = ?1 AND posted IS NULL)",
            [key],
            |row| row.get(0),
        )?)
    }

    /// The notes not in their chats yet, the oldest first.
    pub fn training_notes_waiting(&self) -> Result<Vec<TrainingNote>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS}, n.key, n.note FROM training_notes n
             JOIN training_asks a ON a.id = n.ask
             WHERE n.posted IS NULL ORDER BY n.created, n.rowid"
        ))?;
        let notes = stmt.query_map([], |row| {
            Ok(TrainingNote {
                ask: ask_row(row)?,
                key: row.get(5)?,
                note: json_column(row, 6)?,
            })
        })?;
        Ok(notes.collect::<rusqlite::Result<_>>()?)
    }

    pub fn training_note_posted(&self, key: &str, now: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE training_notes SET posted = ?2 WHERE key = ?1",
            params![key, now],
        )?;
        Ok(())
    }
}

/// An ask has something that still waits, for an approval or a pod: else there is nothing to
/// approve.
fn waits(db: &Connection, ask: &str) -> Result<()> {
    let waits: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM trainings
             WHERE ask = ?1 AND state IN ('asked', 'waiting'))",
        [ask],
        |row| row.get(0),
    )?;
    if waits {
        Ok(())
    } else {
        Err(Error::Conflict("None of these waits any more.".to_owned()))
    }
}

/// The first word counts: a second pod approved for the same ask is no news.
fn settle(db: &Connection, ask: &str, approved: bool, now: i64) -> Result<()> {
    db.execute(
        "UPDATE training_asks SET settled = ?2, approved = ?3 WHERE id = ?1 AND settled IS NULL",
        params![ask, now, approved],
    )?;
    Ok(())
}

fn ask_row(row: &Row<'_>) -> rusqlite::Result<Ask> {
    Ok(Ask {
        id: row.get(0)?,
        conversation: row.get(1)?,
        message: row.get(2)?,
        step: row.get(3)?,
        settings: json_column(row, 4)?,
    })
}

fn json_column(row: &Row<'_>, at: usize) -> rusqlite::Result<Value> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A store with an ask, `ask`, that notes can be about.
    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let ask = Ask {
            id: "ask".to_owned(),
            conversation: "chat".to_owned(),
            message: "reply".to_owned(),
            step: 0,
            settings: json!({}),
        };
        insert_ask(&store.connect().unwrap(), &ask, 0).unwrap();
        (dir, store)
    }

    fn waiting(store: &Store) -> Vec<String> {
        let notes = store.training_notes_waiting().unwrap();
        notes.into_iter().map(|note| note.key).collect()
    }

    #[test]
    fn a_note_that_waits_is_withdrawn_when_the_chat_is_told_another_way() {
        let (_dir, store) = store();
        let note = json!({"text": "The pod is up"});
        for key in ["up", "over"] {
            assert!(store.add_training_note(key, "ask", &note, 1).unwrap());
        }
        assert!(store.training_note_waits("up").unwrap());
        store.told_without_note("up", "ask", 2).unwrap();
        assert_eq!(waiting(&store), ["over"]);
        assert!(!store.training_note_waits("up").unwrap());
        assert!(store.training_note_waits("over").unwrap());
    }

    #[test]
    fn no_note_comes_of_what_the_chat_was_told_another_way() {
        let (_dir, store) = store();
        store.told_without_note("up", "ask", 1).unwrap();
        let note = json!({"text": "The pod is up"});
        assert!(!store.add_training_note("up", "ask", &note, 2).unwrap());
        assert!(waiting(&store).is_empty());
        assert!(!store.training_note_waits("up").unwrap());
    }
}
