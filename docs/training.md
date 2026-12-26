# Training LoRAs on RunPod

Nektar can rent a GPU from [RunPod](https://www.runpod.io) to train LoRAs on, with
[Ostris' AI Toolkit](https://github.com/ostris/ai-toolkit). So far only its setup is there, in
Settings under RunPod: the account's key, the pod template and the GPUs. Nothing is rented yet.

## Setting it up

1. **The Hugging Face token**, as a RunPod secret (RunPod → Secrets), named `HF_TOKEN`. Krea 2 Raw
   is gated: accept its terms on Hugging Face with the account the token is from. A token that can
   only read is enough. Nektar never has it.
2. **A pod template** (RunPod → My Templates):
   - the image `ostris/aitoolkit` at a version, such as `ostris/aitoolkit:0.14.8`, not `latest`:
     Nektar uses the routes of AI Toolkit's own page, which can change from one to the next
   - the HTTP port `8675`
   - a volume disk of 20 GB at `/workspace`, which keeps what was trained when a pod stops
   - the environment variable `HF_TOKEN` with the value `{{ RUNPOD_SECRET_HF_TOKEN }}`

   A network volume isn't needed: it ties the pods to one region.
3. **An API key** (RunPod → Settings → API Keys), restricted to what Nektar asks for: `pods:read`,
   `pods:write`, `catalog:read`, `templates:read` and `billing:read`.
4. In Nektar's Settings, under RunPod, the key and the template's id. The card then shows the
   account's balance, and says what the template lacks.

## The settings

They are kept in `[runpod]` in the config file, and the key in `runpod-api-key` beside it, which
only its owner can read. The page never sees the key.

```toml
[runpod]
template = "abc123"                # the pod template's id
gpus = ["NVIDIA RTX PRO 6000 Blackwell Server Edition"]  # RunPod's ids, the first one tried first;
                                   # absent: both RTX PRO 6000s
disk_gb = 80                       # the pod's own disk, for the models: some 36 GB for Krea 2 Raw
cap_usd = 50                       # what a pod may cost before Nektar asks
idle_minutes = 10                  # a pod with nothing to train ends after this long
```

The GPUs offered are NVIDIA's in RunPod's Secure Cloud, with the hourly price and how many are free
on machines with CUDA 13 or newer, which AI Toolkit's image needs. The Community Cloud is never
used.
