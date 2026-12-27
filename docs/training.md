# Training LoRAs on RunPod

Nektar can rent a GPU from [RunPod](https://www.runpod.io) to train LoRAs on, with
[Ostris' AI Toolkit](https://github.com/ostris/ai-toolkit). So far its setup is there, in Settings
under RunPod, and the server can rent a pod, train on it and end it. Nothing on the page or in a
chat asks for that yet. **What was trained isn't fetched yet either: it is lost when the pod ends**,
unless you download it from AI Toolkit's own page first.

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

## The pod

A pod is only rented when you approve it: the GPUs, each at no more than the price you saw, and the
most it may cost in all. One is rented at a time.

- **Starting.** The GPUs are asked for in order, and for ten minutes when none is free. A pod has
  five minutes to have AI Toolkit up and the base model downloaded, which its first training
  starts. It gets up to ten when the
  download will be done by then. One that is too slow is terminated, and another rented under the
  same approval, in another data center where there is one: three pods at most.
- **Ending.** A pod is terminated when it has had nothing to train for the idle minutes, five
  minutes before its cost reaches the cap, or when you end it in Settings. Nektar goes on
  terminating it until RunPod no longer has it, and says so in Settings meanwhile. Terminating
  deletes the pod's volume disk too.
  It also ends when every training on it failed, and when AI Toolkit hasn't answered for half an
  hour.
- **With Nektar off.** RunPod stops a pod by itself two hours after its trainings should be done,
  or three hours from now while their speed isn't known, and never later than when the cap is
  reached. Nektar moves that time on as it goes. Nektar takes its pod up again when it is back. If
  RunPod stopped it, Nektar terminates it: a stopped pod's volume disk still costs a little.
- **AI Toolkit's own page.** Settings links to it while there is a pod, with the password Nektar
  chose for that pod alone. Trainings started there by hand aren't Nektar's: a pod with only those
  counts as idle.
- **What it has cost** is reckoned from the hourly price. RunPod's own bill is the one that counts.

Nektar only ends pods it made. Settings names a pod called `nektar-…` that it doesn't know, for you
to look at. The API key can't be replaced by another account's, or forgotten, while a pod is left
that it takes to end.

## The trainings

A training starts as a zip:

```text
ostris_config.yml   AI Toolkit's config
excluded/           pictures left out of the training
images/             the pictures, each with its caption: mira-01.jpg and mira-01.txt
```

Everything that can be checked is, before a pod is rented: that the config is one AI Toolkit can
train by, with no `<placeholder>` left in it; that each picture is one, and has a caption unless the
config has a `default_caption`; and that no two files get the same name on the pod, where anything
but letters, digits, `.` and `-` becomes `_`.

Settings in the config can be changed for all the trainings asked for or for one, each by its path
under `config.process[0]`, such as `train.steps` or `train.skip_first_sample`. AI Toolkit ignores a
setting it doesn't know, so one the config doesn't have is refused, with those most like it. The
training folder, the dataset's folder and uploading to Hugging Face are Nektar's to set.

Trainings wait in a queue of Nektar's own, and are trained one after another on the pod there is.
More can be added while it runs. The pod is given the one that runs and the next. When a pod goes
before a training is done, that one starts again from the beginning on the next pod. A training
without a step, or a new word from AI Toolkit, for half an hour is stopped, and has failed.
