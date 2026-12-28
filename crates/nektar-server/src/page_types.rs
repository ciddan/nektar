//! The page's types for what the server sends it, written from the server's own
//! (`web/src/lib/server-types.ts`), so a field renamed here is an error in the page, not an
//! `undefined`.
//!
//! The file is checked in. A test compares it with what the types give now, and fails when they
//! differ; to write it again:
//!
//! ```sh
//! NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types
//! ```
//!
//! A type gets there by deriving `ts_rs::TS` and being listed in `declarations`. A field the
//! server keeps as JSON says its type in the page's words, with `#[ts(type = "..")]`. The table of
//! the limits among the page's settings (`page_limits.rs`) goes there whole.

use std::path::PathBuf;

use ts_rs::{Config, TS};

use crate::flm::Scheduler;
use crate::memory_routes::MemoryList;
use crate::page_limits::{self, Row};
use crate::routes::{Answering, Health, SystemUse};
use crate::runner::Runner;
use crate::serve_settings::{
    KokoroSettings, LlamaSettings, RemoteSettings, RunPodLimits, RunPodSettings, ServeSettings,
    TelemetrySettings,
};
use crate::store::{
    BinnedChat, ChangeState, FileChat, FileCounts, FileFilter, FileKind, FileOrigin, FilesPage,
    KeptFile, Memory, MemoryAction, MemoryChange, MemoryText, PodState, Role, TrainingFile,
    TrainingPace, TrainingState,
};
use crate::supervisor::ServeState;
use crate::turns::context::{COMPACT_AT, Use};
use crate::turns::steps::{
    CloneStep, CompactStep, Compaction, DocumentAction, DocumentStep, DownloadStep, FoundPicture,
    ImageSearchStep, ImageStep, InstallStep, LoraSaved, MapPlace, MapStep, MemoryDid, MemoryStep,
    PageLink, ProposalStep, ReadStep, RoundEnd, RunStep, SamplesGot, State, Step, TrainingAction,
    TrainingAsked, TrainingStep, UnreadStep, ViewStep, WebKind, WebStep,
};
use crate::turns::{End, Kind, Phase, TurnEvent};
use crate::{
    disk_use, flm_serve, hf, kokoro_serve, llama_serve, pulls, reasoning, remote, runpod, sandbox,
    telemetry, training,
};

const HEADER: &str = "\
// Written by the server's tests from its own types (crates/nektar-server/src/page_types.rs).
// Don't edit it: change the Rust type, then run
//   NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types
import type { Msg, StoredFile } from './convs.svelte'
";

/// One type's declaration, with its comment, exported.
fn declaration<T: TS + ?Sized>(config: &Config) -> String {
    let docs = T::docs().unwrap_or_default();
    format!("{docs}export {}", T::decl(config))
}

/// The memories' types, as the page lists them.
fn memories(config: &Config) -> String {
    let types = [
        declaration::<Memory>(config),
        declaration::<MemoryText>(config),
        declaration::<MemoryAction>(config),
        declaration::<ChangeState>(config),
        declaration::<MemoryChange>(config),
        declaration::<MemoryList>(config),
    ];
    types.join("\n\n")
}

/// The file's text.
fn declarations() -> String {
    // a number as JSON has it: the page's are all within what a double holds
    let config = Config::new().with_large_int("number");
    let config = &config;
    let types = [
        declaration::<Role>(config),
        declaration::<Kind>(config),
        declaration::<Phase>(config),
        declaration::<End>(config),
        declaration::<TurnEvent>(config),
        declaration::<State>(config),
        declaration::<WebKind>(config),
        declaration::<PageLink>(config),
        declaration::<WebStep>(config),
        declaration::<RunStep>(config),
        declaration::<CloneStep>(config),
        declaration::<InstallStep>(config),
        declaration::<DownloadStep>(config),
        declaration::<ReadStep>(config),
        declaration::<DocumentAction>(config),
        declaration::<DocumentStep>(config),
        declaration::<ProposalStep>(config),
        declaration::<MemoryDid>(config),
        declaration::<MemoryStep>(config),
        declaration::<TrainingAction>(config),
        declaration::<TrainingAsked>(config),
        declaration::<LoraSaved>(config),
        declaration::<SamplesGot>(config),
        declaration::<TrainingStep>(config),
        declaration::<ImageStep>(config),
        declaration::<ViewStep>(config),
        declaration::<MapPlace>(config),
        declaration::<MapStep>(config),
        declaration::<FoundPicture>(config),
        declaration::<ImageSearchStep>(config),
        declaration::<Compaction>(config),
        declaration::<CompactStep>(config),
        declaration::<UnreadStep>(config),
        declaration::<Step>(config),
        declaration::<RoundEnd>(config),
        declaration::<Runner>(config),
        declaration::<reasoning::Effort>(config),
        declaration::<reasoning::Kind>(config),
        declaration::<reasoning::Via>(config),
        declaration::<reasoning::Caps>(config),
        declaration::<Health>(config),
        declaration::<Answering>(config),
        declaration::<Scheduler>(config),
        declaration::<SystemUse>(config),
        declaration::<ServeState>(config),
        declaration::<ServeSettings>(config),
        declaration::<flm_serve::Status>(config),
        declaration::<LlamaSettings>(config),
        declaration::<llama_serve::Status>(config),
        declaration::<KokoroSettings>(config),
        declaration::<kokoro_serve::Status>(config),
        declaration::<RemoteSettings>(config),
        declaration::<remote::Status>(config),
        declaration::<RunPodLimits>(config),
        declaration::<RunPodSettings>(config),
        declaration::<runpod::Status>(config),
        declaration::<runpod::client::Stock>(config),
        declaration::<runpod::client::Gpu>(config),
        declaration::<runpod::Template>(config),
        declaration::<runpod::Account>(config),
        declaration::<PodState>(config),
        declaration::<runpod::PodDownload>(config),
        declaration::<runpod::PodFetching>(config),
        declaration::<runpod::ToolkitView>(config),
        declaration::<runpod::PodView>(config),
        declaration::<runpod::RentalView>(config),
        declaration::<TrainingState>(config),
        declaration::<training::TrainingView>(config),
        declaration::<FileKind>(config),
        declaration::<TrainingFile>(config),
        declaration::<training::files::TrainingFiles>(config),
        declaration::<training::comfy::LoraPlaces>(config),
        declaration::<training::comfy::ComfySaved>(config),
        declaration::<TrainingPace>(config),
        declaration::<TelemetrySettings>(config),
        declaration::<telemetry::Status>(config),
        declaration::<sandbox::Status>(config),
        declaration::<pulls::Phase>(config),
        declaration::<pulls::Snapshot>(config),
        declaration::<hf::Phase>(config),
        declaration::<hf::Snapshot>(config),
        declaration::<Use>(config),
        declaration::<FileOrigin>(config),
        declaration::<FileChat>(config),
        declaration::<KeptFile>(config),
        declaration::<FileFilter>(config),
        declaration::<FileCounts>(config),
        declaration::<FilesPage>(config),
        declaration::<BinnedChat>(config),
        memories(config),
        declaration::<disk_use::Parts>(config),
        declaration::<disk_use::ChatUse>(config),
        declaration::<disk_use::DiskUse>(config),
        // and the share of the context at which a turn compacts first, for the meter's mark
        format!("export const COMPACT_AT = {COMPACT_AT}"),
        limits(),
    ];
    format!("{HEADER}\n{}\n", types.join("\n\n"))
}

/// The limits among the page's settings, each under its key.
fn limits() -> String {
    let rows = page_limits::rows().into_iter().map(|row| {
        let about = row.about.replace('\n', "\n   * ");
        let Row {
            key,
            default,
            least,
            most,
            ..
        } = row;
        format!(
            "  /** {about} */\n  {key}: {{ default: {default}, least: {least}, most: {most} }},\n"
        )
    });
    format!(
        "/** The limits among the page's settings, each with its default and bounds. */\n\
         export const LIMITS = {{\n{}}} as const\n\n\
         /** The key of a limit in the page's settings. */\n\
         export type LimitKey = keyof typeof LIMITS",
        rows.collect::<String>()
    )
}

fn file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/src/lib/server-types.ts")
}

#[test]
fn the_page_s_types_are_those_the_server_sends() {
    let now = declarations();
    if std::env::var_os("NEKTAR_WRITE_TYPES").is_some() {
        std::fs::write(file(), &now).unwrap();
        return;
    }
    let written = std::fs::read_to_string(file()).unwrap_or_default();
    assert!(
        written == now,
        "web/src/lib/server-types.ts is not what the server's types give now. Write it again \
         with:\n  NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types\nand see what the \
         page makes of it with:\n  pnpm --dir web verify"
    );
}
