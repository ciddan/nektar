// Downloads of models, FastFlowLM's and those from Hugging Face. They belong to the server: a page
// shows the one there is and follows it, and picks it up again when it comes back.
import { followStream } from './follow-stream'
import { sleep } from './util'

/** What the page needs to know of a download to follow it. */
interface Pull {
  id: string
  phase: string
  bytes_done: number
  bytes_total: number | null
}

/** Whether a download is under way: one that ended stays shown, as it ended. */
export const isPulling = (pull: Pick<Pull, 'phase'> | null): boolean =>
  pull?.phase === 'downloading' || pull?.phase === 'verifying' || pull?.phase === 'cancelling'

/** How much of a download is here, in percent, once its size is known. */
export const pullPercent = (pull: Pull): number | null =>
  pull.bytes_total ? Math.min(100, Math.floor((100 * pull.bytes_done) / pull.bytes_total)) : null

/** Where a kind of download is, and what is done with what becomes of it. */
interface Kind<P extends Pull> {
  /** where the snapshots of download `id` are streamed from */
  path(id: string): string
  /** the server's last download, if it has one */
  current(): Promise<P | null>
  /** shows a download as it is now */
  show(pull: P): void
  /** the download ended, or another has taken its place: there may be a new model */
  over(): void
  /** the server has no download any more: it restarted */
  gone(): void
}

/** What shows a download and follows it until it ends, one at a time: another takes its place. */
export function pullFollower<P extends Pull>(kind: Kind<P>) {
  let following: AbortController | null = null

  return async function follow(pull: P): Promise<void> {
    following?.abort()
    following = null
    kind.show(pull)
    if (!isPulling(pull)) return
    const mine = new AbortController()
    following = mine
    const shown = (next: P) => {
      kind.show(next)
      if (isPulling(next)) return false
      following = null
      kind.over()
      return true
    }
    while ((await followStream(kind.path(pull.id), shown, mine.signal)) === 'gone') {
      const current = await kind.current().catch(() => undefined)
      if (following !== mine) return
      if (current === null) {
        following = null
        return kind.gone()
      }
      if (current && (current.id !== pull.id || !isPulling(current))) {
        void follow(current)
        return kind.over()
      }
      // the server is away again, or has the download and not its stream: asked again in a moment
      await sleep(1000)
    }
  }
}
