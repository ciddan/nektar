//! The LoRAs to train, a queue of Nektar's own: any pod there is takes the oldest that waits. One
//! whose pod goes before it is done waits again, for the next.
//!
//! As with the pods (rentals.rs), each change is one conditional write, so that what the watcher
//! saw a moment ago can't undo what the user has asked for since.

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;

use super::training_asks::insert_ask;
use super::training_files::Files;
use super::{Ask, Error, NOT_APPROVED, Result, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum TrainingState {
    /// for the user to approve it
    Asked,
    /// for a pod
    Waiting,
    /// its set is on its way to one
    Sending,
    /// on the pod, for its turn
    Queued,
    Training,
    Done,
    Failed,
    Stopped,
}

impl TrainingState {
    const ALL: [(Self, &'static str); 8] = [
        (Self::Asked, "asked"),
        (Self::Waiting, "waiting"),
        (Self::Sending, "sending"),
        (Self::Queued, "queued"),
        (Self::Training, "training"),
        (Self::Done, "done"),
        (Self::Failed, "failed"),
        (Self::Stopped, "stopped"),
    ];

    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(state, _)| *state == self)
            .map_or("failed", |(_, name)| name)
    }

    /// It has a pod, and isn't over.
    pub fn is_on_pod(self) -> bool {
        matches!(self, Self::Sending | Self::Queued | Self::Training)
    }
}

/// The states of [`TrainingState::is_on_pod`].
pub(super) const ON_POD: &str = "('sending', 'queued', 'training')";

/// A training to be, checked.
pub struct NewTraining {
    /// where its set is kept
    pub id: String,
    /// as asked for: a number is added when another has it
    pub name: String,
    pub config: Value,
    pub model: Option<String>,
    pub pictures: u32,
    pub excluded: u32,
    pub steps: u32,
    /// what training goes on from is to be fetched too
    pub keep_optimizer: bool,
}

#[derive(Clone, Debug)]
pub struct Training {
    pub id: String,
    pub name: String,
    pub state: TrainingState,
    pub model: Option<String>,
    pub pictures: u32,
    pub excluded: u32,
    pub steps: u32,
    pub step: u32,
    pub info: String,
    /// AI Toolkit's id for it
    pub job: Option<String>,
    pub created: i64,
    pub started: Option<i64>,
    /// when it last got anywhere
    pub changed: Option<i64>,
    pub ended: Option<i64>,
    /// the user wants it stopped
    pub stop: bool,
    pub why: Option<String>,
    /// the call it was asked for with, in a chat
    pub ask: Option<String>,
    /// which time it is trained, from 1
    pub run: u32,
    pub files: Files,
    pub keep_optimizer: bool,
    /// the checkpoints that are here, of any run
    pub loras: u32,
    /// the sample pictures
    pub samples: u32,
    /// what all that is here takes
    pub bytes: u64,
}

impl Training {
    /// It is over, and its pod still has some of what it made.
    pub fn is_coming(&self) -> bool {
        self.ended.is_some() && self.job.is_some() && self.files == Files::Some
    }
}

/// How long trainings have taken on a GPU, by the latest of them.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub struct TrainingPace {
    /// RunPod's id for it
    pub gpu: String,
    /// from asking for a pod to its first training, in ms
    pub start_ms: Option<f64>,
    /// a step, its samples and checkpoints counted in, in ms
    pub step_ms: Option<f64>,
}

const COLUMNS: &str = "id, name, state, model, pictures, excluded, steps, step, info, job,
     created, started, changed, ended, stop, why, ask, run, files, keep_optimizer,
     (SELECT COUNT(*) FROM training_files f
      WHERE f.training = trainings.id AND f.deleted IS NULL AND f.kind = 'lora'),
     (SELECT COUNT(*) FROM training_files f
      WHERE f.training = trainings.id AND f.deleted IS NULL AND f.kind = 'sample'),
     (SELECT COALESCE(SUM(f.size), 0) FROM training_files f
      WHERE f.training = trainings.id AND f.deleted IS NULL)";
/// How long the note that a training is done waits for its files, in ms.
const NOTE_WAITS: i64 = 5 * 60_000;

/// How long the note of a checkpoint waits for sample pictures that don't come.
const SAMPLES_WAIT: i64 = 2 * 60_000;

/// The key of the note of a checkpoint.
pub fn checkpoint_key(training: &Training, step: u32) -> String {
    format!("step:{}:{}:{step}", training.id, training.run)
}

impl Store {
    /// Puts trainings at the end of the queue, all or none, and answers their names. `ask`: the
    /// call in a chat they were asked for with. `state`: waiting, or asked when the user has yet
    /// to approve them.
    pub fn add_trainings(
        &self,
        new: &[NewTraining],
        ask: Option<&Ask>,
        state: TrainingState,
        now: i64,
    ) -> Result<Vec<String>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(ask) = ask {
            insert_ask(&tx, ask, now)?;
        }
        let mut names = Vec::with_capacity(new.len());
        for training in new {
            let name = free_name(&tx, &training.name)?;
            tx.execute(
                "INSERT INTO trainings
                     (id, name, config, model, pictures, excluded, steps, created,
                      state, ask, keep_optimizer)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    training.id,
                    name,
                    training.config.to_string(),
                    training.model,
                    training.pictures,
                    training.excluded,
                    training.steps,
                    now,
                    state.name(),
                    ask.map(|ask| ask.id.as_str()),
                    training.keep_optimizer
                ],
            )?;
            names.push(name);
        }
        tx.commit()?;
        Ok(names)
    }

    /// The latest `most` trainings, and every other with a file here, the newest first.
    pub fn trainings(&self, most: u32) -> Result<Vec<Training>> {
        self.trainings_where(
            "rowid IN (SELECT rowid FROM trainings ORDER BY created DESC, rowid DESC LIMIT ?1)
                 OR id IN (SELECT training FROM training_files WHERE deleted IS NULL)
             ORDER BY created DESC, rowid DESC",
            [most],
        )
    }

    /// Every training a pod was given and still has, over or not, the oldest first.
    pub fn trainings_on(&self, pod: &str) -> Result<Vec<Training>> {
        self.trainings_where("pod = ?1 ORDER BY created, rowid", [pod])
    }

    /// The trainings that wait for a pod, the oldest first, `most` of them.
    pub fn trainings_waiting(&self, most: u32) -> Result<Vec<Training>> {
        self.trainings_where("state = 'waiting' ORDER BY created, rowid LIMIT ?1", [most])
    }

    /// The trainings for the pod there is: waiting for it, or on it.
    pub fn trainings_live(&self) -> Result<Vec<Training>> {
        self.trainings_where(&format!("state = 'waiting' OR state IN {ON_POD}"), [])
    }

    /// Every training there ever was.
    pub fn all_trainings(&self) -> Result<Vec<Training>> {
        self.trainings_where("1", [])
    }

    /// The trainings asked for with one call.
    pub fn trainings_asked(&self, ask: &str) -> Result<Vec<Training>> {
        self.trainings_where("ask = ?1 ORDER BY created, rowid", [ask])
    }

    /// The trainings a chat asked for that are over by themselves, and that it has no note of. One
    /// that is done has its files first, unless that takes long.
    pub fn trainings_to_tell(&self, now: i64) -> Result<Vec<Training>> {
        self.trainings_where(
            &format!(
                "ask IS NOT NULL AND state IN ('done', 'failed', 'stopped')
                 AND COALESCE(why, '') NOT IN (?1, '{STOPPED}')
                 AND (state <> 'done' OR files <> '' OR ended <= ?2)
                 AND NOT EXISTS (SELECT 1 FROM training_notes WHERE key = 'over:' || trainings.id)
                 AND ask IN (SELECT id FROM training_asks
                     WHERE conversation IN (SELECT id FROM conversations))
                 ORDER BY ended, rowid"
            ),
            params![NOT_APPROVED, now - NOTE_WAITS],
        )
    }

    /// The latest checkpoint of each training that goes on and that a chat asked for, where the chat
    /// has no note of it: with its samples, unless those take longer than usual to come. The last
    /// one isn't among them, as the training is done then.
    pub fn checkpoints_to_tell(&self, now: i64) -> Result<Vec<(Training, u32)>> {
        let on = self.trainings_where(
            "ask IS NOT NULL AND state = 'training' AND NOT stop
             AND ask IN (SELECT id FROM training_asks
                 WHERE conversation IN (SELECT id FROM conversations))
             ORDER BY created, rowid",
            [],
        )?;
        let db = self.connect()?;
        let mut latest = db.prepare(
            "SELECT step, fetched FROM training_files
             WHERE training = ?1 AND run = ?2 AND kind = 'lora' AND deleted IS NULL
             ORDER BY step DESC LIMIT 1",
        )?;
        let mut told = db.prepare("SELECT 1 FROM training_notes WHERE key = ?1")?;
        let mut sampled = db.prepare(
            "SELECT COUNT(*) FROM training_files
             WHERE training = ?1 AND run = ?2 AND step = ?3 AND kind = 'sample'",
        )?;
        let mut to_tell = Vec::new();
        for training in on {
            let found = latest.query_row(params![training.id, training.run], |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?))
            });
            let Some((step, fetched)) = found.optional()? else {
                continue;
            };
            if step >= training.steps || told.exists([checkpoint_key(&training, step)])? {
                continue;
            }
            let config = self.training_config(&training.id)?;
            let prompts = crate::training::files::prompts(&config).len();
            let samples: i64 =
                sampled.query_row(params![training.id, training.run, step], |row| row.get(0))?;
            if usize::try_from(samples).is_ok_and(|n| n >= prompts) || fetched <= now - SAMPLES_WAIT
            {
                to_tell.push((training, step));
            }
        }
        Ok(to_tell)
    }

    /// The end of a failed training's log.
    pub fn training_log(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .connect()?
            .query_row("SELECT log FROM trainings WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .flatten())
    }

    /// How long trainings have taken on each GPU there were some on, by the latest twenty.
    pub fn training_paces(&self) -> Result<Vec<TrainingPace>> {
        let db = self.connect()?;
        let mut paces: Vec<TrainingPace> = db
            .prepare(
                "SELECT p.gpu, AVG(t.first - p.created) FROM pods p JOIN
                     (SELECT pod, MIN(started) AS first FROM trainings
                      WHERE pod IS NOT NULL AND started IS NOT NULL
                      GROUP BY pod ORDER BY first DESC LIMIT 20) t ON t.pod = p.name
                 GROUP BY p.gpu",
            )?
            .query_map([], |row| {
                Ok(TrainingPace {
                    gpu: row.get(0)?,
                    start_ms: row.get(1)?,
                    step_ms: None,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let steps: Vec<(String, f64)> = db
            .prepare(
                "SELECT p.gpu, CAST(SUM(t.ended - t.started) AS REAL) / SUM(t.steps) FROM pods p
                 JOIN (SELECT pod, started, ended, steps FROM trainings
                       WHERE state = 'done' AND started IS NOT NULL AND steps > 0
                       ORDER BY ended DESC LIMIT 20) t ON t.pod = p.name
                 GROUP BY p.gpu",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for pace in &mut paces {
            let of = steps.iter().find(|(gpu, _)| *gpu == pace.gpu);
            pace.step_ms = of.map(|(_, ms)| *ms);
        }
        Ok(paces)
    }

    fn trainings_where(&self, which: &str, with: impl rusqlite::Params) -> Result<Vec<Training>> {
        Ok(self
            .connect()?
            .prepare(&format!("SELECT {COLUMNS} FROM trainings WHERE {which}"))?
            .query_map(with, training_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn training_config(&self, id: &str) -> Result<Value> {
        let config: Option<String> = self
            .connect()?
            .query_row("SELECT config FROM trainings WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        let config = config.ok_or(Error::Missing("There is no such training."))?;
        Ok(serde_json::from_str(&config)?)
    }

    /// Gives a training that waits to a pod.
    pub fn give_training(&self, id: &str, pod: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET state = 'sending', pod = ?2 WHERE id = ?1 AND state = 'waiting'",
            params![id, pod],
        )?;
        Ok(())
    }

    /// The pod has it, as `job`, in its queue.
    pub fn training_queued(&self, id: &str, job: &str, now: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET state = 'queued', job = ?2, changed = ?3
             WHERE id = ?1 AND state = 'sending'",
            params![id, job, now],
        )?;
        Ok(())
    }

    /// The pod doesn't have it after all: it is to be sent again.
    pub fn training_lost(&self, id: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET state = 'sending', job = NULL, run = run + (step > 0)
             WHERE id = ?1 AND state IN ('queued', 'training')",
            [id],
        )?;
        Ok(())
    }

    /// How far a training is, as the pod says.
    pub fn training_seen(&self, id: &str, step: u32, info: &str, now: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET state = 'training', step = ?2, info = ?3, changed = ?4,
                 started = COALESCE(started, ?4)
             WHERE id = ?1 AND (state = 'queued'
                 OR state = 'training' AND (step <> ?2 OR info <> ?3))",
            params![id, step, info, now],
        )?;
        Ok(())
    }

    /// It is over: `state` is done, failed or stopped.
    pub fn end_training(
        &self,
        id: &str,
        state: TrainingState,
        why: Option<&str>,
        log: Option<&str>,
        now: i64,
    ) -> Result<()> {
        self.connect()?.execute(
            &format!(
                "UPDATE trainings SET state = ?2, why = ?3, log = ?4, ended = ?5,
                     step = CASE ?2 WHEN 'done' THEN steps ELSE step END
                 WHERE id = ?1 AND state IN {ON_POD}"
            ),
            params![id, state.name(), why, log, now],
        )?;
        Ok(())
    }

    /// The user wants it stopped: at once when it waits, else by the watcher, on the pod.
    pub fn stop_training(&self, id: &str, now: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let there: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM trainings WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if !there {
            return Err(Error::Missing("There is no such training."));
        }
        tx.execute(
            &format!("UPDATE trainings SET stop = 1 WHERE id = ?1 AND state IN {ON_POD}"),
            [id],
        )?;
        tx.execute(
            "UPDATE trainings SET state = 'stopped', why = ?2, ended = ?3
             WHERE id = ?1 AND state IN ('asked', 'waiting')",
            params![id, STOPPED, now],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// Why a training ended that the user stopped.
pub const STOPPED: &str = "You stopped it.";

/// What a pod that is gone had yet to train waits again, from the start; or is over, when it was
/// to be stopped. What was fetched of a training stays beside what it makes the next time.
pub(super) fn back_in_the_queue(db: &Connection, pod: &str, now: i64) -> Result<()> {
    db.execute(
        &format!(
            "UPDATE trainings SET state = 'stopped', why = ?2, ended = ?3
             WHERE pod = ?1 AND stop = 1 AND state IN {ON_POD}"
        ),
        params![pod, STOPPED, now],
    )?;
    db.execute(
        &format!(
            "UPDATE trainings SET state = 'waiting', pod = NULL, job = NULL, step = 0, info = '',
                 started = NULL, changed = NULL, files = '',
                 run = run + (step > 0 OR EXISTS (SELECT 1 FROM training_files f
                     WHERE f.training = trainings.id AND f.run = trainings.run))
             WHERE pod = ?1 AND state IN {ON_POD}"
        ),
        [pod],
    )?;
    Ok(())
}

/// `name`, or it with the first number after it that no training has: `mira_2`.
fn free_name(db: &Connection, name: &str) -> Result<String> {
    let mut taken = db.prepare("SELECT EXISTS (SELECT 1 FROM trainings WHERE name = ?1)")?;
    let mut free = name.to_owned();
    let mut n = 1;
    while taken.query_row([&free], |row| row.get(0))? {
        n += 1;
        free = format!("{name}_{n}");
    }
    Ok(free)
}

fn training_row(row: &Row<'_>) -> rusqlite::Result<Training> {
    let state: String = row.get(2)?;
    let files: String = row.get(18)?;
    Ok(Training {
        id: row.get(0)?,
        name: row.get(1)?,
        state: TrainingState::ALL
            .into_iter()
            .find(|(_, name)| *name == state)
            .map_or(TrainingState::Failed, |(state, _)| state),
        model: row.get(3)?,
        pictures: row.get(4)?,
        excluded: row.get(5)?,
        steps: row.get(6)?,
        step: row.get(7)?,
        info: row.get(8)?,
        job: row.get(9)?,
        created: row.get(10)?,
        started: row.get(11)?,
        changed: row.get(12)?,
        ended: row.get(13)?,
        stop: row.get(14)?,
        why: row.get(15)?,
        ask: row.get(16)?,
        run: row.get(17)?,
        files: Files::named(&files),
        keep_optimizer: row.get(19)?,
        loras: row.get(20)?,
        samples: row.get(21)?,
        bytes: row.get::<_, i64>(22)?.cast_unsigned(),
    })
}
