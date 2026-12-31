//! The sandbox's tools: `run`, which runs the model's code in it, and those that bring it files:
//! `clone_repo`, `install_packages` and `download_file`. Each is carried out in a file of its own.

use serde_json::{Value, json};

use super::code;
use super::download::{self, DOWNLOAD_TOOL, download_tool};
use super::family::{Family, Stopping, tools};
use super::install::{self, INSTALL_TOOL, install_tool};
use super::outcome::Outcome;
use super::repo::{self, CLONE_TOOL, clone_tool};
use super::shared::{Calling, Given, Shared};
use crate::num::spoken;
use crate::page_limits::{AnswerLimits, CodeLimits};
use crate::store::Message;
use crate::turns::Phase;
use crate::turns::answer::Stopped;
use crate::turns::steps::Step;

/// The tool that runs code in the sandbox.
pub const RUN_TOOL: &str = "run";

tools! {
    pub(super) enum Tool {
        Run = RUN_TOOL,
        Clone = CLONE_TOOL,
        Install = INSTALL_TOOL,
        Download = DOWNLOAD_TOOL,
    }
}

/// The sandbox's tools, of an answer that may run code: what they do in it is in
/// [`Shared::coding`], which other tools read and write files in too.
pub(super) struct Workbench {
    limits: AnswerLimits,
    inventory: String,
    /// the user's own git hosts that repositories may be cloned from
    git_hosts: Vec<String>,
}

impl Family for Workbench {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        let sandboxed = &shared.coding.as_ref()?.sandboxed;
        Some(Workbench {
            limits: given.limits,
            inventory: sandboxed.inventory.clone(),
            git_hosts: sandboxed.git_hosts.clone(),
        })
    }

    fn system(&self, _shared: &Shared) -> Option<String> {
        Some(run_system())
    }

    fn keeps_steps(&self) -> bool {
        true
    }

    fn offers(&self, tool: Tool, _shared: &Shared) -> bool {
        match tool {
            Tool::Run | Tool::Clone | Tool::Install | Tool::Download => true,
        }
    }

    fn definition(&self, tool: Tool, shared: &Shared) -> Value {
        match tool {
            Tool::Run => run_tool(&self.inventory, self.limits.code),
            Tool::Clone => clone_tool(self.limits.code.clone_mb, &self.git_hosts),
            Tool::Install => install_tool(self.limits.code.packages().set),
            Tool::Download => download_tool(self.limits.downloads, shared.offered),
        }
    }

    fn rounds(&self, tool: Tool, _shared: &Shared) -> usize {
        match tool {
            Tool::Run => self.limits.code.runs,
            Tool::Clone => self.limits.code.clones,
            Tool::Install => self.limits.code.installs,
            // the downloads that fail have as many rounds of their own
            Tool::Download => 2 * self.limits.downloads.count,
        }
    }

    fn stopping(tool: Tool) -> Stopping {
        Stopping::Marked(match tool {
            Tool::Run => |step| matches!(step, Step::Run(_)),
            Tool::Clone => |step| matches!(step, Step::Clone(_)),
            Tool::Install => |step| matches!(step, Step::Install(_)),
            Tool::Download => |step| matches!(step, Step::Download(_)),
        })
    }

    async fn call(&mut self, tool: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        at.reply.phase(match tool {
            Tool::Run => Phase::Running,
            Tool::Clone => Phase::Cloning,
            Tool::Install => Phase::Installing,
            Tool::Download => Phase::Downloading,
        });
        Ok(match tool {
            Tool::Run => code::run_code(at).await,
            Tool::Clone => repo::clone_repo(at).await,
            Tool::Install => install::install_packages(at).await,
            Tool::Download => download::download_file(at).await,
        })
    }

    fn steered(&mut self, _ended: &Message) {}
}

/// The tool as the request describes it to the model: `inventory` is what the sandbox has.
pub(super) fn run_tool(inventory: &str, limits: CodeLimits) -> Value {
    let CodeLimits {
        runs,
        output,
        memory,
        swap,
        files: max_files,
        out_mb,
        scratch_mb,
        tmp_mb,
        ..
    } = limits;
    let limit = spoken(limits.sandbox().time);
    let swap = if swap == 0 {
        String::new()
    } else {
        format!(" (and {swap} GB of swap, which is slow)")
    };
    let description = format!(
        "Run Python 3, JavaScript or TypeScript, or a bash script in a sandbox: a container \
         with no network, so nothing can be downloaded or installed from it. A run may take at \
         most {limit}; the sandbox may use {memory} GB of memory{swap}, all it holds together. You \
         get the exit code and what it prints, cut at {output} characters each; print what you \
         need to see. You may run code up to {runs} times in one answer.\n\n\
         Within this answer, your runs share one sandbox, as a notebook's cells do:\n\
         - Python keeps its variables and imports from run to run, and shows the value of the \
         last line when it is an expression (end it with ; to hide it). Matplotlib figures left \
         open are saved to /work/out as PNGs, and closed.\n\
         - bash keeps its working folder and exported variables, not its other variables or \
         functions.\n\
         - Files stay wherever they were written, and background processes keep running.\n\
         - node, bun and deno run each piece of code on its own, with the files the others left.\n\
         A run stopped at the time limit interrupts Python (KeyboardInterrupt) and keeps its \
         variables; Python that won't stop, or that runs out of memory, is restarted without \
         them, and the result says so. Pass fresh: true to start a run in a new sandbox, with \
         only the files in /work/scratch and /work/out. The next answer starts a new sandbox: \
         nothing but those files carries over to it.\n\n\
         Only /tmp ({tmp_mb} MB), /work/scratch and /work/out can be written; the rest, /work \
         included, is read-only.\n\n\
         node, bun and deno run the code as an ES module, with top-level await, from /work/run. \
         All three take TypeScript: Node only of erasable syntax (no enums or namespaces), bun \
         and Deno whole. Deno runs with every permission, and only what is cached: import \
         npm: and jsr: packages, not URLs.\n\n\
         /work/in holds the conversation's files, read-only: those the user attached, the \
         pictures made for it, the files downloaded with {DOWNLOAD_TOOL}, and the files code \
         wrote in earlier answers. The message each came with names it there, as \"(In \
         /work/in: photo.png.)\". The git repositories cloned with {CLONE_TOOL} are in \
         /work/in/repos.\n\n\
         The packages installed with {INSTALL_TOOL} are read-only in /work/node_modules (node \
         and bun find them from code anywhere in /work), /work/python-packages (on Python's \
         path, before the sandbox's own) and /work/deno (Deno's cache), as soon as they are \
         installed.\n\n\
         Two folders keep what you write, and they are for different things:\n\
         - /work/out is for the user: every file there is attached to your reply for them to \
         download, so write only the results they asked for there. This answer's later runs \
         find them there, and later answers in /work/in. At most {max_files} files, {out_mb} MB \
         in all.\n\
         - /work/scratch is yours: intermediate files, crops and inputs for a workflow, the \
         steps of a batch, notes. The user isn't given them. They stay in /work/scratch for \
         this conversation's later answers too, until you remove them. {scratch_mb} MB, in the \
         sandbox's memory.\n\
         When in doubt, write to /work/scratch, and copy what the user should get to /work/out \
         at the end.\n\n\
         The sandbox has:\n{inventory}"
    );
    json!({
        "type": "function",
        "function": {
            "name": RUN_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "language": {"type": "string", "enum": ["python", "bash", "node", "bun", "deno"], "description": "what runs the code: Python, bash, or JavaScript and TypeScript with Node, bun or Deno"},
                    "code": {"type": "string", "description": "the program to run, whole"},
                    "fresh": {"type": "boolean", "description": "true to run it in a new sandbox, without what this answer's earlier runs left but the files in /work/out; false when left out"},
                },
                "required": ["language", "code"],
            },
        },
    })
}

/// What the model is told of the run tool, and the tools beside it that bring it files.
fn run_system() -> String {
    format!(
        "You can run code in a sandbox with the {RUN_TOOL} tool: Python, JavaScript or \
         TypeScript (with Node, bun or Deno), or a bash script, with no network. Use it to read \
         the files the user attached (a picture's metadata, a spreadsheet, a PDF's tables), to \
         calculate exactly, to convert files, or to check code, rather than guessing. The user sees the code you run and what it prints, and gets the \
         files you write to /work/out; keep your own working files in /work/scratch. Don't use \
         it for what you can answer directly. The \
         sandbox has no network, so code can't fetch anything itself: to read a public git \
         repository's code, clone it with {CLONE_TOOL}; to use packages the sandbox lacks, \
         install them with {INSTALL_TOOL}; and to work with a file from the web, download it \
         with {DOWNLOAD_TOOL}, then read it in /work/in."
    )
}
