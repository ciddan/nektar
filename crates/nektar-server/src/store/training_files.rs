//! What the trainings made, once it is here: a row for each file fetched whole from a pod
//! (runpod/fetch.rs), and which trainings have all of theirs. The files themselves are in the data
//! folder, `trainings/<id>/run-<run>/`.

use std::collections::HashSet;

use rusqlite::params;
use serde::Serialize;

use super::trainings::ON_POD;
use super::writing::Writing;
use super::{Error, Result, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "TrainingFileKind", rename_all = "lowercase")]
pub enum FileKind {
    /// a checkpoint of the LoRA
    Lora,
    /// a picture made with one, or before the training
    Sample,
    /// what training goes on from, for who wants to
    Optimizer,
}

impl FileKind {
    fn name(self) -> &'static str {
        match self {
            Self::Lora => "lora",
            Self::Sample => "sample",
            Self::Optimizer => "optimizer",
        }
    }
}

/// A file a training made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct TrainingFile {
    /// which time it was trained: more than the first when its pod ended before it was done
    pub run: u32,
    pub name: String,
    pub kind: FileKind,
    /// the step it is of; 0: from before the training
    pub step: u32,
    pub size: u64,
    /// where it was put among ComfyUI's LoRAs
    pub comfy: Option<String>,
}

/// Which of a training's files are here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// the pod may have some that aren't
    Some,
    /// all there are to have
    All,
    /// the pod went with some of them
    Lost,
}

impl Files {
    pub(super) fn named(name: &str) -> Self {
        match name {
            "home" => Self::All,
            "lost" => Self::Lost,
            _ => Self::Some,
        }
    }
}

impl Store {
    /// The files of a training that are here, the first run's first, by step.
    pub fn training_files(&self, training: &str) -> Result<Vec<TrainingFile>> {
        Ok(self
            .connect()?
            .prepare(
                "SELECT run, name, kind, step, size, comfy FROM training_files
                 WHERE training = ?1 AND deleted IS NULL ORDER BY run, step, kind, name",
            )?
            .query_map([training], |row| {
                let kind: String = row.get(2)?;
                Ok(TrainingFile {
                    run: row.get(0)?,
                    name: row.get(1)?,
                    kind: match kind.as_str() {
                        "lora" => FileKind::Lora,
                        "optimizer" => FileKind::Optimizer,
                        _ => FileKind::Sample,
                    },
                    step: row.get(3)?,
                    size: row.get::<_, i64>(4)?.cast_unsigned(),
                    comfy: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The names of a run's files that were fetched, those deleted since among them.
    pub fn training_files_had(&self, training: &str, run: u32) -> Result<HashSet<String>> {
        Ok(self
            .connect()?
            .prepare("SELECT name FROM training_files WHERE training = ?1 AND run = ?2")?
            .query_map(params![training, run], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// A file is here, whole.
    pub fn add_training_file(&self, training: &str, file: &TrainingFile, now: i64) -> Result<()> {
        self.connect()?.execute(
            "INSERT OR IGNORE INTO training_files
                 (training, run, name, kind, step, size, fetched)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                training,
                file.run,
                file.name,
                file.kind.name(),
                file.step,
                file.size.cast_signed(),
                now
            ],
        )?;
        Ok(())
    }

    /// A checkpoint was put into ComfyUI, at `path`.
    pub fn training_file_in_comfy(
        &self,
        training: &str,
        run: u32,
        name: &str,
        path: &str,
    ) -> Result<()> {
        self.connect()?.execute(
            "UPDATE training_files SET comfy = ?4 WHERE training = ?1 AND run = ?2 AND name = ?3",
            params![training, run, name, path],
        )?;
        Ok(())
    }

    /// The user deleted a file: it isn't fetched again.
    pub fn training_file_deleted(
        &self,
        training: &str,
        run: u32,
        name: &str,
        now: i64,
    ) -> Result<()> {
        let deleted = self.connect()?.execute(
            "UPDATE training_files SET deleted = ?4
             WHERE training = ?1 AND run = ?2 AND name = ?3 AND deleted IS NULL",
            params![training, run, name, now],
        )?;
        if deleted == 0 {
            return Err(Error::Missing("There is no such file."));
        }
        Ok(())
    }

    /// All a training made is here.
    pub fn training_home(&self, training: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET files = 'home' WHERE id = ?1 AND files = ''",
            [training],
        )?;
        Ok(())
    }

    /// All that the trainings on a pod made is here, of those it cuts off too.
    pub fn pod_emptied(&self, pod: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE trainings SET files = 'home' WHERE pod = ?1 AND job IS NOT NULL AND files = ''",
            [pod],
        )?;
        Ok(())
    }
}

/// What a pod that is gone hadn't given is lost. One that never got to a step had nothing.
pub(super) fn lose_files(db: &Writing<'_>, pod: &str) -> Result<()> {
    db.execute(
        &format!(
            "UPDATE trainings SET files = CASE WHEN step > 0 THEN 'lost' ELSE 'home' END
             WHERE pod = ?1 AND job IS NOT NULL AND files = '' AND state NOT IN {ON_POD}"
        ),
        [pod],
    )?;
    Ok(())
}
