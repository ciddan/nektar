//! The base models Nektar knows more of than their name. A training on another goes as well: how far
//! its download is can't be told, and what LoraManager calls it is the user's to say.

/// A base model, by its Hugging Face repository.
pub struct BaseModel {
    pub repo: &'static str,
    /// its one file, which a pod has to download, and that file's size
    pub file: &'static str,
    pub bytes: u64,
    /// what LoraManager calls it
    pub in_lora_manager: &'static str,
}

const BASE_MODELS: [BaseModel; 1] = [BaseModel {
    repo: "krea/Krea-2-Raw",
    file: "raw.safetensors",
    bytes: 26_300_000_000,
    in_lora_manager: "Krea 2",
}];

pub fn base_model(repo: &str) -> Option<&'static BaseModel> {
    BASE_MODELS.iter().find(|model| model.repo == repo)
}
