# Memories

The model keeps a small notebook between chats: what you prefer, what was decided and why, what
turned out to be true after some work. It saves a memory while it answers, without asking first
except as below, and every later chat starts with the lines that apply in it. You see, write, edit
and remove all of them in Settings → Memories.

A memory is one line, which is always in view, and optional details, which the model reads when it
needs them. For structured things you keep for the model to look up, there are
[documents](documents.md).

## Where a memory applies

A memory applies everywhere, or in a project and those inside it. In a project's chat the model
saves to that project, unless it says the memory applies everywhere; in a chat in no project it
saves everywhere. Move one to another project by editing it. A chat moved to another project is
given that project's memories. Deleting a project puts its memories among those removed.

## What the model does

- `save_memory` saves one, or updates one by its number. When there is one much like it already,
  nothing is saved: the model is shown it, and updates it or says that its own is new.
- `read_memory` reads one's details, or searches them all by their words.
- `forget_memory` removes one.

Each is a step of the reply. A save, an update or a removal has **Undo** there, until the memory is
changed again. The model is told with your next message of what you undid, saved or discarded.

These tools, and how to use them, add about 500 tokens to a chat's start, besides the memories.

## When you are asked first

Once a chat has read something from outside, what the model saves, updates or removes in it waits
for you: a page could otherwise plant an instruction that reaches every later chat. From outside
are web searches and pages, image searches, cloned repositories, installed packages and downloaded
files. It stays so for the rest of the chat, also after the messages that read them are summarized
or deleted, and in a fork. Files you attach don't count.

What waits is a card under the reply and in Settings, to **Save**, **Edit** or **Discard**. Until
you save it, no chat is given it, and the model doesn't find it. Settings can have the model always
ask, or never.

## What each chat is given

A chat is given its memories with its first message, and keeps that text word for word, so that the
runner needn't read the whole chat again at each reply. A memory another chat saves meanwhile
reaches it when its earlier messages are next summarized. A change you make, in Settings or with
Undo, reaches every chat with its next message, which is then read in full once.

The lines may take 1,000 tokens. Over that, the memories of the chat's own project are kept first,
then those of the projects around it, and in each the ones changed last. Settings says which are
left out; the model is told how many, and finds them by searching.

**Turning them off.** Settings turns the memories off for every chat, and the message box's + menu
for one: it is given none and can save none.

**Remote models** get no memories and none of the tools, unless Settings gives them. That can't
undo what a chat already holds: in a chat begun with a local model and moved to a remote one, the
messages go as they are, and what the model wrote from a memory goes with them. What it read of a
memory's details doesn't.

## Removing one

A removed memory waits among those removed, to restore, for as long as a deleted chat waits in the
bin (Settings → General), then goes for good. You can delete it for good at once.

Removing a memory takes it out of what chats are given. It doesn't change the chats that mention
it: a chat where the model saved it, or used it in an answer, still says so, and the model still
reads that there. To be rid of it all, delete those messages or the chat too.

## Settings

| Setting | Default | Bounds |
| --- | --- | --- |
| Memories | on | |
| Ask me before saving | after something from outside | always, never |
| Give them to remote models | off | |
| Tokens at a chat's start | 1,000 | 100 to 20,000 |
| A memory's line, characters | 200 | 80 to 1,000 |
| A memory's details, characters | 4,000 | 500 to 50,000 |
| Saved in one answer (also updated and removed) | 10 | 1 to 100 |
| Reads in one answer (also searches) | 10 | 1 to 100 |

A lower limit doesn't cut what is saved already. The Monitor's context card shows what the memories
take of a turn. The routes are in [the server's API](server-api.md).
