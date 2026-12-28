//! The settings a pod is tended by while the config file can't be read: those it had when it
//! last could be. A file with a mistake in it says nothing of the limits, least of all that
//! they are the defaults.

use super::Pods;
use crate::Config;
use crate::serve_settings::{self, RunPodSettings};

/// The settings as the config file last had them, and why it can't be read now.
#[derive(Default)]
pub(super) struct Kept {
    /// the settings, once they have been read
    settings: Option<RunPodSettings>,
    /// why the file couldn't be read at the last look
    error: Option<String>,
}

impl Kept {
    /// Takes what the config file says at this look. Answers the settings to tend by: these,
    /// or the ones read last when these can't be read, and none when none ever were. With the
    /// ones read last comes why, if it wasn't so at the look before: it is said once, not at
    /// every look.
    fn take(
        &mut self,
        read: Result<RunPodSettings, String>,
    ) -> (Result<RunPodSettings, String>, Option<String>) {
        match read {
            Ok(settings) => {
                self.error = None;
                self.settings = Some(settings.clone());
                (Ok(settings), None)
            }
            Err(why) => {
                let news = self.error.as_ref() != Some(&why);
                self.error = Some(why.clone());
                match &self.settings {
                    Some(last) => (Ok(last.clone()), news.then_some(why)),
                    None => (Err(why), None),
                }
            }
        }
    }
}

impl Pods {
    /// The settings to tend by now. Without a config file they are the defaults. With one that
    /// can't be read, they are those it had when it last could be. When it never could, since
    /// this server started, there are none: why is what stands in the way, and a pod is left as
    /// it is, as while Nektar is off, rather than judged by limits that may not be the user's.
    pub(super) fn settings(&self, config: &Config) -> Option<RunPodSettings> {
        let Some(file) = config.config_file.as_deref() else {
            return Some(RunPodSettings::default());
        };
        let (settings, news) = self.kept.lock().take(serve_settings::read_runpod(file));
        if let Some(why) = news {
            tracing::warn!("rented pods go by the settings as they were last read: {why}");
        }
        match settings {
            Ok(settings) => Some(settings),
            Err(why) => {
                let left = "The config file can't be read, so the pod is left as it is";
                self.trouble(Some(format!("{left} until it can be: {why}")));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stuck_after(minutes: u32) -> RunPodSettings {
        let mut settings = RunPodSettings::default();
        settings.limits.stuck_minutes = minutes;
        settings
    }

    #[test]
    fn a_file_that_can_t_be_read_leaves_the_settings_read_last_and_says_why_once() {
        let mut kept = Kept::default();
        let typo = || Err("config.toml is not valid TOML".to_owned());
        assert_eq!(kept.take(Ok(stuck_after(90))), (Ok(stuck_after(90)), None));
        // not the defaults: those it had
        assert_eq!(
            kept.take(typo()),
            (
                Ok(stuck_after(90)),
                Some("config.toml is not valid TOML".into())
            )
        );
        assert_eq!(kept.take(typo()), (Ok(stuck_after(90)), None));
        // another mistake is news again
        let other = "config.toml: runpod: at_once must be a whole number";
        assert_eq!(
            kept.take(Err(other.to_owned())),
            (Ok(stuck_after(90)), Some(other.into()))
        );
        // read again, the file's own count; and a mistake after that is news
        assert_eq!(kept.take(Ok(stuck_after(45))), (Ok(stuck_after(45)), None));
        let (settings, news) = kept.take(typo());
        assert_eq!(settings, Ok(stuck_after(45)));
        assert!(news.is_some());
    }

    #[test]
    fn a_file_never_read_gives_no_settings_to_go_by() {
        let mut kept = Kept::default();
        let why = "config.toml is not valid TOML".to_owned();
        assert_eq!(kept.take(Err(why.clone())), (Err(why), None));
    }
}
