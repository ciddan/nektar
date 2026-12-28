// When the open chat may be caught up with the server, and whether what arrives may move the
// thread (chat-catch-up.svelte.ts): the two decisions, apart from the page's state, to be tested
// alone.

/** What this page is doing with the open chat. */
export interface OpenChat {
  /** how many messages it shows: a new chat has none, and the server has no copy of it yet */
  messages: number
  /** another conversation is being opened in its place */
  loading: boolean
  /** this page follows a reply or a summary being written in it, and takes its messages from
   * that */
  answering: boolean
  /** how many messages wait in its queue here: the queue's own watch catches it up then
   * (queue.svelte.ts) */
  queued: number
  /** changes made here are still on their way to the server, whose copy is the older one */
  unsaved: boolean
}

/** Whether the page is idle in the open chat, so that the server's copy can only be newer. */
export const mayCatchUp = (chat: OpenChat): boolean =>
  chat.messages > 0 && !chat.loading && !chat.answering && chat.queued === 0 && !chat.unsaved

/** How far from the thread's end, in pixels, the reader is still at it: further, and the button
 * back to the end shows (views/Chat.svelte). */
export const NEAR_END = 160

/** Where the reader is in the open chat's thread. */
export interface Reader {
  /** a question's text is being changed, in place */
  editing: boolean
  /** the newest message is drawn (thread-window.svelte.ts) */
  atEnd: boolean
  /** how far the thread is from its end, in pixels */
  fromEnd: number
}

/** Whether the reader is busy elsewhere than at the thread's end: reading further up, or
 * changing a question. What arrives then is drawn at the end, and the thread stays where it is. */
export const readsElsewhere = (reader: Reader): boolean =>
  reader.editing || !reader.atEnd || reader.fromEnd > NEAR_END
