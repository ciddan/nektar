//! nektar's server in front of a stand-in `flm serve` (the fake-flm crate).
//!
//! The tests of each subject are in a file of their own under `server/`, as is what several of
//! them share, which all reach by `use super::*`.
#![allow(
    clippy::too_many_lines,
    reason = "a test tells one story from its start to its end"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use fake_flm::{
    Create, FakeFlm, FakeHf, FakeLlama, FakeOpenAi, FakeRunPod, FakeToolkit, Fault, HF_COMMIT,
    OPENAI_KEY, OVERFULL, RUNPOD_KEY, RUNPOD_TEMPLATE, Served, UNSTEADY, prompt_count, serve,
};
use nektar_server::{Config, FlmPaths, Running};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[path = "server/apps.rs"]
mod apps;
#[path = "server/background_pictures.rs"]
mod background_pictures;
#[path = "server/bin.rs"]
mod bin;
#[path = "server/bin_leftovers.rs"]
mod bin_leftovers;
#[path = "server/chat_proxy.rs"]
mod chat_proxy;
#[path = "server/chat_trainings.rs"]
mod chat_trainings;
#[path = "server/checkpoint_notes.rs"]
mod checkpoint_notes;
#[path = "server/circles.rs"]
mod circles;
#[path = "server/clones.rs"]
mod clones;
#[path = "server/documents.rs"]
mod documents;
#[path = "server/download_snapshots.rs"]
mod download_snapshots;
#[path = "server/downloads.rs"]
mod downloads;
#[path = "server/fake_comfy.rs"]
mod fake_comfy;
#[path = "server/fake_hosts.rs"]
mod fake_hosts;
#[path = "server/fake_web.rs"]
mod fake_web;
#[path = "server/flm_serve.rs"]
mod flm_serve;
#[path = "server/forked_folders.rs"]
mod forked_folders;
#[path = "server/going_on.rs"]
mod going_on;
#[path = "server/gpu_sharing.rs"]
mod gpu_sharing;
#[path = "server/guards.rs"]
mod guards;
#[path = "server/harness.rs"]
mod harness;
#[path = "server/health_and_models.rs"]
mod health_and_models;
#[path = "server/http.rs"]
mod http;
#[path = "server/installs.rs"]
mod installs;
#[path = "server/llama_cpp.rs"]
mod llama_cpp;
#[path = "server/llama_downloads.rs"]
mod llama_downloads;
#[path = "server/llama_models.rs"]
mod llama_models;
#[path = "server/llama_server.rs"]
mod llama_server;
#[path = "server/long_chats.rs"]
mod long_chats;
#[path = "server/looking_at_pictures.rs"]
mod looking_at_pictures;
#[path = "server/manifest_in_folder.rs"]
mod manifest_in_folder;
#[path = "server/map_tool.rs"]
mod map_tool;
#[path = "server/memories.rs"]
mod memories;
#[path = "server/model_helpers.rs"]
mod model_helpers;
#[path = "server/model_library.rs"]
mod model_library;
#[path = "server/odd_arguments.rs"]
mod odd_arguments;
#[path = "server/one_download.rs"]
mod one_download;
#[path = "server/packages_later.rs"]
mod packages_later;
#[path = "server/page_storage.rs"]
mod page_storage;
#[path = "server/pages_side_by_side.rs"]
mod pages_side_by_side;
#[path = "server/pictures_handed_on.rs"]
mod pictures_handed_on;
#[path = "../src/commands/testing.rs"]
mod programs;
#[path = "server/projects.rs"]
mod projects;
#[path = "server/prompts_and_titles.rs"]
mod prompts_and_titles;
#[path = "server/proposal_files.rs"]
mod proposal_files;
#[path = "server/queue.rs"]
mod queue;
#[path = "server/queue_kept.rs"]
mod queue_kept;
#[path = "server/remote_api.rs"]
mod remote_api;
#[path = "server/rentals.rs"]
mod rentals;
#[path = "server/responses_api.rs"]
mod responses_api;
#[path = "server/retries.rs"]
mod retries;
#[path = "server/room_in_context.rs"]
mod room_in_context;
#[path = "server/round_limits.rs"]
mod round_limits;
#[path = "server/rounds_of_calls.rs"]
mod rounds_of_calls;
#[path = "server/runner_cards.rs"]
mod runner_cards;
#[path = "server/runpod_config.rs"]
mod runpod_config;
#[path = "server/runpod_helpers.rs"]
mod runpod_helpers;
#[path = "server/runpod_limits.rs"]
mod runpod_limits;
#[path = "server/sampling.rs"]
mod sampling;
#[path = "server/sandbox.rs"]
mod sandbox;
#[path = "server/sandbox_helpers.rs"]
mod sandbox_helpers;
#[path = "server/save_lora.rs"]
mod save_lora;
#[path = "server/searx_status.rs"]
mod searx_status;
#[path = "server/service_errors.rs"]
mod service_errors;
#[path = "server/settings_merge.rs"]
mod settings_merge;
#[path = "server/skills.rs"]
mod skills;
#[path = "server/speech.rs"]
mod speech;
#[path = "server/spent_tools.rs"]
mod spent_tools;
#[path = "server/stand_ins.rs"]
mod stand_ins;
#[path = "server/starts.rs"]
mod starts;
#[path = "server/steered_outside.rs"]
mod steered_outside;
#[path = "server/steering.rs"]
mod steering;
#[path = "server/steering_helpers.rs"]
mod steering_helpers;
#[path = "server/store_helpers.rs"]
mod store_helpers;
#[path = "server/stored_files.rs"]
mod stored_files;
#[path = "server/telemetry.rs"]
mod telemetry;
#[path = "server/thinking_levels.rs"]
mod thinking_levels;
#[path = "server/tool_limits.rs"]
mod tool_limits;
#[path = "server/tool_rounds.rs"]
mod tool_rounds;
#[path = "server/tools_offered.rs"]
mod tools_offered;
#[path = "server/trained_files.rs"]
mod trained_files;
#[path = "server/training_outlook.rs"]
mod training_outlook;
#[path = "server/training_samples.rs"]
mod training_samples;
#[path = "server/trainings.rs"]
mod trainings;
#[path = "server/turn_helpers.rs"]
mod turn_helpers;
#[path = "server/turn_start.rs"]
mod turn_start;
#[path = "server/turns.rs"]
mod turns;
#[path = "server/unknown_statuses.rs"]
mod unknown_statuses;
#[path = "server/waiting.rs"]
mod waiting;
#[path = "server/web_pages.rs"]
mod web_pages;
#[path = "server/web_search.rs"]
mod web_search;
#[path = "server/whole_requests.rs"]
mod whole_requests;
#[path = "server/workflow_loras.rs"]
mod workflow_loras;
#[path = "server/workflows.rs"]
mod workflows;

use fake_comfy::*;
use fake_hosts::*;
use fake_web::*;
use harness::*;
use http::*;
use long_chats::*;
use memories::without_memories;
use model_helpers::*;
use runpod_helpers::*;
use sandbox_helpers::*;
use steering_helpers::*;
use store_helpers::*;
use telemetry::{Exported, telemetry_for};
use turn_helpers::*;
use waiting::{PATIENCE, comes_to_rest, eventually, found_if, in_time, never_within};
