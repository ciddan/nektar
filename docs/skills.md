# Skills

A system prompt applies to a whole chat; a skill applies when a message calls for it. Each skill
has a name, a description of when to use it, and instructions. Every request tells the model
each skill's name and description, about a line each, and gives it a `use_skill` tool. When a
message fits a skill, the model calls the tool with its name and gets the instructions back,
then answers following them. A dozen long skills cost little until one is used. The model is
told that a skill is instructions for it to follow itself, not a service to send work to, and
that a skill's files are named when it's loaded: a skill that names another tells it to load
that one too.

A skill says how to do something. What the model should know about the things you work with (a
character's look, a project's notes) belongs in a [document](documents.md), which it searches
and reads when a request needs it; a skill can say how a type of document is laid out and how
to use it.

The reply says which skill it used, and whether the model or you chose it. To choose one
yourself, which suits a small model that chooses poorly, pick it under "Skill for this message"
in the message box's **+** menu, or type its [shortcut](#shortcuts); it applies to that message.

A loaded skill stays with the conversation: later turns are sent the call that loaded it and
its instructions, as they were then, before the reply that followed them. When the older
messages are summarized, the skills loaded in them go into the system prompt after the
summary. The model needs to handle tool calls, as it does for web search.

When you change a skill the conversation has loaded (its instructions, or its files), the next
turn gives it to the model again, as if it had loaded it anew, saying it changed and to follow
these instructions in place of the earlier ones. From then on its files are the new ones.

## Shortcuts

A skill can have a shortcut, set in its **Shortcut** field in the library: `us` for an upscaling
skill. Typing `/` and the start of a shortcut or of a word of a skill's name in the message box
lists the skills that match, above the caret: those a shortcut or word starts with the typed
letters first, then those with them inside. Choosing one chooses the skill for the message, as
the **+** menu does (choosing the chosen one again lets it go), and takes the `/us` out of the
message.

Some of the **+** menu's items have shortcuts too, which Settings → General changes or clears:
`/web` turns web search on or off, `/image` attaches a picture (to a model that reads them) and
`/doc` a document. The list shows only what the menu offers now; a check marks what is chosen.

The list works as the emoji list does, which `:` and the start of a shortcode opens (`:sm`
lists 😃 `:smiley:`, 😄 `:smile:`…; GitHub's names, in Unicode's order). Up and Down move
through it, Enter or Tab chooses, Escape closes it for that word, a click chooses. Either opens
only at a word of its own, at the start of a line or after a space: `12:30`, `http://`, `and/or`
open nothing. Shortcodes are in lower case, so `:D` and `:P` stay as they are.

A shortcut is one word of up to 32 letters, digits, `-` and `_`, starting with a letter or a
digit, kept in lower case. No two skills or menu items have the same one: a shortcut another
has is refused, saying whose it is. The server keeps the shortcuts apart from the skills
(`/store/aliases`): they are yours, not the skill's, so a skill's export leaves its shortcut
out, and an imported skill comes in without one. A skill that comes with Nektar can have one
too, and a deleted skill's goes with it.

## Offered to apps

Other programs, such as Loom, run a skill's ComfyUI workflows through Nektar
([Routes for other apps](apps.md)), each with a key made in Settings → Apps. An app sees and runs
only the skills offered to it: tick it under **Offered to apps** in the skill's editor, which
lists the apps there are. That doesn't keep the skill from the chat's model; **Only when I choose
it** does, and a skill with both is the app's alone. Which apps a skill is offered to is yours,
like its shortcut: its export leaves them out.

## Documents a skill describes

A skill can describe one type of [document](documents.md), in its **Documents it describes**
field: `recipe`, `character_bible`. Its instructions then say how such a document is laid out
and written. With the skill loaded, the model may propose documents of that type, for you to
approve ([documents.md](documents.md#proposals)); the list of skills it is given says which
type each describes. A type has one skill: a second is refused, and an imported skill whose type
another skill has comes in without it.

**Only when I choose it** keeps a skill from the model: it isn't in the list the model is
given, nor can the model load it. You choose it for a message in the **+** menu, as any other.
A skill for writing documents you'd rather the model touched only when asked is one.

The model is told which skill writes each type: with a skill it can load, to load it and
propose; with one only you choose, that it can't change those documents now, and to ask you to
choose the skill if you want it to.

An example comes with Nektar: **Character bibles**, in
[`skills/examples/character-bibles-skill.zip`](../skills/examples/character-bibles-skill.zip),
made from the folder beside it. Import it and it is your own skill, to change as you like. It
describes `character_bible` documents (a character's look, outfits, story, and how to prompt for
them with their LoRA: base model, trigger words, a tag block, rules, LoRA strength) and is
marked **Only when I choose it**. Choose it for a message and ask for a character's bible:
the model reads the LoRA's notes with `find_loras` (with your skill that makes pictures
loaded) and proposes the bible for you to approve.

## Files

A skill can carry files: a list of names to choose from, a template, a ComfyUI workflow. Add
them with **Add file** under the skill's instructions, or drop them there; up to 10, 16 MB each
and 32 MB in all. Each file has its own description, which says what it is and how to use it.
The model reads it with the skill's instructions, so this is the place for anything the file's
contents don't say.

A file's new version keeps its name and description: upload it with the file's **Replace**
button, whatever it is called, or add or drop a file of the same name. A conversation that
loaded the skill gets the new version on its next turn.

When the model loads the skill, it is told each file's name, type, size and description. It can
read a text file with `read_skill_file` (up to 12,000 characters of it), and code it runs in the
[sandbox](sandbox.md) finds the files in `/work/in/skills/<skill>/`. A file stays as long as a
skill carries it, and a reply keeps the files of the skills it loaded.

## Exporting and importing a skill

The download button in a skill's row in the library saves the skill as one zip file, named after
it: `image-prompts-skill.zip`. Edits still being saved go in first. The zip holds:

- `skill.json`: the skill's id, name, description (`description`), instructions
  (`instructions`) and last edit (`updated`, in milliseconds since 1970), the type of document
  it describes (`document_type`) and `"manual": true` when only you choose it, each only when
  set (not its [shortcut](#shortcuts), nor the apps it's offered to, which are yours), and
  each file's name,
  where it is in the zip (`path`), description, type (`mime`), size in bytes and SHA-256 hash.
  `"format": "nektar-skill"` and `"version": 1` say what it is, so an import can read it.
- `files/`: the files the skill carries, as they were added, in its order. They aren't
  compressed.

A file's name in the zip is made safe to unzip on any system. Control characters and those
Windows refuses (`\ / : * ? " < > |`) become `_`. So does a leading dot, and trailing dots and
spaces become one `_`. A name Windows keeps for a device (`CON`, `NUL`, `COM1`…) gets a `_` in
front. When two names come out the same, case aside, the later one gets a number: `a:b.txt` and
`a?b.txt` are `files/a_b.txt` and `files/a_b (2).txt`. `skill.json` keeps each file's own name
beside its path.

The upload button beside **New skill** (**Import**, in an empty library) adds the skill a zip
file holds as a new skill, with its files, beside any it was exported from. It gets its own
id, and the time of the import as its last edit. A name another skill has gets " (imported)"
after it, then " (imported 2)". Each file keeps the name `skill.json` gives it, not its path in
the zip.

Nektar refuses, saying why:

- a file that isn't a zip, or a damaged one;
- a zip without `skill.json`, or whose `skill.json` isn't a Nektar skill's or misses a field;
- a skill exported by a newer Nektar (a higher `version`);
- a file `skill.json` names that the zip doesn't hold, or whose bytes don't match its `sha256`;
- files a skill can't carry: more than 10, too large, a name with a slash, two of one name.

Nektar reads only zips whose files are stored as they are, as its exports are. A zip made again
with a tool that compresses its files (a file manager's "Compress", or `zip` without `-0`) is
refused; `zip -0 -r skill.zip skill.json files` makes one Nektar reads. A file's `mime` and
`sha256` may be left out of `skill.json`: the file is then taken as it is.

## Skills that come with Nektar

Some skills come with Nektar: they're listed first in the library, marked **Built-in**, and are
updated with each version of Nektar. They can't be changed or deleted, but they can be turned
off with the switch in the editor, so the model is no longer offered them; the setting is kept
(`skillsOff`, by id). **Duplicate** makes a copy of your own, with its files, to change; an
export imported again is one too. Their sources are in `skills/` in the repository, compiled
into the server; their files are kept in `builtin-skills/` in the data folder, by hash.
`NEKTAR_BUILTIN_SKILLS=0` lists none, as the tests do.

**Skill authoring** writes a new skill, or changes one you have, and delivers it as a zip you
add with Import: the model never adds a skill to the library itself, so you read it first. It
needs the sandbox (Settings → Running code), where it writes the skill's instructions and files
and runs `package_skill.py`, which checks the skill as Import would and writes the zip to the
answer's files. For a skill that runs a ComfyUI workflow it reads `comfyui.md`, which says how
node titles name the workflow's slots, and looks each node up with `comfy_nodes`.

## Pictures with ComfyUI

A ComfyUI workflow a skill carries lets the model make pictures. Nektar needs ComfyUI's address
(Settings → ComfyUI; see [ComfyUI on the same GPU](comfyui.md)), and the workflow in the form
ComfyUI runs: **Workflow → Export (API)** in ComfyUI's editor.

The model sets values in slots, which you name in node titles:

- `@prompt` in a node's title is the slot `prompt`: the node's input of that name, or its only
  input that takes a value (as a Text Multiline's `text`).
- `@ratio=aspect_ratio` names the input when the slot's name isn't one: `CoStar Resolution Calc
  @megapixel @aspect_ratio` gives the model two slots on one node.
- The same name on two nodes sets both.
- `@*` makes a slot of each of the node's inputs that takes a value, under the input's own
  name: `Optical Realism @*` opens every setting of that node. Other marks on the node come
  first, so `@* @haze=haze_strength` renames one and opens the rest. A name `@*` gives that
  another node's slot also has isn't joined to it: the workflow is refused until one of the two
  is named with `@name=input`.
- `@output` isn't a slot: it marks the node whose pictures are the result, in a workflow that
  previews them rather than saving them (below).

Name nodes, not widgets: a widget's label isn't in the API export. An input another node feeds
can't be a slot. Under the file, the skill editor says what Nektar made of it, as ComfyUI's
nodes say: `ComfyUI workflow: prompt (text), aspect_ratio (one of 1:1 (Perfect Square), …),
seed (whole number, 0 to …)`, or why it can't run. The model is told the same.

With such a workflow, the model gets a `generate_image` tool: the skill, the file, and a value
for each slot it sets. Slots left out keep the workflow's values. Nektar checks each value
against what ComfyUI's node takes (a choice can be given by its start, "4:3" for "4:3 (Classic
Landscape)", and a file of a list by its name alone, without folder or extension, "jane_v1" for
"characters/jane_v1.safetensors"), and against its own limits: at most 4 pictures a run, 4
megapixels where a node has a width and a height in the file, 4,000 characters of text, and 10
minutes a run, its wait in ComfyUI's queue included (Settings → ComfyUI's "Time a workflow run
may take", 1 to 240). An answer may run workflows 4 times by default: Settings → ComfyUI's
"Workflow runs in one answer" sets it, up to 100, for a batch of pictures to upscale, say. A
seed of -1 is a random one. A size another node works out, as a megapixel slot does, is the
workflow's to limit, and the skill's instructions to keep in bounds.

### LoRAs

`@loras` on LoraManager's Lora Stacker or Lora Loader lets the model choose LoRAs: those you put
in the node's list, and any other LoRA ComfyUI has for the workflow's base model. Add to the list
the ones the model should know of, and switch off those it shouldn't use unasked: the export
keeps them, off. The model is told their names, and switches on the ones it wants, each at a
strength: `{"film_grain_v2": 0.6}`, or `<lora:film_grain_v2:0.6>`. The rest go off, `{}`
switches all of them off, and leaving the slot out keeps the list as exported. A LoRA the list
doesn't have goes on the end of it, on.

The model finds the others with a `find_loras` tool, which it has whenever it has
`generate_image`. It searches LoraManager's list by name, title and tags, a word a little off
included, and answers each LoRA's name for the slot, its base model, folder, trigger words, tags,
usage tips and your notes from LoraManager. A search answers at most 20. With `names_only`, it answers
only the names of the LoRAs the slot takes, up to 200, sorted by name (or by how well they match
the words given), for the model to see what there is before it searches for a few. The names come
from the list Nektar keeps (below), not from a search of LoraManager's. An answer has 2 more rounds of
calls to search in; Settings → ComfyUI's "Rounds to search LoRAs in" sets how many.

Only LoRAs of the workflow's base model are found and taken, as an SDXL LoRA on Krea 2 fails or
makes noise. Nektar learns the base model from LoraManager, by the LoRAs the list names. A
workflow whose list names none says it in a line of the file's description:

```
Base model: Krea 2
```

as LoraManager spells it (one line each, for more than one). The line wins over the list's
LoRAs. A LoRA whose base model LoraManager doesn't know, or that you exclude there, is never
found or taken. With no base model to go by, the slot takes only its own list, and the model is
told why. Without LoraManager's list (an older LoraManager, say), `find_loras` searches the names
of the LoRA files ComfyUI has, and says it couldn't tell which fit; any of them is taken.

Nektar keeps ComfyUI's and LoraManager's lists for 10 minutes, but `find_loras` always asks
LoraManager. A LoRA you add in ComfyUI, or [save there from a training](training.md#into-comfyui),
is found and taken at once: a name Nektar doesn't know
has it ask both lists again before refusing.

Nektar refuses a name it doesn't take, with the closest names it does; a strength past -5 or 5
(slider LoRAs go well past 1); and a workflow whose list names a LoRA ComfyUI doesn't have.

The file's description is where the model learns what each LoRA is for and the strengths that
suit it. Trigger words depend on the workflow: with LoraManager's TriggerWord Toggle fed by the
stacker and joined to the prompt, ComfyUI adds the words of the LoRAs that are on as it runs.
Export such a workflow with every LoRA off, or the toggle keeps the words it saved and adds them
when the model switches all LoRAs off. Without the toggle, the model is told to put a LoRA's
words in the prompt: `find_loras` gives them, and the description should give those of the
list's own.

### ComfyUI's nodes

With ComfyUI set, an answer that has the skills' tools or the sandbox's also has `comfy_nodes`,
which reads ComfyUI's own `/object_info`. With `search`, it lists the nodes whose class name,
display name, category or package (a custom node's repository) have every word, at most 50; with
none, the categories and how many nodes each has. With `node`, a class name, it gives that
node's inputs in ComfyUI's order, each with its type, choices (the first 50), range, step,
default and tooltip, and its outputs. The model uses it to see whether a custom node is
installed and what each input takes, as when it writes a skill for a workflow you made: what an
`@*` slot may be set to is there. It never gives the whole list, which is megabytes. An answer has 10
more rounds of calls for it; Settings → ComfyUI's "Rounds to look up nodes in" sets how many.

### Pictures from the chat

`@image` on a Load Image node makes a slot that takes a picture from the conversation: one the
user attached, one a workflow made, or one the model's code wrote (a PNG, JPEG or WebP; see [the
sandbox](sandbox.md)), so code can crop or resize a picture before a workflow gets it. A picture in
the code's scratch folder is given by its path, as `/work/scratch/crop.png`: it isn't one of the
chat's pictures, and the user isn't given it. One in `/work/out` is given by its file name. Each picture has a label from its hash, as `picture
3f9a2c`, which the model sees beside the user's pictures and with the pictures it made, also in
later turns, with its size in pixels where Nektar can read it (JPEG, PNG, WebP and AVIF):
`picture 3f9a2c (1280×960)`. The model gives a slot the label, or the file name of a picture a workflow made or code wrote
(code that writes a name again means its latest picture);
Nektar uploads that picture to ComfyUI's input folder, into `nektar/`, and the node loads it from
there. A workflow can have several such slots, a picture for each. Nektar refuses a label the
chat doesn't have.

The page shrinks a picture the user attaches to at most 1280 pixels on its longer side before
sending it, and that copy is the one a workflow gets: upscaling or editing a larger photograph
starts from 1280 pixels. Where code can run, it finds the user's original in `/work/in`, and a
picture it writes from that goes to a workflow at its own size.

A picture slot the model leaves out is bypassed, as in ComfyUI's editor: its node is taken out,
and an input that took its picture is dropped where ComfyUI lists the input as optional (in
`/object_info`). A node that took the picture as a required input goes too when it has no other
connection, as one that only scales the picture; one that has others stays, and Nektar refuses
the run, naming the node, rather than send ComfyUI a graph that would fail. So a second
reference picture works when it reaches the rest of the workflow by an optional input; say in the
file's description when to leave it out.

The user's pictures go as the page attached them, at most 1280 pixels wide; a made picture goes
as ComfyUI saved it. The page attaches pictures for a model that reads them.

The reply shows each run as a step: queued and how many are ahead, then the node ComfyUI is on
and its steps, and the time. It opens to the slots as set, seed included. The pictures come with
the reply, to enlarge and to save as ComfyUI made them, its workflow inside. Stop takes the job
off ComfyUI's queue, or stops it if it is running. A model that reads pictures is shown them,
and can judge them and try again.

While ComfyUI samples, the step shows its newest preview of the picture. A workflow with KJNodes'
Model Preview Override (`ModelPreviewOverrideKJ`) gives that node's previews, which can be sharp
with a tiny VAE from `models/vae_approx` (for Krea 2, TAE-Krea-2); with `suppress_default_preview`
on, the node stops ComfyUI's own while it works. Any other workflow gives ComfyUI's: Nektar asks
for them with each job (`preview_method` in the prompt's `extra_data`), as Settings → ComfyUI's
"Previews" says. The tiny VAE's (`taesd`, the default) are sharp where ComfyUI has one for the
model in `models/vae_approx`, and fall back to rough ones (`latent2rgb`) where it hasn't. "As
ComfyUI starts" asks for nothing, which leaves them to its `--preview-method`: none unless set.
The previews go to the pages following the reply, not into the conversation.

Nektar takes the pictures ComfyUI reports as saved: a Save Image node's, or a saver that shows
what it saved (Image Saver Simple with `show_preview` on). A workflow that saves none can end in
a Preview Image node instead, so nothing is left in ComfyUI's output folder: a preview goes to
its temp folder, which ComfyUI empties when it starts. Then Nektar takes the pictures of the
nodes marked `@output` (`Preview Image @output`), else those of the one preview node furthest
along the graph, with a warning in the log when there are several, since ComfyUI doesn't say
which ran last. A saved picture always comes first: one Save Image node in the workflow and the
previews aren't taken. When ComfyUI
and llama.cpp hand the GPU over, the chat's model leaves the card while ComfyUI works and comes
back for the answer. Chats other programs send to `/v1/chat/completions` don't get the tool.

### Pictures made in the background

When ComfyUI shares the GPU side by side with the chat model (Settings → ComfyUI), a picture
doesn't hold up the chat. The model's call answers at once: the picture is queued, and the model
isn't to describe what it hasn't seen. The reply ends, and you can write again while ComfyUI
works. The step says "in the background" and has a Stop of its own; it keeps showing the node,
the steps and the preview after the reply is written. A line above the message box counts the
pictures being made (click it to go to the step), and the sidebar marks the chat with a picture.

When the picture is done, it goes with the reply that asked for it, and a note says so at the end
of the branch that reply was written on, even if you have gone to another branch since. Nektar
reads the note as a message from Nektar, not from you. For a model that reads pictures, Nektar
then looks at them on its own and says briefly how they came out; it doesn't make others in that
reply. If a reply is being written when the picture lands, in any chat, the look waits for it to
end, and the line above the message box offers to skip the look: the note goes in without it. A
picture that couldn't be made, or that you stopped, gets a note and no look. A chat that gets a
note or a look while you aren't in it is marked unread until you open it.

The model is told that its pictures are made in the background, show themselves with its reply,
and come back to it in the note. It waits for a picture in its reply only when the reply can't
go on without it (to make the next picture from it, or to hand it to another workflow): its call
sets `wait`, and the step says "waited". When ComfyUI and llama.cpp hand the GPU over, every
picture is made in the reply, as before, and the model isn't offered `wait`. Up to 4 pictures
can be in the making in a chat at once (Settings → ComfyUI's "Runs in the background at once",
up to 50). If Nektar stops while one is being made, the step shows it failed.
