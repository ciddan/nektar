//! A skill's ComfyUI workflow, filled in with the values its slots are given: by the model in a
//! chat (turns/tools/image.rs) or by another app (apps.rs). They differ in what they name a
//! picture by ([`Pictures`]); everything else is checked and set the same way.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::App;
use crate::comfy::{self, Filled, Kind, Others, Workflow};
use crate::turns::request::UsedFile;

/// A picture for a workflow's picture slot.
pub(crate) struct SlotPicture {
    /// what the filled workflow's values name it by, for whoever gave it
    pub(crate) named: String,
    /// its hash or its id: ComfyUI's input folder has it by the start of that
    pub(crate) id: String,
    /// the extension its file has there
    pub(crate) extension: &'static str,
    pub(crate) mime: String,
    pub(crate) bytes: Vec<u8>,
}

/// Where the pictures come from that a workflow's picture slots are given.
pub(crate) trait Pictures: Sync {
    /// The picture that `given`, the value of `slot`, names; or why there is none.
    fn picture(
        &self,
        slot: &str,
        given: &Value,
    ) -> impl Future<Output = Result<SlotPicture, String>> + Send;
}

/// The workflow in a skill's `file`, filled in with `values`; or why it can't be. Each picture
/// slot's picture is put in ComfyUI's input folder first; one left out is bypassed, as a Load
/// Image without a picture would fail the run.
pub(crate) async fn fill(
    app: &Arc<App>,
    base: &str,
    file: &UsedFile,
    values: &Map<String, Value>,
    pictures: &impl Pictures,
) -> Result<Filled, String> {
    let bytes = file_bytes(app, file).await?;
    let workflow = Workflow::read(&bytes)?;
    let (mut info, mut kinds) = slot_kinds(app, base, &workflow, file, values).await?;
    // a LoRA added in ComfyUI since its lists were kept isn't in them: they're asked again, once
    if !workflow.takes_loras(&kinds, values) {
        app.comfy.forget(base);
        (info, kinds) = slot_kinds(app, base, &workflow, file, values).await?;
    }
    let mut values = values.clone();
    let mut named = Vec::new();
    let mut left = Vec::new();
    for slot in workflow.picture_slots(&kinds) {
        let given = values
            .get(slot)
            .filter(|v| !v.is_null() && v.as_str() != Some(""));
        let Some(given) = given else {
            values.remove(slot);
            left.push(slot);
            continue;
        };
        let picture = pictures.picture(slot, given).await?;
        let (id, extension) = (&picture.id, picture.extension);
        let name = format!("{}.{extension}", &id[..16.min(id.len())]);
        let uploaded = app
            .comfy
            .upload(base, &name, &picture.mime, picture.bytes)
            .await?;
        values.insert(slot.to_owned(), json!(uploaded));
        named.push((slot.to_owned(), picture.named));
    }
    let mut filled = workflow.fill(&kinds, &values)?;
    workflow.leave_out(&mut filled.graph, &left, &info)?;
    // the values set name a picture as it was given, not as ComfyUI does
    for (slot, name) in named {
        filled.set.insert(slot, json!(name));
    }
    Ok(filled)
}

/// What ComfyUI says each of a workflow's slots takes, and what its nodes take. A slot of LoRAs
/// given a value may take others than its own: which, LoraManager says.
async fn slot_kinds(
    app: &Arc<App>,
    base: &str,
    workflow: &Workflow,
    file: &UsedFile,
    values: &Map<String, Value>,
) -> Result<(Arc<Value>, Vec<Kind>), String> {
    let info = app.comfy.object_info(base).await?;
    let mut kinds = workflow.kinds(&info)?;
    let sets_loras = workflow
        .lora_slots(&kinds)
        .iter()
        .any(|slot| values.contains_key(*slot));
    if sets_loras && let Some(nominated) = workflow.nominated_loras(&kinds) {
        let others = other_loras(app, base, &info, &file.description, &nominated).await;
        comfy::allow_loras(&mut kinds, &others);
    }
    Ok((info, kinds))
}

/// The LoRAs a workflow's slots take besides their own (`nominated`), as ComfyUI (`info`) and
/// LoraManager say: those of the base model its file's `description` names, or that its own are
/// for.
pub(crate) async fn other_loras(
    app: &Arc<App>,
    base: &str,
    info: &Value,
    description: &str,
    nominated: &[String],
) -> Others {
    let installed = comfy::installed_loras(info);
    let library = app.comfy.loras(base).await;
    let library = library
        .as_deref()
        .map(Vec::as_slice)
        .map_err(String::as_str);
    comfy::other_loras(installed.as_deref(), library, description, nominated)
}

/// A skill's file, as the store keeps it.
pub(crate) async fn file_bytes(app: &Arc<App>, file: &UsedFile) -> Result<Vec<u8>, String> {
    let gone = || format!("The file \"{}\" is no longer kept.", file.name);
    let path = app.store.attachment_path(&file.hash).ok_or_else(gone)?;
    tokio::fs::read(&path).await.map_err(|_| gone())
}
