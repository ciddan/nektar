//! What Nektar rents from RunPod: the user's approvals ("rentals"), and the pods of each.
//!
//! Every change is one conditional write, so the watcher (runpod/watch.rs) and the user's own end
//! button can't undo each other: a pod only ever goes forward, creating, starting, ready, ending,
//! gone, but for one found alive after all. The database itself refuses a second open rental,
//! and a second pod while one is left.

use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{Error, Result, Store};
use crate::random_hex;

/// How a pod's name begins at RunPod, which tells Nektar's from the user's others.
pub const POD_PREFIX: &str = "nektar-";

/// A GPU the user approved, by RunPod's id, and the most it may cost an hour, in dollars.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Approved {
    pub id: String,
    pub price: f64,
}

/// What the user approves.
#[derive(Clone, Debug)]
pub struct NewRental {
    /// in the order to try them
    pub gpus: Vec<Approved>,
    pub template: String,
    pub disk_gb: u32,
    pub idle_minutes: u32,
    pub cap_usd: u32,
}

#[derive(Clone, Debug)]
pub struct Rental {
    pub id: String,
    pub approved: NewRental,
    pub created: i64,
    pub closed: Option<i64>,
    pub why: Option<String>,
    /// its pods, the first one first
    pub pods: Vec<Pod>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "RunPodPodState", rename_all = "lowercase")]
pub enum PodState {
    /// asked for, and RunPod's answer not known
    Creating,
    /// RunPod has it, and it isn't ready to train yet
    Starting,
    Ready,
    /// to be terminated, until RunPod says it's gone
    Ending,
    Gone,
}

impl PodState {
    const ALL: [Self; 5] = [
        Self::Creating,
        Self::Starting,
        Self::Ready,
        Self::Ending,
        Self::Gone,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Ending => "ending",
            Self::Gone => "gone",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Pod {
    /// its name at RunPod
    pub name: String,
    /// RunPod's id for it, once known
    pub runpod_id: Option<String>,
    /// AI Toolkit's password there
    pub password: String,
    pub state: PodState,
    pub gpu: String,
    /// dollars an hour
    pub price: f64,
    pub data_center: Option<String>,
    pub created: i64,
    /// since when it has had nothing to train
    pub idle_since: Option<i64>,
    /// when RunPod stops it by itself
    pub stop_at: i64,
    pub ended: Option<i64>,
    /// it was given up because it took too long to be ready
    pub slow: bool,
    pub why: Option<String>,
    /// since when RunPod has it stopped, its volume disk kept
    pub stopped: Option<i64>,
    /// how long it was stopped before, in ms
    pub stopped_ms: i64,
    /// when it was last started again
    pub restarted: Option<i64>,
    /// how often it was, since the user last asked for it
    pub starts: u32,
    /// the user wants it ended without what is still on it
    pub leave_files: bool,
}

impl Pod {
    /// What it has cost by `now`, in dollars.
    fn cost(&self, now: i64) -> f64 {
        if self.runpod_id.is_none() && self.state == PodState::Gone {
            return 0.0; // RunPod never had it
        }
        // a stopped one has no GPU to pay for
        let until = self.stopped.or(self.ended).unwrap_or(now);
        let ran = until.saturating_sub(self.created) - self.stopped_ms;
        self.price * hours(ran.max(0))
    }
}

/// Milliseconds as hours.
#[expect(
    clippy::cast_precision_loss,
    reason = "a pod's milliseconds are far below what a double counts exactly"
)]
fn hours(ms: i64) -> f64 {
    ms as f64 / 3_600_000.0
}

impl Rental {
    /// The pod RunPod may still have.
    pub fn live(&self) -> Option<&Pod> {
        self.pods.iter().find(|pod| pod.state != PodState::Gone)
    }

    /// What it has cost by `now`, in dollars, as the hourly prices have it.
    pub fn spent(&self, now: i64) -> f64 {
        // from 0: a sum of nothing is -0
        self.pods.iter().fold(0.0, |sum, pod| sum + pod.cost(now))
    }

    /// When what it has cost reaches the cap, with a pod at `price` running from `now` on.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a float cast to an integer saturates, and a time past the end is far enough"
    )]
    pub fn cap_reached(&self, price: f64, now: i64) -> i64 {
        let left = (f64::from(self.approved.cap_usd) - self.spent(now)).max(0.0);
        now.saturating_add((left / price.max(0.01) * 3_600_000.0) as i64)
    }
}

const COLUMNS: &str = "name, runpod_id, password, state, gpu, price, data_center, created,
     idle_since, stop_at, ended, slow, why, stopped, stopped_ms, restarted, starts, leave_files";

impl Store {
    /// Keeps what the user approved, open. Refused while another is, or its pod isn't gone.
    pub fn start_rental(&self, new: &NewRental, now: i64) -> Result<String> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = insert_rental(&tx, new, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// The latest rental, open or not.
    pub fn latest_rental(&self) -> Result<Option<Rental>> {
        let db = self.connect()?;
        let rental = db
            .query_row(
                "SELECT id, gpus, template, disk_gb, idle_minutes, cap_usd, created,
                     closed, why
                 FROM rentals ORDER BY closed IS NULL DESC, created DESC, rowid DESC LIMIT 1",
                [],
                |row| {
                    let gpus: String = row.get(1)?;
                    Ok((
                        gpus,
                        Rental {
                            id: row.get(0)?,
                            approved: NewRental {
                                gpus: Vec::new(),
                                template: row.get(2)?,
                                disk_gb: row.get(3)?,
                                idle_minutes: row.get(4)?,
                                cap_usd: row.get(5)?,
                            },
                            created: row.get(6)?,
                            closed: row.get(7)?,
                            why: row.get(8)?,
                            pods: Vec::new(),
                        },
                    ))
                },
            )
            .optional()?;
        let Some((gpus, mut rental)) = rental else {
            return Ok(None);
        };
        rental.approved.gpus = serde_json::from_str(&gpus)?;
        rental.pods = db
            .prepare(&format!(
                "SELECT {COLUMNS} FROM pods WHERE rental_id = ?1 ORDER BY created, rowid"
            ))?
            .query_map([&rental.id], pod_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(rental))
    }

    /// Writes down a pod about to be asked for; false when the rental was closed meanwhile, or
    /// a pod is left: then it must not be.
    pub fn add_pod(&self, rental: &str, pod: &Pod) -> Result<bool> {
        let added = self.connect()?.execute(
            "INSERT INTO pods (name, rental_id, password, state, gpu, price, created, stop_at)
             SELECT ?1, id, ?3, 'creating', ?4, ?5, ?6, ?7 FROM rentals
             WHERE id = ?2 AND closed IS NULL",
            params![
                pod.name,
                rental,
                pod.password,
                pod.gpu,
                pod.price,
                pod.created,
                pod.stop_at
            ],
        );
        match added {
            Ok(rows) => Ok(rows == 1),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::ConstraintViolation =>
            {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Forgets a pod RunPod refused to make.
    pub fn drop_pod(&self, name: &str) -> Result<()> {
        self.connect()?.execute(
            "DELETE FROM pods WHERE name = ?1 AND runpod_id IS NULL",
            [name],
        )?;
        Ok(())
    }

    /// RunPod has the pod, as `id`. One that is to end already stays so, now that it can.
    pub fn pod_placed(
        &self,
        name: &str,
        id: &str,
        price: f64,
        data_center: Option<&str>,
    ) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET runpod_id = ?2, price = ?3, data_center = ?4,
                 state = CASE state WHEN 'creating' THEN 'starting' ELSE state END
             WHERE name = ?1 AND state <> 'gone'",
            params![name, id, price, data_center],
        )?;
        Ok(())
    }

    /// The pod can train.
    pub fn pod_ready(&self, name: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET state = 'ready' WHERE name = ?1 AND state = 'starting'",
            [name],
        )?;
        Ok(())
    }

    /// Since when the pod has had nothing to train; none while it trains.
    pub fn pod_idle(&self, name: &str, since: Option<i64>) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET idle_since = ?2 WHERE name = ?1",
            params![name, since],
        )?;
        Ok(())
    }

    /// RunPod now stops the pod at `stop_at`.
    pub fn pod_leased(&self, name: &str, stop_at: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET stop_at = ?2 WHERE name = ?1",
            params![name, stop_at],
        )?;
        Ok(())
    }

    /// RunPod has the pod stopped, since `at`.
    pub fn pod_stopped(&self, name: &str, at: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET stopped = MAX(?2, created) WHERE name = ?1 AND stopped IS NULL",
            params![name, at],
        )?;
        Ok(())
    }

    /// The pod runs again, and RunPod stops it at `stop_at`, when that is known.
    pub fn pod_restarted(&self, name: &str, now: i64, stop_at: Option<i64>) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET stopped_ms = stopped_ms + MAX(0, ?2 - stopped), stopped = NULL,
                 restarted = ?2, starts = starts + 1, stop_at = COALESCE(?3, stop_at)
             WHERE name = ?1 AND stopped IS NOT NULL",
            params![name, now, stop_at],
        )?;
        Ok(())
    }

    /// The user wants what is on the stopped pod of a rental that is over, and lets it cost up to
    /// `cap_usd` for that.
    pub fn fetch_again(&self, rental: &str, cap_usd: Option<u32>) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let asked = tx.execute(
            "UPDATE pods SET starts = 0
             WHERE rental_id = ?1 AND state = 'ending' AND stopped IS NOT NULL",
            [rental],
        )?;
        if asked == 0 {
            return Err(Error::Conflict(
                "There is no stopped pod to fetch from.".to_owned(),
            ));
        }
        tx.execute(
            "UPDATE rentals SET cap_usd = MAX(cap_usd, COALESCE(?2, 0)) WHERE id = ?1",
            params![rental, cap_usd],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The user wants the pod of a rental ended without what is still on it.
    pub fn leave_files(&self, rental: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET leave_files = 1 WHERE rental_id = ?1 AND state <> 'gone'",
            [rental],
        )?;
        Ok(())
    }

    /// Gives up a pod too slow to be ready. Its rental stays open, for another.
    pub fn give_up_pod(&self, name: &str, why: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE pods SET state = 'ending', slow = 1, why = ?2
             WHERE name = ?1 AND state IN ('creating', 'starting')",
            params![name, why],
        )?;
        Ok(())
    }

    /// Closes a rental, if it is open, and has its pod end.
    pub fn end_rental(&self, id: &str, why: &str, now: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        close(&tx, id, why, now)?;
        tx.execute(
            "UPDATE pods SET state = 'ending', why = ?2
             WHERE rental_id = ?1 AND state IN ('creating', 'starting', 'ready')",
            params![id, why],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// RunPod no longer has the pod. What it had yet to train waits for another.
    pub fn pod_gone(&self, name: &str, now: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE pods SET state = 'gone', ended = ?2 WHERE name = ?1 AND state <> 'gone'",
            params![name, now],
        )?;
        super::trainings::back_in_the_queue(&tx, name, now)?;
        super::training_files::lose_files(&tx, name)?;
        tx.commit()?;
        Ok(())
    }

    /// Of the pods RunPod has, by name and id, those whose name is Nektar's but that it doesn't
    /// know. One it took for gone is to end again.
    pub fn stray_pods(&self, found: &[(String, String)]) -> Result<Vec<String>> {
        let db = self.connect()?;
        let mut strays = Vec::new();
        for (name, id) in found {
            if !name.starts_with(POD_PREFIX) {
                continue;
            }
            let state: Option<String> = db
                .query_row("SELECT state FROM pods WHERE name = ?1", [name], |row| {
                    row.get(0)
                })
                .optional()?;
            match state.as_deref() {
                None => strays.push(name.clone()),
                Some("gone") => {
                    let back = db.execute(
                        "UPDATE OR IGNORE pods SET state = 'ending', runpod_id = ?2, ended = NULL
                         WHERE name = ?1",
                        params![name, id],
                    )?;
                    // another is left, which ends first
                    if back == 0 {
                        strays.push(name.clone());
                    }
                }
                Some(_) => {}
            }
        }
        Ok(strays)
    }

    /// The pods RunPod may still have, of any rental.
    pub fn live_pods(&self) -> Result<Vec<Pod>> {
        Ok(self
            .connect()?
            .prepare(&format!("SELECT {COLUMNS} FROM pods WHERE state <> 'gone'"))?
            .query_map([], pod_row)?
            .collect::<rusqlite::Result<_>>()?)
    }
}

pub(super) fn insert_rental(db: &Connection, new: &NewRental, now: i64) -> Result<String> {
    let busy: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM rentals WHERE closed IS NULL)
             OR EXISTS (SELECT 1 FROM pods WHERE state <> 'gone')",
        [],
        |row| row.get(0),
    )?;
    if busy {
        return Err(Error::Conflict(
            "A pod is rented already. End it before renting another.".to_owned(),
        ));
    }
    let id = random_hex(16);
    db.execute(
        "INSERT INTO rentals (id, gpus, template, disk_gb, idle_minutes, cap_usd, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            serde_json::to_string(&new.gpus)?,
            new.template,
            new.disk_gb,
            new.idle_minutes,
            new.cap_usd,
            now
        ],
    )?;
    Ok(id)
}

fn close(db: &Connection, id: &str, why: &str, now: i64) -> Result<()> {
    db.execute(
        "UPDATE rentals SET closed = ?2, why = ?3 WHERE id = ?1 AND closed IS NULL",
        params![id, now, why],
    )?;
    Ok(())
}

fn pod_row(row: &Row<'_>) -> rusqlite::Result<Pod> {
    let state: String = row.get(3)?;
    Ok(Pod {
        name: row.get(0)?,
        runpod_id: row.get(1)?,
        password: row.get(2)?,
        // one this version doesn't know may still cost money: it is to end
        state: PodState::ALL
            .into_iter()
            .find(|s| s.name() == state)
            .unwrap_or(PodState::Ending),
        gpu: row.get(4)?,
        price: row.get(5)?,
        data_center: row.get(6)?,
        created: row.get(7)?,
        idle_since: row.get(8)?,
        stop_at: row.get(9)?,
        ended: row.get(10)?,
        slow: row.get(11)?,
        why: row.get(12)?,
        stopped: row.get(13)?,
        stopped_ms: row.get(14)?,
        restarted: row.get(15)?,
        starts: row.get(16)?,
        leave_files: row.get(17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        (dir, store)
    }

    fn approved() -> NewRental {
        NewRental {
            gpus: vec![Approved {
                id: "gpu".to_owned(),
                price: 2.0,
            }],
            template: "t".to_owned(),
            disk_gb: 80,
            idle_minutes: 10,
            cap_usd: 10,
        }
    }

    fn pod(name: &str, created: i64) -> Pod {
        Pod {
            name: name.to_owned(),
            runpod_id: None,
            password: "secret".to_owned(),
            state: PodState::Creating,
            gpu: "gpu".to_owned(),
            price: 2.0,
            data_center: None,
            created,
            idle_since: None,
            stop_at: created + HOUR,
            ended: None,
            slow: false,
            why: None,
            stopped: None,
            stopped_ms: 0,
            restarted: None,
            starts: 0,
            leave_files: false,
        }
    }

    #[test]
    fn a_stopped_pod_costs_no_more_until_it_runs_again() {
        let (_dir, store) = store();
        let id = store.start_rental(&approved(), 0).unwrap();
        store.add_pod(&id, &pod("nektar-1", 0)).unwrap();
        store.pod_placed("nektar-1", "p", 2.0, None).unwrap();
        let spent = |now| store.latest_rental().unwrap().unwrap().spent(now);
        store.pod_stopped("nektar-1", HOUR).unwrap();
        store.pod_stopped("nektar-1", 5 * HOUR).unwrap();
        assert_eq!((spent(HOUR), spent(9 * HOUR)), (2.0, 2.0));
        store
            .pod_restarted("nektar-1", 9 * HOUR, Some(10 * HOUR))
            .unwrap();
        assert_eq!(spent(10 * HOUR), 4.0);
        store.pod_gone("nektar-1", 10 * HOUR).unwrap();
        assert_eq!(spent(20 * HOUR), 4.0);
    }

    #[test]
    fn there_is_one_rental_and_one_pod_at_a_time() {
        let (_dir, store) = store();
        let id = store.start_rental(&approved(), 0).unwrap();
        assert!(matches!(
            store.start_rental(&approved(), 0),
            Err(Error::Conflict(_))
        ));
        assert!(store.add_pod(&id, &pod("nektar-a", 0)).unwrap());
        assert!(!store.add_pod(&id, &pod("nektar-b", 0)).unwrap());
        // closed, its pod still has to go
        store.end_rental(&id, "enough", 1).unwrap();
        assert!(store.start_rental(&approved(), 2).is_err());
        store.pod_gone("nektar-a", 3).unwrap();
        assert!(!store.add_pod(&id, &pod("nektar-c", 3)).unwrap(), "closed");
        store.start_rental(&approved(), 4).unwrap();
    }

    #[test]
    fn a_pod_told_to_end_is_not_made_ready_by_what_was_under_way() {
        let (_dir, store) = store();
        let id = store.start_rental(&approved(), 0).unwrap();
        store.add_pod(&id, &pod("nektar-a", 0)).unwrap();
        store.end_rental(&id, "the user", 1).unwrap();
        // the answer to the create request, and a check, come after
        store
            .pod_placed("nektar-a", "p1", 2.5, Some("EU-1"))
            .unwrap();
        store.pod_ready("nektar-a").unwrap();
        store.give_up_pod("nektar-a", "slow").unwrap();
        let rental = store.latest_rental().unwrap().unwrap();
        let pod = rental.live().unwrap();
        assert_eq!(pod.state, PodState::Ending);
        assert_eq!(pod.runpod_id.as_deref(), Some("p1"));
        assert_eq!(pod.why.as_deref(), Some("the user"));
        assert!(!pod.slow);
    }

    #[test]
    fn the_cap_is_for_all_its_pods_together() {
        let (_dir, store) = store();
        let id = store.start_rental(&approved(), 0).unwrap();
        store.add_pod(&id, &pod("nektar-a", 0)).unwrap();
        store.pod_placed("nektar-a", "p1", 2.0, None).unwrap();
        store.give_up_pod("nektar-a", "slow").unwrap();
        store.pod_gone("nektar-a", HOUR).unwrap();
        store.add_pod(&id, &pod("nektar-b", 2 * HOUR)).unwrap();
        let rental = store.latest_rental().unwrap().unwrap();
        // an hour of the first, and one of the second, at $2: $6 of the $10 left, 3 hours
        assert!((rental.spent(3 * HOUR) - 4.0).abs() < 1e-9);
        assert_eq!(rental.cap_reached(2.0, 3 * HOUR), 6 * HOUR);
    }

    #[test]
    fn a_pod_found_alive_after_all_is_to_end_and_an_unknown_one_is_named() {
        let (_dir, store) = store();
        let id = store.start_rental(&approved(), 0).unwrap();
        store.add_pod(&id, &pod("nektar-a", 0)).unwrap();
        store.pod_gone("nektar-a", 1).unwrap();
        let found = [("nektar-a", "p1"), ("nektar-x", "p2"), ("mine", "p3")]
            .map(|(name, id)| (name.to_owned(), id.to_owned()));
        assert_eq!(store.stray_pods(&found).unwrap(), ["nektar-x"]);
        let live = store.live_pods().unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].state, PodState::Ending);
        assert_eq!(live[0].runpod_id.as_deref(), Some("p1"));
    }
}
