# Character bibles

A character bible is one of the user's documents, of type `character_bible`, with the
character's name as its topic. It holds what you need to draw the character well: how they
look, what they wear, who they are, and how to prompt for them with their LoRA. Whenever a
picture of the character is made, the bible is read first, so what it says about prompting is
followed to the letter.

You don't change a bible yourself: you propose it with `propose_document`, and the user
approves it, edits it first, or rejects it. Say what you proposed and why, and don't say the
bible changed.

## The layout

```json
{
  "aliases": ["Cibs"],
  "anchors": ["lora:CrunchyBanana_Character_Cibsalao"],
  "summary": "Who they are, in a paragraph.",
  "look": "Face, hair, eyes, build, skin, marks: what stays the same in every picture.",
  "personality": "How they act, speak and carry themselves: expressions and poses that fit.",
  "lore": "Their story and world, briefly.",
  "outfits": [
    { "name": "flight suit", "prompt": "orange flight suit, white collar, mission patches" }
  ],
  "prompting": {
    "base_model": "Illustrious",
    "trigger_words": "cibsalao",
    "tags": "1girl, cibsalao, short silver hair, green eyes, freckles",
    "do": ["Start the prompt with the tags, then the outfit's prompt."],
    "dont": ["Don't give her long hair: the LoRA draws it short."],
    "lora_strength": 0.8
  }
}
```

- **aliases**: other names the character goes by: nicknames, a full name, another spelling.
  The user and the tools find the bible by any of them.
- **anchors**: the character's LoRAs, each as `lora:<name>`, with the name exactly as
  `find_loras` lists it. A character with several versions of their LoRA has an anchor for each.
  When a LoRA anchored here is listed or switched on, the model is told to read this bible.
- **summary**, **look**, **personality**, **lore**: plain text. `look` is what never changes,
  whatever they wear; clothes go in `outfits`.
- **outfits**: each a `name` and a `prompt`, the tags that draw it. The first is the one to use
  when the user names none.
- **prompting**:
  - `base_model`: the family the LoRA was trained for (SDXL, Pony, Illustrious, SD 1.5, Flux…),
    as `find_loras` says. It decides the style of the tags and which workflow fits.
  - `trigger_words`: the words the LoRA needs in the prompt, as its notes give them.
  - `tags`: the block a prompt starts with, in the base model's style (danbooru tags for Pony and
    Illustrious, plainer words for Flux), the trigger words in it.
  - `do` and `dont`: rules learned from pictures that came out well or badly. Each is one rule,
    said plainly.
  - `lora_strength`: the weight to switch the LoRA on at.

Every key is optional: leave out what you don't know, rather than guess. Keep the order above.
The user may add keys of their own; keep them as they are.

## Pictures

A bible needs no pictures, and most are proposed without any: leave `files` out of
`propose_document` unless there is a picture to add now. Never list a picture that isn't there
yet, or one you only mean to make: `files` is not a list of what the bible should have.

A bible can carry pictures of the character: a turnaround, the face, an outfit. A picture to
add is one there is, and its `path` says where it is now:

- a picture in the chat, by its label, as `picture 3f9a2c`. The labels are in the chat: the
  user's message says which it has attached, and a tool that makes pictures lists those it made;
- a file your code wrote, as `/work/scratch/turnaround.png`.

```json
"files": [
  { "path": "picture 3f9a2c", "name": "face.png", "description": "her face, from the front" }
]
```

`name` is what the picture is called in the bible: name each plainly, as `turnaround.png`,
`face.png`, `flight-suit.png`. `description` says what it shows ("front, side and back"). To
take a picture out of a bible: `{ "name": "face.png", "remove": true }`.

## Writing a new bible

1. Find out whether there is one: `find_documents` with the character's name, of type
   `character_bible`. If there is, update it instead (below).
2. Gather what is known, and only that:
   - the LoRA: load the user's skill that makes pictures, if it isn't loaded, and search its
     workflow's LoRAs with `find_loras` by the character's name. Its answer has each LoRA's name,
     base model, trigger words, tags, and the user's notes, which may hold the Civitai
     description;
   - what the user said, and pictures they attached;
   - pages they linked, if you can open them.
3. Propose it whole, with `document`, and without `files` unless a picture of the character
   is in the chat. Say in `why` where each part came from, and what you left out for want of
   knowing.

When the user asks for several, propose one bible per character, each a call of its own: the
user approves each on its own card.

## Updating a bible

Read it first with `read_document`. Then propose only what changes, with `changes`: each sets
the value at a path, as `$.prompting.tags`, or removes it, so the rest stays as the user has
it. To add an outfit or a rule, set the next place in the list: `$.outfits[2]` for a bible with
two. To add or replace a picture, give `files` with that picture alone; the others stay, so
don't list them again.

Good reasons to propose an update:
- the user corrects something about the character;
- a picture came out wrong and the user said why: add a `dont`, or fix `tags`;
- a picture came out right after a change to the prompt: keep what worked in `do` or `tags`;
- a new version of the LoRA: add its anchor, and its trigger words if they differ.

Don't propose an update the user didn't ask for, or one that only rewords what is there.
