# A skill's ComfyUI workflow

## The format

The workflow must be ComfyUI's API export (Workflow → Export (API)): an object of nodes by id,
`{"12": {"class_type": "KSampler", "inputs": {...}, "_meta": {"title": "KSampler"}}, ...}`.
The editor's format, with `nodes` and `links`, can't run: ask the user for the API export.

## What each input takes

Look up a node with comfy_nodes (`node`: its `class_type`): each input's type, range, step,
default and choices. Use comfy_nodes `search` to check that a custom node the workflow needs is
installed. A custom node's repository, cloned with clone_repo, says what its settings do.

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
  `@name=input`.
- `@image` on a Load Image node: a picture from the chat, given by its label (`picture 3f9a2c`).
  Left out, the node is bypassed.
- `@loras` on LoraManager's Lora Stacker or Lora Loader: LoRAs to switch on, by name with a
  strength. A line `Base model: Krea 2` in the file's description says which LoRAs fit, when the
  node's list names none.
- An input another node feeds (a link, `["5", 0]`) can't be a slot.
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

## The workflow's description

What it does, each slot and what it does to the picture, the range comfy_nodes gave and values
that suit common requests ("a subtle look is grain_power 0.01 to 0.03"), and when a picture
slot may be left out.

## Limits

4 pictures a run, 4 megapixels each, 4,000 characters of text, 4 runs an answer, 10 minutes a
run.
