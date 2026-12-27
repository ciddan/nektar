-- Version 24: LoRAs put into ComfyUI.
--
-- `comfy`: the path of a checkpoint's copy among ComfyUI's LoRAs, as LoraManager writes it, once
-- it was saved there.
ALTER TABLE training_files ADD COLUMN comfy TEXT;
