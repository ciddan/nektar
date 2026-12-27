//! The limits on trainings and the pods they run on, each with its default and bounds: kept in the
//! config file's `[runpod]` beside the rest of its settings. They are read anew at each look at a
//! pod, so a change holds for the pod there is too.

use serde::Serialize;

use super::Bounded;

/// Each limit's key in the config file and in JSON, its default and bounds, and what a message
/// calls it.
macro_rules! limits {
    ($($(#[$doc:meta])+ $key:ident: $default:literal, $min:literal..=$max:literal, $what:literal;)+) => {
        /// When Nektar gives up on a pod or a training, and how much is asked for at once.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
        pub struct RunPodLimits {
            $($(#[$doc])+ pub $key: u32,)+
        }

        impl Default for RunPodLimits {
            fn default() -> Self {
                Self { $($key: $default,)+ }
            }
        }

        impl RunPodLimits {
            pub(super) const KEYS: &'static [&'static str] = &[$(stringify!($key)),+];

            /// The limits as `number` has them by their keys, with the defaults for the others.
            pub(super) fn read(
                number: impl Fn(&str) -> Result<Option<u32>, String>,
            ) -> Result<Self, String> {
                Ok(Self { $($key: number(stringify!($key))?.unwrap_or($default),)+ })
            }

            /// The most each may be: for what was let in under limits that may be lower by now.
            pub fn most() -> Self {
                Self { $($key: $max,)+ }
            }

            /// Each with its key, its bounds and what it is called.
            pub(super) fn all(&self) -> Vec<(&'static str, u32, Bounded, &'static str)> {
                vec![$((
                    stringify!($key),
                    self.$key,
                    Bounded { default: $default, min: $min, max: $max },
                    $what,
                )),+]
            }
        }
    };
}

limits! {
    /// a new pod is judged after this many minutes: ready, or as good as, or given up
    judged_minutes: 5, 1..=120, "The minutes until a new pod is judged";
    /// the most minutes a new pod gets to be ready
    ready_minutes: 10, 1..=120, "The minutes a new pod gets to be ready";
    /// how many pods are tried under one approval, when they are too slow or fail to start
    pods_tried: 3, 1..=10, "The pods tried for one approval";
    /// how many minutes an approval waits for a GPU to be free
    gpu_wait_minutes: 10, 1..=1440, "The minutes to wait for a free GPU";
    /// a training that gets no further for this many minutes is given up, and so is a pod where AI
    /// Toolkit doesn't answer for as long
    stuck_minutes: 30, 5..=720, "The minutes a training may stand still";
    /// how many minutes a pod that ends has to give what was trained on it
    fetch_minutes: 60, 10..=720, "The minutes to fetch files as a pod ends";
    /// with nektar off, RunPod stops a pod this many minutes after its trainings should be done
    off_minutes: 120, 30..=1440, "The minutes a pod is kept without Nektar once all is trained";
    /// the same, from now, while it can't be told when they will be done
    off_unknown_minutes: 180, 60..=1440, "The minutes a pod is kept without Nektar at an unknown speed";
    /// how many hours before a pod reaches its cap the chats are told again
    cap_notice_hours: 2, 1..=48, "The hours before the cap to remind you";
    /// how many trainings may be asked for in one go
    trainings_asked: 20, 1..=100, "The trainings in one request";
    /// what a file of a training set may be, in MB; a larger one couldn't be sent to a pod
    file_mb: 50, 1..=95, "The MB a file of a training set may be";
    /// what a training set may be in all, in MB
    set_mb: 500, 1..=2000, "The MB a training set may be";
}

/// How much longer a pod whose speed isn't known is kept than it may take to get ready: until then
/// its time isn't moved on.
const KEPT_LONGER: u32 = 30;

impl RunPodLimits {
    /// Whether the limits make sense; if not, why not.
    pub(super) fn check(&self) -> Result<(), String> {
        for (_, value, Bounded { min, max, .. }, what) in self.all() {
            if !(min..=max).contains(&value) {
                return Err(format!("{what} must be between {min} and {max}."));
            }
        }
        if self.judged_minutes > self.ready_minutes {
            return Err(format!(
                "A new pod can't be judged after {} minutes when it gets {} to be ready.",
                self.judged_minutes, self.ready_minutes
            ));
        }
        if self.off_unknown_minutes < self.ready_minutes + KEPT_LONGER {
            return Err(format!(
                "A pod that gets {} minutes to be ready must be kept without Nektar for at least \
                 {} at an unknown speed.",
                self.ready_minutes,
                self.ready_minutes + KEPT_LONGER
            ));
        }
        Ok(())
    }

    /// What a file of a training set may be, in bytes.
    pub fn file_bytes(&self) -> u64 {
        u64::from(self.file_mb) << 20
    }

    /// What a training set may be, in bytes: its zip, and what is in it.
    pub fn set_bytes(&self) -> u64 {
        u64::from(self.set_mb) << 20
    }
}
