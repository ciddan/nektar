//! The limits among the page's settings (`/store/settings`): one line each for its key, its
//! default and its bounds, and nowhere else. The server reads them through the structs here, a
//! group for each part of it that has limits. The page is given the table
//! (`web/src/lib/server-types.ts`, by `page_types.rs`), and has its defaults and bounds from there.
//!
//! To add a limit: a line here, then
//! `NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types`, and a `LimitField` on a card of
//! the page's Settings.
//!
//! A key is what users have stored, so it never changes. A stored value past its bounds counts as
//! the nearest bound, and one that isn't a whole number as the default: nothing here refuses one.
//! What a limit does is said where it is used.

mod table;

use serde_json::{Map, Value};

#[cfg(test)]
pub use self::table::Row;
use self::table::page_limits;
use crate::store_routes::MAX_FILE_MB;
use crate::web::SafeSearch;
use crate::web::{MOST_IMAGE_RESULTS, MOST_RESULTS};

page_limits! {
    /// Settings' limits on the code one answer runs, and on what the chat's sandbox holds (the
    /// Running code card). Each run's output is kept as the model was given it, on the reply's
    /// step.
    pub struct CodeLimits {
        /// how many times the model may run code in one answer, and the rounds that adds
        runs: usize = "codeRuns", 20, 1..=1000;
        /// how much of what a run prints the model reads, and of its errors, in characters: the
        /// sandbox keeps 64 KB of each (nektar-run)
        output: usize = "codeOutput", 40_000, 1000..=65_536;
        /// how long a run may take, in seconds: the code stops 2 seconds before the container
        /// does, to give back its output and files
        time: u64 = "codeTime", 300, 5..=3600;
        /// how much memory a run may use, in GB
        memory: u64 = "codeMemory", 2, 1..=32;
        /// how much swap a run may use besides its memory, in GB
        swap: u64 = "codeSwap", 1, 0..=32;
        /// how many of the files the answer's runs write to /work/out are kept
        files: usize = "codeFiles", 100, 1..=1000;
        /// how large the folder of the files for the user (/work/out) may be, in MB: it is in the
        /// sandbox's memory, and comes back whole after each run, so it goes less far than the
        /// scratch folder
        out_mb: usize = "codeOutMb", 50, 10..=1024;
        /// how many pictures the model may look at (view_image) in one answer, in the sandbox and
        /// those its image searches found: each is about as much of the context as an attached one
        views: usize = "codeViews", 50, 1..=500;
        /// how large the code's scratch folder (/work/scratch) may be, in MB: it is in the
        /// sandbox's memory, as /work/out is
        scratch_mb: usize = "codeScratchMb", 200, 10..=4096;
        /// how large the sandbox's /tmp may be, in MB: it is in its memory too, and gone with the
        /// answer; what a run prints goes there before it is cut
        tmp_mb: usize = "codeTmpMb", 256, 64..=4096;
        /// how large a git repository cloned for the code (clone_repo) may be on disk, its history
        /// included, in MB
        clone_mb: u64 = "cloneMb", 200, 1..=4096;
        /// how many repositories one answer may clone, and the rounds that adds
        clones: usize = "clones", 3, 1..=50;
        /// how large a chat's set of installed packages (install_packages) may be, each language's,
        /// in MB
        packages_mb: u64 = "packagesMb", 2048, 1..=16_384;
        /// how large the packages' download cache, which every chat shares, may be, in MB
        package_cache_mb: u64 = "packageCacheMb", 20_480, 512..=204_800;
        /// how many times one answer may install packages, and the rounds that adds
        installs: usize = "installs", 3, 1..=50;
    }

    /// Settings' limits on the files the model downloads for its code (the Running code card).
    pub struct DownloadLimits {
        /// how large a file the model downloads for its code may be, in MB
        mb: u64 = "downloadMb", 50, 1..=1024;
        /// how long a download may take, in seconds
        time: u64 = "downloadTime", 60, 5..=600;
        /// how many files one answer may download, and the rounds that adds
        count: usize = "downloads", 10, 1..=100;
    }

    /// Settings' limits on searching the web (the Web search card).
    pub struct WebLimits {
        /// how many rounds of one answer may search the web or open pages
        rounds: usize = "webRounds", 10, 1..=100;
        /// how many pictures an image search returns, unless the model asks for fewer
        image_results: usize = "imageResults", 12, 1..=MOST_IMAGE_RESULTS;
        /// how many results of a web search the model is given, on each page of them
        results: usize = "webResults", 6, 1..=MOST_RESULTS;
        /// how much of a page's text the model is given, in characters, its list of files included
        page_chars: usize = "webPageChars", 4000, 500..=100_000;
        /// how much of a text file's text the model is given, in characters: more than a page's,
        /// as data is read for its values, not its gist
        text_chars: usize = "webTextChars", 12_000, 1000..=100_000;
        /// how many maps one answer may show, and the rounds that adds
        maps: usize = "maps", 3, 1..=50;
        /// how many places one map shows: they are looked up one a second
        places: usize = "mapPlaces", 10, 1..=50;
    }

    /// Settings' limits on the rounds of calls one answer has: each tool with a limit of its
    /// own adds as many rounds as it may be called, and these come besides. Each is on the card of
    /// what it is for: the Model, ComfyUI and RunPod cards.
    pub struct RoundLimits {
        /// the fewest rounds of calls an answer has, whatever its tools give it: with the rounds of
        /// searches and pages in them, which come on top once they are more
        least: usize = "leastRounds", 6, 1..=100;
        /// how many more rounds an answer has each time the user steers it, any of which may search
        /// the web: what is asked late in an answer may need some
        steer: usize = "steerRounds", 3, 0..=50;
        /// how many more rounds an answer that may make pictures has, to search LoRAs in
        loras: usize = "loraRounds", 2, 0..=50;
        /// how many more rounds an answer that may look up ComfyUI's nodes has, to look them up in
        nodes: usize = "nodeRounds", 10, 0..=100;
        /// how many more rounds an answer that may train LoRAs has, to ask for them and look at them
        /// in
        training: usize = "trainingRounds", 4, 0..=50;
    }

    /// Settings' limits on making pictures (the ComfyUI card).
    pub struct ImageLimits {
        /// how many times the model may run a ComfyUI workflow in one answer
        runs: usize = "imageRuns", 4, 1..=100;
        /// how long a workflow run may take, its wait in ComfyUI's queue included, in minutes: the
        /// chat's, and other apps'
        minutes: u64 = "imageMinutes", 10, 1..=240;
        /// how many workflow runs a chat may have going in the background at once
        at_once: usize = "imagesAtOnce", 4, 1..=50;
    }

    /// Settings' limits on the pictures other apps give their workflows (the Apps card).
    pub struct AppPictureLimits {
        /// how long a picture another app sent is kept after it was last sent or used, in minutes
        minutes: u64 = "appPictureMinutes", 60, 5..=1440;
        /// the largest picture another app may send, in megabytes
        megabytes: u64 = "appPictureMegabytes", 16, 1..=64;
    }

    /// Settings' limits on documents (the Documents card).
    pub struct DocumentLimits {
        /// how many documents a search of the model's lists
        listed: usize = "documentsListed", 20, 1..=200;
        /// how many times the model may search or read documents in one answer
        reads: usize = "documentReads", 20, 1..=200;
        /// how much of a document one read gives the model, in characters
        read_chars: usize = "documentsReadChars", 12_000, 1000..=100_000;
        /// how many files a document carries
        files: usize = "documentFiles", 20, 1..=200;
        /// how large a document's file may be, in MB: at most what the page uploads
        file_mb: usize = "documentFileMb", 16, 1..=MAX_FILE_MB;
        /// how many changes to documents the model may propose in one answer
        proposals: usize = "documentProposals", 50, 1..=500;
    }

    /// Settings' limits on memories (the Memories card).
    pub struct MemoryLimits {
        /// about how many tokens the memories' lines may take at the start of a chat
        tokens: u64 = "memoryTokens", 1000, 100..=20_000;
        /// how long a memory's line may be, in characters
        line_chars: usize = "memoryLineChars", 200, 80..=1000;
        /// how long a memory's details may be, in characters
        details_chars: usize = "memoryDetailsChars", 4000, 500..=50_000;
        /// how many memories the model may save, update or forget in one answer
        saves: usize = "memorySaves", 10, 1..=100;
        /// how many times it may read or search memories in one answer
        reads: usize = "memoryReads", 10, 1..=100;
    }

    /// Settings' limit on the bin (the General card).
    pub struct BinLimits {
        /// how many days a deleted chat, or a removed memory, waits before it goes for good
        days: u64 = "binDays", 3, 1..=30;
    }

    /// The limit on switching between chats (the General card).
    #[expect(dead_code, reason = "only the page goes by it, from the table it is given")]
    pub struct SwitchLimits {
        /// how many of the chats last viewed are kept for Ctrl+Tab and the quick-open box
        recent: usize = "recentKept", 20, 5..=100;
    }
}

/// The limits the tools of one answer go by, read together as its turn begins, and handed on
/// whole: a change in Settings counts from the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnswerLimits {
    pub code: CodeLimits,
    pub downloads: DownloadLimits,
    pub web: WebLimits,
    /// what its searches for pictures let through
    pub safe_search: SafeSearch,
    pub images: ImageLimits,
    pub rounds: RoundLimits,
}

impl AnswerLimits {
    pub fn from_settings(settings: &Map<String, Value>) -> Self {
        Self {
            code: CodeLimits::from_settings(settings),
            downloads: DownloadLimits::from_settings(settings),
            web: WebLimits::from_settings(settings),
            safe_search: SafeSearch::from_setting(
                settings.get("imageSafeSearch").and_then(Value::as_str),
            ),
            images: ImageLimits::from_settings(settings),
            rounds: RoundLimits::from_settings(settings),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::json;

    use super::*;

    fn stored(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn each_limit_has_a_key_of_its_own_and_its_default_within_its_bounds() {
        let mut keys = HashSet::new();
        for row in rows() {
            assert!(keys.insert(row.key), "{} is there twice", row.key);
            assert!(
                (row.least..=row.most).contains(&row.default),
                "{}: {} isn't between {} and {}",
                row.key,
                row.default,
                row.least,
                row.most
            );
            assert!(!row.about.is_empty());
        }
    }

    #[test]
    fn a_stored_limit_counts_within_its_bounds_and_else_as_the_default() {
        let swap = |value: Value| CodeLimits::from_settings(&stored(json!({"codeSwap": value})));
        let time = |value: Value| CodeLimits::from_settings(&stored(json!({"codeTime": value})));
        assert_eq!(time(json!(90)).time, 90);
        assert_eq!(time(json!(4)).time, 5);
        assert_eq!(time(json!(3601)).time, 3600);
        assert_eq!(time(json!(u64::MAX)).time, 3600);
        // a limit whose least is none
        assert_eq!(swap(json!(0)).swap, 0);
        for odd in [json!("90"), json!(-1), json!(1.5), json!(null), json!([90])] {
            assert_eq!(time(odd), CodeLimits::default());
        }
        // one limit leaves the others as they are
        let only = CodeLimits {
            time: 90,
            ..CodeLimits::default()
        };
        assert_eq!(time(json!(90)), only);
        assert_eq!(
            CodeLimits::from_settings(&Map::new()),
            CodeLimits::default()
        );
    }
}
