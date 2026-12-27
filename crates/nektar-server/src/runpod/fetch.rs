//! What a pod's trainings make, brought here: each checkpoint and sample as soon as it is whole
//! there, and the optimizer at the end, for a training that keeps it.
//!
//! A checkpoint comes in ranges, into a file that is only given its name when it is whole, so a
//! server that stops goes on where it was. AI Toolkit writes it under its own name from the start:
//! while a training runs, a file is taken only once the training is past the step it is of, as
//! AI Toolkit saves within the step; and only when it is as long as its own header says.
//!
//! A look at a pod fetches for [`FETCH_FOR`] at most, as the watcher has the pod's cap, and what
//! the user wants of it, to see to as well.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;

use super::client::Failed;
use super::toolkit::{Job, Made, Toolkit, is_last, is_running};
use crate::App;
use crate::store::{Error, FileKind, Files, Pod, Training, TrainingFile, TrainingState};
use crate::training;

/// How long one look at a pod may fetch.
const FETCH_FOR: Duration = Duration::from_secs(20);
/// How much is asked for at once: less than a slow line takes RunPod's proxy's 100 seconds for.
const RANGE: u64 = 16 << 20;
/// What the disk must have left besides a file fetched to it.
const ROOM: u64 = 1 << 30;
/// How long after a training is over a file of it may still be on its way to being whole.
const WRITTEN_WITHIN: i64 = 2 * 60_000;
/// The longest header a checkpoint may have.
const MAX_HEADER: u64 = 8 << 20;

/// A file on its way here.
#[derive(Clone, Debug)]
pub struct Fetching {
    /// the training it is of
    pub training: String,
    pub done: u64,
    pub total: u64,
}

/// What a look at the files came to.
#[derive(Default)]
pub struct Fetched {
    /// there is more to fetch
    pub left: bool,
    /// only the time was up: the next look goes on at once
    pub go_on: bool,
    /// what stands in the way
    pub trouble: Option<String>,
}

pub struct Fetcher<'a> {
    pub app: &'a Arc<App>,
    pub toolkit: &'a Toolkit,
    pub pod: &'a Pod,
    pub now: i64,
    /// the pod is to end once all is here: nothing is tidied up on it, and what it cuts off is
    /// fetched as far as it is
    pub ending: bool,
}

/// What came of a file.
enum Taken {
    Whole,
    /// it isn't whole there
    Unfinished,
    TimeUp,
    Trouble(String),
}

/// Why a file wasn't taken now.
enum Hitch {
    Pod(Failed),
    /// this machine's disk
    Disk(std::io::Error),
}

impl From<Failed> for Hitch {
    fn from(failed: Failed) -> Self {
        Self::Pod(failed)
    }
}

impl From<std::io::Error> for Hitch {
    fn from(error: std::io::Error) -> Self {
        Self::Disk(error)
    }
}

impl Fetcher<'_> {
    /// Fetches what there is and isn't here. `jobs`: as AI Toolkit just had them.
    pub async fn fetch(&self, jobs: &[Job]) -> Result<Fetched, Error> {
        let pod = self.pod.name.clone();
        let given = self.app.store.run(move |store| store.trainings_on(&pod));
        let given = given.await?;
        let until = Instant::now() + FETCH_FOR;
        let mut fetched = Fetched::default();
        for training in given.iter().filter(|t| t.files == Files::Some) {
            if training.job.is_none() {
                continue;
            }
            let one = self.fetch_from(training, jobs, until).await?;
            fetched.left |= one.left;
            fetched.go_on |= one.go_on;
            fetched.trouble = one.trouble.or(fetched.trouble);
            if fetched.go_on {
                break;
            }
        }
        self.app.pods.fetching(None);
        Ok(fetched)
    }

    async fn fetch_from(
        &self,
        training: &Training,
        jobs: &[Job],
        until: Instant,
    ) -> Result<Fetched, Error> {
        let over = !training.state.is_on_pod();
        let in_the_way = |failed: Failed| Fetched {
            left: true,
            trouble: Some(format!(
                "What {} made can't be fetched yet: {}",
                training.name, failed.why
            )),
            ..Fetched::default()
        };
        let there = jobs
            .iter()
            .find(|job| Some(&job.id) == training.job.as_ref() || job.name == training.name);
        let job = match there {
            Some(job) => job.clone(),
            // the pod was stopped since, and AI Toolkit has forgotten it, but its files are there
            None if over || self.ending => match self.make_again(training).await? {
                Ok(job) => job,
                Err(failed) => return Ok(in_the_way(failed)),
            },
            None => return Ok(Fetched::default()),
        };
        let made_again = Some(&job.id) != training.job.as_ref();
        let all = match self.toolkit.made(&job.id).await {
            Ok(all) => all,
            Err(failed) => return Ok(in_the_way(failed)),
        };
        let runs = is_running(&job.status);
        let (id, run) = (training.id.clone(), training.run);
        let mut had = self
            .app
            .store
            .run(move |store| store.training_files_had(&id, run))
            .await?;
        let mut fetched = Fetched::default();
        for made in &all {
            if had.contains(&made.name) {
                continue;
            }
            if made.kind == FileKind::Optimizer && (runs || !training.keep_optimizer) {
                continue;
            }
            // it may be on its way to being whole
            if runs && made.step.is_none_or(|step| job.step <= step) {
                fetched.left |= made.kind == FileKind::Lora;
                continue;
            }
            match self.take(training, made, until).await? {
                Taken::Whole => {
                    had.insert(made.name.clone());
                }
                Taken::Unfinished => {
                    // only one that was cut off while it was written stays so
                    let lately = |ended| self.now - ended < WRITTEN_WITHIN;
                    fetched.left |= !made_again && training.ended.is_some_and(lately);
                }
                Taken::TimeUp => {
                    fetched.left = true;
                    fetched.go_on = true;
                    return Ok(fetched);
                }
                Taken::Trouble(why) => {
                    fetched.left = true;
                    let why = format!("{} can't be fetched yet: {why}", made.name);
                    fetched.trouble = Some(why);
                }
            }
        }
        if over && runs {
            fetched.left = true;
        }
        let has_last = had.iter().any(|name| is_last(name));
        if made_again && !over && has_last {
            // it was done before the pod stopped, and no one was there to see it
            self.is_done(training).await?;
        }
        if training.state == TrainingState::Done && !has_last && !fetched.left {
            fetched.left = true;
            let why = format!("AI Toolkit doesn't find the LoRA {} yet.", training.name);
            fetched.trouble = Some(why);
        }
        if over && !fetched.left && !self.ending {
            self.tidy_up(training, &job, &mut fetched).await?;
        }
        Ok(fetched)
    }

    async fn is_done(&self, training: &Training) -> Result<(), Error> {
        let (id, now) = (training.id.clone(), self.now);
        self.app
            .store
            .run(move |store| store.end_training(&id, TrainingState::Done, None, None, now))
            .await
    }

    /// Has AI Toolkit know a training again, without starting it: it finds what is in the folder
    /// of its name.
    async fn make_again(&self, training: &Training) -> Result<Result<Job, Failed>, Error> {
        let id = training.id.clone();
        let config = self.app.store.run(move |store| store.training_config(&id));
        let config = config.await?;
        let make = async || {
            let datasets = self.toolkit.set_up().await?;
            let config = training::for_pod(config, &training.name, &datasets);
            self.toolkit.make(&training.name, &config).await
        };
        Ok(make().await)
    }

    /// All of a training is here: it goes from the pod, whose volume disk is small, with its set.
    async fn tidy_up(
        &self,
        training: &Training,
        job: &Job,
        fetched: &mut Fetched,
    ) -> Result<(), Error> {
        let delete = async || {
            self.toolkit.delete(&job.id).await?;
            self.toolkit.delete_dataset(&training.name).await
        };
        if let Err(failed) = delete().await {
            // it is here all the same, and is tried again
            fetched.trouble = Some(format!(
                "{} can't be deleted from the pod yet: {}",
                training.name, failed.why
            ));
            return Ok(());
        }
        let id = training.id.clone();
        self.app
            .store
            .run(move |store| store.training_home(&id))
            .await
    }

    /// Fetches one file, or goes on with it.
    async fn take(&self, training: &Training, made: &Made, until: Instant) -> Result<Taken, Error> {
        let folder = training::run_folder(&self.app.config.data_dir, &training.id, training.run);
        let size = match self.bring(training, made, &folder, until).await {
            Ok(Ok(size)) => size,
            Ok(Err(taken)) => return Ok(taken),
            // AI Toolkit deletes its older checkpoints as it goes
            Err(Hitch::Pod(failed)) => return Ok(Taken::Trouble(failed.why)),
            Err(Hitch::Disk(error)) => return Ok(Taken::Trouble(error.to_string())),
        };
        let file = TrainingFile {
            run: training.run,
            name: made.name.clone(),
            kind: made.kind,
            // the last ones have no number
            step: made.step.unwrap_or(training.steps),
            size,
            comfy: None,
        };
        let (id, now) = (training.id.clone(), self.now);
        self.app
            .store
            .run(move |store| store.add_training_file(&id, &file, now))
            .await?;
        Ok(Taken::Whole)
    }

    /// Puts a file in `folder` under its own name, once it is whole, and answers its size.
    async fn bring(
        &self,
        training: &Training,
        made: &Made,
        folder: &Path,
        until: Instant,
    ) -> Result<Result<u64, Taken>, Hitch> {
        tokio::fs::create_dir_all(folder).await?;
        let Some(size) = made.size else {
            let bytes = self.toolkit.file(&made.path).await?;
            if bytes.is_empty() {
                return Ok(Err(Taken::Unfinished));
            }
            let part = part_path(folder, &made.name, 0);
            let mut file = tokio::fs::File::create(&part).await?;
            file.write_all(&bytes).await?;
            file.sync_all().await?;
            tokio::fs::rename(&part, folder.join(&made.name)).await?;
            return Ok(Ok(bytes.len() as u64));
        };
        let part = part_path(folder, &made.name, size);
        let mut file = tokio::fs::File::options()
            .create(true)
            .append(true)
            .open(&part)
            .await?;
        let mut done = file.metadata().await?.len();
        if done > size {
            file.set_len(0).await?;
            done = 0;
        }
        let room = crate::library::free_space(folder);
        if room.is_some_and(|room| room < size - done + ROOM) {
            let why = "this computer's disk has no room for it.".to_owned();
            return Ok(Err(Taken::Trouble(why)));
        }
        let began_at = done;
        loop {
            if made.kind == FileKind::Lora && done > 0 && !as_long_as_it_says(&part, size).await? {
                drop(file);
                tokio::fs::remove_file(&part).await?;
                return Ok(Err(Taken::Unfinished));
            }
            self.app.pods.fetching(Some(Fetching {
                training: training.name.clone(),
                done,
                total: size,
            }));
            if done == size {
                break;
            }
            if done > began_at && Instant::now() >= until {
                return Ok(Err(Taken::TimeUp));
            }
            let to = size.min(done + RANGE);
            let bytes = self.toolkit.part(&made.path, done, to).await?;
            file.write_all(&bytes).await?;
            file.flush().await?;
            done = to;
        }
        file.sync_all().await?;
        tokio::fs::rename(&part, folder.join(&made.name)).await?;
        Ok(Ok(size))
    }
}

/// Where a file is until it is whole. Its size is in the name, as what there is of a file since
/// written anew is of no use.
fn part_path(folder: &Path, name: &str, size: u64) -> PathBuf {
    folder.join(format!(".{name}.{size}.part"))
}

async fn as_long_as_it_says(part: &Path, size: u64) -> std::io::Result<bool> {
    let part = part.to_owned();
    let read = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(part)?;
        said_size(&mut file).map(|said| said == Some(size))
    });
    read.await?
}

/// How long a safetensors file is, by its own header: eight bytes with the header's length, the
/// header, and the tensors, each of which it gives a place. None when it isn't one.
fn said_size(file: &mut impl Read) -> std::io::Result<Option<u64>> {
    let mut start = Vec::new();
    file.take(8).read_to_end(&mut start)?;
    let Ok(length) = <[u8; 8]>::try_from(start) else {
        return Ok(None);
    };
    let length = u64::from_le_bytes(length);
    if length > MAX_HEADER {
        return Ok(None);
    }
    let mut header = Vec::new();
    file.take(length).read_to_end(&mut header)?;
    let Ok(header) = serde_json::from_slice::<serde_json::Map<_, serde_json::Value>>(&header)
    else {
        return Ok(None);
    };
    let ends = header
        .values()
        .filter_map(|tensor| tensor["data_offsets"][1].as_u64());
    Ok(ends.max().and_then(|end| end.checked_add(8 + length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(header: &str) -> Vec<u8> {
        let mut file = (header.len() as u64).to_le_bytes().to_vec();
        file.extend(header.as_bytes());
        file
    }

    #[test]
    fn a_checkpoint_says_how_long_it_is() {
        let header = r#"{"__metadata__": {"format": "pt"},
            "b": {"dtype": "F16", "shape": [4], "data_offsets": [100, 300]},
            "a": {"dtype": "F16", "shape": [4], "data_offsets": [0, 100]}}"#;
        let bytes = file(header);
        let said = said_size(&mut &bytes[..]).unwrap();
        assert_eq!(said, Some(8 + header.len() as u64 + 300));
        // still being written, or no such file
        for bad in [&bytes[..5], &bytes[..60], b"<html>not a checkpoint</html>"] {
            assert_eq!(said_size(&mut &bad[..]).unwrap(), None);
        }
        assert_eq!(said_size(&mut &file("{}")[..]).unwrap(), None);
    }
}
