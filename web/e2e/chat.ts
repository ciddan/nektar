// The chat as a test sees it: its questions and replies, a reply's parts, a step of its work, and
// the chats in the sidebar. By role and name, as a screen reader finds them; those the page
// gives no name are found by their class, here.
import { expect, type Locator, type Page } from '@playwright/test'

type Within = Page | Locator

/** Those the page holds but doesn't display are found too: it hides the thread of a chat with no
 * messages (Chat.svelte), and "no replies" is to fail when old ones are left in it. */
const named = (name: string) => ({ name, exact: true, includeHidden: true })

export const questionsIn = (within: Within) => within.getByRole('article', named('Question'))
export const repliesIn = (within: Within) => within.getByRole('article', named('Reply'))
/** A question with the buttons under it, which are no part of what it says. */
export const questionTurns = (within: Within) => within.locator('.turn-user')
export const lastReply = (within: Within) => repliesIn(within).last()

/** What a reply answers, without its work: one, or one for each stretch between its steps. */
export const answerOf = (reply: Within) => reply.getByRole('group', named('Answer'))
/** Waits for a reply to answer `text`, and to say nothing else: no words between its steps, no
 * step's note, no summary. For a reply with steps, whose answer is only one place for a text. */
export async function expectOnlyAnswer(reply: Locator, text: string) {
  await expect(answerOf(reply)).toHaveText(text)
  await expect(reply.locator('.md')).toHaveCount(1)
}
/** The line under a reply: its speed, its tokens, the time to its first. */
export const statsOf = (reply: Within) => reply.getByRole('group', named('Reply statistics'))

/** What a step of a reply says was done. */
export const stepTitle = (step: Locator) => step.locator('span').first()
/** How it went, after the title: how it ended, and what more there is to say. */
export const stepResults = (step: Locator) => step.locator('summary small')
/** The code a step ran, and what that printed. */
export const stepCode = (step: Locator) => step.locator('.codeblock').first()
export const stepOutput = (step: Locator) =>
  step.locator('.codeblock').filter({ has: step.page().getByText('output', { exact: true }) })

/** The chats in the sidebar, or in a part of it. A row is a button with another in it, and is
 * named by all it shows, so it is found by its class. */
export const chatRowsIn = (within: Within) => within.locator('.navsession')
export const chatNamed = (within: Within, title: string) =>
  within.locator('.navsession', { hasText: title })
/** the row of the chat that is open */
export const currentChat = (within: Within) => within.locator('.navsession.is-current')
