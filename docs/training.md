# Training LoRAs on RunPod

Nektar can rent a GPU from [RunPod](https://www.runpod.io) to train LoRAs on, with
[Ostris' AI Toolkit](https://github.com/ostris/ai-toolkit). You ask for it in a chat, and approve what
it may cost. The checkpoints and sample pictures are fetched as they are made, for you to choose
from in the chat.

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
at_once = 10                       # how many trainings a pod is given at once; the others wait
                                   # in Nektar. 20 GB of volume disk hold what some 18 make
in_chats = true                    # a chat's model may ask to train
checkpoint_notes = true            # a chat is told of each checkpoint, and its model answers
lora_folder = "krea 2/characters"  # where in ComfyUI's LoRAs trained ones go, unless you say
                                   # otherwise; absent: right in its LoRAs folder
```

The GPUs offered are NVIDIA's in RunPod's Secure Cloud, with the hourly price and how many are free
on machines with CUDA 13 or newer, which AI Toolkit's image needs. The Community Cloud is never
used.

## In a chat

With RunPod set up and [running code](sandbox.md) on, the model has these tools:

- `train_loras` asks to train one LoRA or more, each from a zip (see [below](#the-trainings)) that it
  wrote in the sandbox or that you attached, with settings to change in the configs. The zips are
  checked first, and the model is told all that is wrong with them.
- `training_status` says how the trainings and the pod are doing.
- `training_samples` gets the sample pictures a training has made so far, while it still goes on too:
  the latest, or those of the steps and the prompt you ask for. They are shown in the reply, the
  model's code finds them in `/work/in`, and a model that reads pictures sees them, as many as
  "Pictures the model looks at" in Settings → Running code allows.
- `stop_training` stops one, or ends the pod. What was made by then is fetched first.
- `save_lora`, with ComfyUI set, puts a checkpoint into it: see [Into ComfyUI](#into-comfyui).

They give an answer 4 more rounds of calls: Settings → RunPod's "Rounds to ask for trainings in" sets
how many.

**Only you spend money.** What the model asks for waits on a card under its reply, with the pictures
and steps of each, what was changed in the configs, and the hourly price. You choose the GPU and the
most the pod may cost, and see how long it can run for that. Once a training has run on a GPU, the
card also says [what these are likely to take and cost](#what-it-is-likely-to-cost). Neither the
model nor an app can approve it.

One approval is for one pod. What is asked for later, in any chat, joins the pod that runs without
asking again, unless it would then likely cost more than you approved: then its card asks for a
higher cap. The cap can be raised on the card and in Settings at any time while the pod is there.

AI Toolkit has up to 10 trainings at a time: the one that runs, and those next in its queue, which it
goes on with while Nektar is off. More than that are **in line** in Nektar, and aren't on AI Toolkit's
page yet: each is sent when one before it is over. "Trainings on a pod at once" in Settings changes how
many, for the pod there is too.

The call answers at once, and the chat goes on. Notes come in it later, and mark it unread:

- **The pod is up**, with AI Toolkit's address and password. The model tells you both. The note and
  the card show them too, from Nektar itself, as a model can copy a password wrong. A pod that takes
  a slow one's place has another password, and a note of its own. The password is then in the chat
  and what you export of it, and the API the chat's model is behind has read it. It is for that pod
  alone.
- **A training is at a checkpoint**, once Nektar has fetched it and its sample pictures, which the
  note shows. The model says so, and goes no further by itself. Tell it beforehand what you want,
  as "stop it when the likeness is there" or "look at the samples at each checkpoint", and it can
  look at them and stop that training there; or say so when you see them. The note says how long the
  training still takes and what that costs, which is what stopping it saves, and the model is told
  that of all there is to train as well. What was made by then is
  kept, but a stopped training can't go on. When several checkpoints came since the last look, only
  the latest is told of, and the last one comes with the note that the training is done. Each note
  is an answer of the model's: "Tell the chat at each checkpoint" in Settings turns them off.
- **A training is done**, with [what it made](#what-a-training-made), was stopped, or failed. When it failed the model is given the end of its
  log, and says what went wrong. It starts nothing by itself.
- **The pod is about to reach its cap** before all is trained: when that is first seen, and again two
  hours before, with a button to raise it.
- **The pod is stopped with files on it** that Nektar couldn't fetch, for you to say what becomes of
  them.
- **The pod is over**, with why, what it cost, what still waits for another, and what was lost with
  it, if anything was.

A note waits until no reply is being written, and through a restart of Nektar.

## The pod

A pod is only rented when you approve it: the GPUs, each at no more than the price you saw, and the
most it may cost in all. One is rented at a time.

The times below are the defaults, which [Limits](#limits) in Settings change.

- **Starting.** The GPUs are asked for in order, and for ten minutes when none is free. A pod has
  five minutes to have AI Toolkit up and the base model downloaded, which its first training
  starts. It gets up to ten when the
  download will be done by then. One that is too slow is terminated, and another rented under the
  same approval, in another data center where there is one: three pods at most.
- **Ending.** A pod is terminated when it has had nothing to train for the idle minutes, five
  minutes before its cost reaches the cap, or when you end it on the card or in Settings. It also
  ends when every training on it failed, and when AI Toolkit hasn't answered for half an hour.
  Terminating deletes the pod's volume disk too, so what was trained is fetched first, for an hour
  at most. Near the cap, the training that runs is asked for one more checkpoint. Nektar goes on
  terminating the pod until RunPod no longer has it, and says so in Settings meanwhile.
- **With Nektar off.** RunPod stops a pod by itself two hours after its trainings should be done,
  or three hours from now while their speed isn't known, and never later than when the cap is
  reached. Nektar moves that time on as it goes. Nektar takes its pod up again when it is back. If
  RunPod stopped it, what was trained is still on its volume disk: Nektar starts it again once,
  within the cap, fetches that, and terminates it. When that doesn't work, or the cap doesn't pay
  for it, the pod stays stopped, at some $0.13 a day for its disk, until you choose on its card:
  start it again, for at most the amount on the button, or end it without the files.
- **AI Toolkit's own page.** Settings links to it while there is a pod, with the password Nektar
  chose for that pod alone. Trainings started there by hand aren't Nektar's: a pod with only those
  counts as idle.
- **What it has cost** is reckoned from the hourly price. RunPod's own bill is the one that counts.

Nektar only ends pods it made. Settings names a pod called `nektar-…` that it doesn't know, for you
to look at. The API key can't be replaced by another account's, or forgotten, while a pod is left
that it takes to end.

### What it is likely to cost

Nektar reckons it, not the model, and again each time it looks at the pod, every ten seconds:

- **A step** takes what those of the training that runs have, from its first step on, with the
  samples and checkpoints made between them. Its first minute of steps says too little: until then
  it is the training before it on that pod, or else the latest ones on that GPU, that say.
- **Loading** comes before the first step, and is counted once for each training yet to load. The
  first on a pod takes longer, as it downloads the base model. Until another has loaded, that is
  what each is reckoned to take, so the first estimates are rather too high than too low.
- **The cost** is what the pod has cost so far, and the time for all that is left at its hourly
  price, with five minutes to end it. What you stop is no longer counted.

By this Nektar tells whether more trainings fit under what you approved, and when to say that the cap
comes too early. `training_status` gives the model the time and the cost for all there is to train.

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
More can be added while it runs. The pod is given as many at once as Settings says. When a pod goes
before a training is done, that one starts again from the beginning on the next pod, and what it had
made stays beside what it makes then. A training
without a step, or a new word from AI Toolkit, for half an hour ([a limit](#limits)) is stopped, and has failed.

## Limits

"Limits" on the RunPod card in Settings, under `[runpod]` in the config file. They are read at each
look at the pod, so a change holds for the pod there is too. A training is checked against those
there are when it is asked for. While the config file can't be read, as with a mistake typed into
it, the pod goes by the limits as they were last read, never by the defaults. If Nektar started
with the file like that, it has none to go by: the pod is left as it is, as while Nektar is off,
and the rental says why, until the file can be read.

| Key | What | Default | Bounds |
|---|---|---|---|
| `gpu_wait_minutes` | how long an approval waits for a GPU to be free | 10 | 1–1440 |
| `judged_minutes` | when a new pod is given up if it won't be ready in time | 5 | 1–120 |
| `ready_minutes` | the longest a new pod gets to be ready | 10 | 1–120 |
| `pods_tried` | the pods tried for one approval | 3 | 1–10 |
| `stuck_minutes` | when a training without progress, or a pod where AI Toolkit doesn't answer, is given up | 30 | 5–720 |
| `fetch_minutes` | the time to fetch files from a pod that ends | 60 | 10–720 |
| `cap_notice_hours` | how long before the cap the chats are told again | 2 | 1–48 |
| `off_minutes` | with Nektar off, how long after all should be trained RunPod stops the pod | 120 | 30–1440 |
| `off_unknown_minutes` | the same, from Nektar's last look, while the speed isn't known: at least 30 more than `ready_minutes` | 180 | 60–1440 |
| `trainings_asked` | the trainings in one request | 20 | 1–100 |
| `file_mb` | a file of a training set, in MB | 50 | 1–95 |
| `set_mb` | a training set in all, in MB | 500 | 1–2000 |

A set attached to a chat is an upload like any other, which is at most 100 MB whatever `set_mb` says.
One the model's code writes isn't held to that.

## What a training made

Each checkpoint and each sample picture is fetched once it is whole on the pod, while the training
goes on. When all of a training is here, its folder and its set are deleted from the pod, whose
volume disk is small. A checkpoint that was cut short, as when its training was stopped while it was
written, is left out. AI Toolkit's `optimizer.pt`, which training could go on from, is only fetched
when you asked for it: the model sets `keep_optimizer` for that training.

The note that a training is done shows its checkpoints side by side, those from before the training
first, with the same prompt in the same row. A picture opens larger, and each LoRA can be saved.
Tick the checkpoints to keep, and delete the others with their pictures: there is no other copy, so
you are asked once more. The same is behind **Files** at each training, on its card and in Settings
under RunPod, which lists every training with files left.

They are in the data folder, under `trainings/<id>/run-<n>/`, by AI Toolkit's names. Nothing is
deleted by itself. Settings' disk use counts them as "Trained LoRAs".

## Into ComfyUI

With ComfyUI's address in Settings, and [LoraManager](https://github.com/willmiao/ComfyUI-Lora-Manager)
in it, **Save to ComfyUI…** puts the checkpoints you ticked among its LoRAs, or the only one there is.
You choose:

- **the name** of each: the training's, with the step when there are several. One that is taken in
  that folder is said, and never written over
- **the preview**: the checkpoint's first sample, another of the training's, or none
- **the subfolder**: the one in Settings to begin with, any other that has LoRAs, or a new one

Nektar copies the LoRA and has LoraManager look for it, and tells LoraManager its base model, its
trigger word and the training it is from. A chat can make pictures with it at once: `find_loras`
finds it by its base model. A checkpoint that is there says "in ComfyUI", and **Change the
preview…** gives it another picture.

The folder is LoraManager's own, so it has to be on the machine Nektar runs on, where Nektar may
write. With ComfyUI elsewhere, save the LoRA and add it there yourself.

A chat's model does the same with `save_lora`, when you ask it to. It can only name a subfolder that
exists.
