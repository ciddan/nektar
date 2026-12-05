from nektar.pull_progress import MIB, PullProgress


TAG = "llama3.2:3b"


def test_progress_counts_the_cli_plan_and_keeps_unknown_totals_indeterminate(tmp_path):
    models = tmp_path / "Llama-3.2-3B-NPU2"
    models.mkdir()
    (models / "config.json").write_text("{}")
    weights = models / "weights.bin.part"
    with weights.open("wb") as file:
        file.truncate(MIB)
    progress = PullProgress(tmp_path, (TAG,))
    progress.accept(f"[FLM]  Model: {TAG}")
    progress.accept(f"[FLM]  Name: {models.name}")
    progress.accept("[FLM]  Downloading 1/2: weights.bin")
    assert progress.measure() == (MIB, None)

    progress.accept("[FLM]  Files to download (2.50 MB):")
    progress.accept("  - weights.bin (2.00 MB)")
    progress.accept("  - tokenizer.json (0.50 MB)")
    assert progress.measure() == (MIB, 5 * MIB // 2)
