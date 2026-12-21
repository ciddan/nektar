# A skill's ComfyUI workflow

## The format

The workflow must be ComfyUI's API export (Workflow → Export (API)): an object of nodes by id,
`{"12": {"class_type": "KSampler", "inputs": {...}, "_meta": {"title": "KSampler"}}, ...}`.
The editor's format, with `nodes` and `links`, can't run: ask the user for the API export.

## What each input takes

Look up a node with comfy_nodes (`node`: its `class_type`): each input's type, range, step,
default and choices. Use comfy_nodes `search` to check that a custom node the workflow needs is
installed. A custom node's repository, cloned with clone_repo, says what its settings do.

When the skill loads, Nektar tells the model each slot's type and range, and the choices of a
slot that takes one of a list (a LUT, a sampler), read from ComfyUI then; a list too long to give
whole is given as its count, and the model looks it up with comfy_nodes. So don't copy a list of
choices into a file: it's there already, and a copy goes stale when the user adds one. Where a
file names a choice, as a recipe does, write it exactly as ComfyUI has it, extension and all
(`Presetpro  - Portra 400.cube`, not "Portra 400"): Nektar refuses any other.

## Slots

The model sets only the inputs the node titles (`_meta.title`) name; the rest run as exported.
Choose a few: a prompt, a picture, a seed, a strength.

- `@prompt`: the slot `prompt`, the node's input of that name, or its only input that takes a
  value (as a Text Multiline's `text`).
- `@ratio=aspect_ratio`: the slot `ratio` sets the input `aspect_ratio`.
- One name on two nodes sets both.
- `@*`: a slot of each input of the node that takes a value, under the input's own name. Marks
  on the same node come first: `@* @haze=haze_strength` renames one and opens the rest. A name
  `@*` gives that another node's slot also has is refused: name one of them with
  `@name=input`. `@*` may be on several nodes: `Metric Depth to Relative @* @invert_depth=invert`
  and `Optical Realism @*` open both. (`@name=*` isn't a mark: the part after `=` is one input.)
- Name a slot so the model knows what it does: `@invert_depth=invert`, not a bare `invert`.
- `@image` on a Load Image node: a picture from the chat, given by its label (`picture 3f9a2c`),
  or a PNG, JPEG or WebP the model's code wrote to `/work/out`, by its file name. So a skill can
  have code crop or resize a picture first, and hand the result to the workflow.
  Left out, the node is bypassed.
- `@loras` on LoraManager's Lora Stacker or Lora Loader: LoRAs to switch on, by name with a
  strength. A line `Base model: Krea 2` in the file's description says which LoRAs fit, when the
  node's list names none.
- An input another node feeds (a link, `["5", 0]`) can't be a slot.
- `@output` isn't a slot: on a Preview Image node, it marks the pictures that are the result,
  in a workflow that previews them rather than saving them. A Save Image node's pictures come
  first, so a workflow that has one needs no mark.
- A seed of -1 is a random one. Nektar checks each value against what ComfyUI's node takes.

Tag titles with code, keeping the rest of the workflow as exported:

```python
import json
graph = json.load(open("/work/in/workflow.json"))
graph["12"]["_meta"]["title"] = "Optical Realism @*"
graph["7"]["_meta"]["title"] = "Load Image @image"
json.dump(graph, open("/tmp/optical/optical.json", "w"), indent=2)
```

Find a node by its `class_type`, not its id: ids differ between exports.

Every input the instructions have the model change must be a slot: the model can't change any
other input, or the titles, when it uses the skill. If a setting may need flipping (a depth map
the wrong way round), give it a slot and say when to flip it.

## The user's own workflow

Best: the user attaches its API export, and you tag it and build the skill around it. When they
want to swap in their own later, tell them, in your answer and in the workflow's description,
how:

1. In ComfyUI, put the slot marks in the node titles, the same ones as the default's, for
   example `Load Image @image` and `Optical Realism @*`.
2. Export it with Workflow → Export (API).
3. In the skill library, open the skill and click **Replace** beside the workflow's file. It
   keeps the file's name and description; the library shows the slots Nektar found in it.

The instructions then fit the new workflow as long as it has the same slots.

## The workflow's description

What it does, each slot and what it does to the picture, the range comfy_nodes gave and values
that suit common requests ("a subtle look is grain_power 0.01 to 0.03"), and when a picture
slot may be left out.

## Limits

4 pictures a run, 4 megapixels each, 4,000 characters of text, 4 runs an answer, 10 minutes a
run.
