# Documents

A skill tells the model how to do something; a document tells it what is so. Documents are
what you keep for the model to read while it answers: a character's look and how to prompt for
them, a project's notes, a recipe, a car's specifications. The model searches them and reads
the ones a request needs. It never changes one itself: it proposes a change, with the skill that
describes the document's type, and the change is made only when you approve it (see
[Proposals](#proposals)). You can also edit them yourself on the **Documents** page.

Each document has a **type**, a **topic** and a body:

- The type is a short name for what kind of document it is: `character_bible`, `recipe`,
  `project`. Lowercase letters, digits and `_`, starting with a letter, at most 40 characters;
  the page makes one of what you type (`Character bible` becomes `character_bible`).
- The topic is what this one is about: `Jenny`, `Quiche`, `Mustang GT`. At most 100
  characters and 200 bytes (it names a folder in the sandbox), without a slash or a leading
  dot. A type's topics are its own, case aside: there
  is one `character_bible` "Jenny", and a `recipe` "Jenny" is another document.
- The body is a JSON object, laid out however suits the type. Nektar reads three keys of it
  itself, and leaves the rest to you and the model:
  - `aliases`, a list of other names it goes by. The model can read it by any of them, and the
    search finds them.
  - `anchors`, a list of keys of the things it is about, such as `lora:jenny_v2`. A tool that
    comes across one tells the model there is a document to read (see
    [Anchors](#anchors)).
  - nothing else is reserved: `look`, `outfits`, `prompting` or `ingredients` are yours.

A type has no schema of its own. What a `character_bible` holds is whatever its documents hold;
a skill can tell the model how one is laid out and how to use it, as for any other tool.

## The page

The list groups the documents by type; the search box finds them by topic, other names, type
or top keys. **New document** asks for a type and a topic. A new document of a type that has
some already starts with the fields of the type's latest document, empty, so a type keeps one
layout without a schema.

The editor works on a copy: **Save** keeps your changes, and **Discard changes** drops them and
shows the document as it is saved now. The copy waits while another page is shown, so changes
not saved are there when you come back; closing or reloading the page asks first. Opening
another document, **New document**, **Import** and **Restore** ask too, as each would replace
the copy. It has three tabs:

- **Fields** draws the document from its JSON: text, a number, yes/no, a list or a group of
  fields, each with its own editor. Remove a field with its ×, add one at the end of its group
  with a name and a kind. A list's items move up and down; **Add to …** adds an item shaped as
  the last one. Under the fields are the document's files.
- **JSON** edits the JSON itself, as the model reads it, keys in order. It isn't saved while it
  isn't a JSON object, and the editor says so on every tab until it is.
- **History** lists every version, the latest first, with what changed from the version before:
  the keys added, removed and changed, the files and their descriptions, or the order of the
  keys. **Restore** brings an older version back as a new one, so nothing is lost by it.

Each save that changes something is a new version, its files included; the same keys in
another order are a change, as the model reads them in order. Saving what is already saved
makes none. If the document was saved elsewhere since you opened it (another window, an
import), the save is refused, and says so: **Discard changes** shows it as it is now.

Numbers are edited as JavaScript has them: a whole number larger than 2^53 (9,007,199,254,740,992),
such as a 64-bit seed that came in by an import, is rounded when the page saves the document.
Keep one as text if it must stay exact.

**Delete** removes the document with all its versions and files. The replies that read it keep
what they read.

### Files

A document can carry files: a reference picture, a sheet of expressions, notes in a text
file. Add them with **Add file** or drop them on the files; a file named as one there replaces
it. A name is at most 100 characters and 200 bytes. Each has a description, which the model
reads with the document: say what the file is and when to use it (a face to keep, the outfit's
colours). By default a document carries up to 20 files, 16 MB each.

## The model

When there are documents, each answer's request tells the model their types and gives it two
tools:

- `find_documents` searches them, by words of their topics, other names, types and contents,
  and lists each one's type, topic, other names, top keys and how many files it has. With no
  words it lists them. It lists 20 by default, and says how many more there are. A search of
  one type that finds nothing with all its words tries any of them, within that type.
- `read_document` reads one, by its type and its topic or another of its names, whole or a
  part of it by a path such as `$.prompting` or `$.outfits[0]`; a part that is text comes as
  it is, not as JSON. A read gives the model up to 12,000 characters by default; a longer one
  is cut, saying where to read on, and the model reads on from there (`start`) or a part at a
  time. A topic it doesn't know answers with the type's topics.

What the model is given stays within the characters a read gives: a search's answer, each of
its lines cut to its share; a read's files and their descriptions, in at most half of it; a
path that names nothing, with the keys there are.

The model may search and read 20 times in one answer by default; then it is told to answer
with what it read. A reply shows each search and read as a step of its work, and a read's step
opens the document on the Documents page. The tools aren't offered when there are no documents.
The model needs to handle tool calls, as it does for web search.

A document's files are named, with their descriptions, when the model reads it. When the model
can run code ([sandbox.md](sandbox.md)), the files of the documents it read in the answer are in
`/work/in/documents/<type>/<topic>/`, beside the skills' files in `/work/in/skills/`. A picture
slot of a ComfyUI workflow ([skills.md](skills.md#pictures-with-comfyui)) takes a document's
picture by that path, as it takes one of the chat's: PNG, JPEG or WebP.

### Anchors

A document's `anchors` connect it to what it is about. Today one kind is read: `lora:<name>`,
with the LoRA's name as `find_loras` lists it and a workflow's LoRA slot takes it
([skills.md](skills.md#loras)), case aside; a name with ` (` in it, as `Jenny (Show)`, is read
whole. When `find_loras` lists a LoRA, or `generate_image`
runs a workflow with one switched on (as `{"jenny_v2": 0.8}` or `<lora:jenny_v2:0.8>`), and a
document is anchored on it, the tool's answer tells the model there is a document on it, by type
and topic, to read before it prompts for it, and to follow it. It says so until the model reads
that document in the answer.

## Proposals

The model never changes a document: it proposes. A skill can describe a type of document (its
**Documents it describes** field, [skills.md](skills.md#documents-a-skill-describes)); with that
skill loaded, the model is given `propose_document` for that type, and proposes a new document
of it or a change to one. The skill says how such a document is written: the tool takes what
the skill says, and Nektar checks only what it checks of any save.

A proposal is the document as it would be, whole, or changes to the one there is: each sets a
value at a path, as `$.prompting.tags` or `$.outfits[2]`, or removes it; a path one past a
list's end adds to it. It may add, replace or remove files: from `/work/scratch`
([sandbox.md](sandbox.md)), from a document's files, as
`/work/in/documents/<type>/<topic>/<file>`, or a picture in the chat by its label. It gives
only the files it adds, replaces or removes: a proposal without files leaves them as they are,
and one that names a file there isn't is refused, the model told what to give. It says why,
in a line. The model is told it is proposed, and not to say the document changed.

Nothing changes until you settle it. Each proposal is a card under the reply that made it:
what it changes, key by key, and its files; why; and **Approve**, **Edit, then approve** and
**Reject**. Above two or more that wait, **Approve all** and **Reject all** do each in turn. The
**Documents** page lists every proposal that waits, from any chat, above the documents.

- **Approve** saves the document as proposed, as a new version: its history says the version
  came from a proposal.
- **Edit, then approve** opens it in the editor, against the document as it is; **Approve**
  there saves it as you edited it, and **Cancel** leaves it waiting.
- **Reject** leaves the document as it is.

A document can change after the model proposed a change to it. Approving then makes the same
changes to it as it is now: each key the proposal sets or removes, and each file it adds,
replaces or removes, where the document hasn't changed that key or file since. Where it has,
the approval is refused with the keys and files that clash, for you to edit it, then approve
it. A proposal of a new document of a topic made since is treated the same way.

The model is told, for each type, which skill writes it: one it can load, one you chose for
the message, or one only you choose, in which case it tells you to choose it rather than try.
For the rest, that only you change them. The example **Character bibles** skill
([skills.md](skills.md#documents-a-skill-describes)) writes `character_bible` documents.

A later proposal of the same document in the same chat takes the place of one that waits: the
earlier card says so. Each settled proposal is told to the model once, at the end of the next
message you send: that you approved it (and as which version, and whether you edited it
first), or rejected it. Earlier messages are sent as they were, so the runner's cache of them
holds.

## Settings

Settings' **Documents** card holds the limits, each with its bounds:

| Setting | Default | Bounds |
|---|---|---|
| Documents a search lists | 20 | 1–200 |
| Searches and reads in one answer | 20 | 1–200 |
| Characters one read gives | 12,000 | 1,000–100,000 |
| Files a document carries | 20 | 1–200 |
| A file's size | 16 MB | 1–100 MB, as large as the page uploads a file |
| Changes proposed in one answer | 50 | 1–500 |

## Exporting and importing

Each type in the list has an export button, which saves all its documents with their files as
`<type>-documents.zip`. **Import** (the arrow beside **New document**) reads such a zip: a
topic that isn't there is added, and one that is gets the imported document as a new version,
so its earlier versions stay in its history. An import is at most 512 MB, and an export whose
files come to more is refused, as it couldn't be imported again.

The zip holds `documents.json` and the files. `documents.json` is, in short:

```json
{
  "format": "nektar-documents",
  "version": 1,
  "document_type": "character_bible",
  "documents": [
    {
      "topic": "Jenny",
      "document": { "aliases": ["Jen"], "look": "red hair" },
      "files": [{ "name": "face.png", "path": "documents/0/face.png", "description": "her face" }]
    }
  ]
}
```

and each file is at its `path`. An import refuses (and says why) a zip without
`documents.json`, another format or a later version, a type or topic that isn't valid, two
documents of the same topic, a body that isn't a JSON object, a file missing from the zip or
other than its `sha256`, and more files or larger ones than Settings allow. It checks all of
them first and saves all of them in one go, so a refused import saves nothing.

## Where they are kept

Documents are in the same SQLite database as the chats (`nektar.db` in the data folder,
[running.md](running.md)): a row per document, its versions with their JSON, and each version's
files, whose bytes are kept once by their hash with the chats' attachments. A full-text index
of each document's latest version serves the search. Backing up the data folder backs them up:
stop Nektar first ([running.md](running.md#where-the-data-lives)).

The page's routes, all under `/store/` and for the page only:

- `GET /store/documents` lists them; `POST /store/documents` with a zip
  (`Content-Type: application/zip`) imports one.
- `GET`, `PUT` and `DELETE /store/documents/{id}`. `PUT` takes `document_type`, `topic`,
  `document`, `files` and `base_version`, the version the edit was made on; a document saved
  since is a 400 that says so. It answers the document as saved.
- `GET /store/documents/{id}/versions`, the latest first, and `POST
  /store/documents/{id}/restore` with `{"version": n}`.
- `GET /store/document-types/{type}/export`, the zip, which the page links to: the browser saves
  it itself ([server-api.md](server-api.md)).
- `GET /store/proposals`, the proposals that wait, oldest first; `GET /store/proposals/{id}`, one
  with the version it was made from (`before`) and the version in use now (`current_version`).
- `POST /store/proposals/{id}/approve`, with `{}` or the document as edited
  (`{"document": …, "files": […]}`): the proposal settled and the document saved. A clash with a
  change made since is a 409 naming it; a proposal settled already is a 400.
- `POST /store/proposals/{id}/reject`: the proposal settled.

A proposal keeps its files until it is settled; the sweep of unused attachments knows them.
