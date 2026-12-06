import { expect, test } from './fixtures'
import { openConversation, seedConversations } from './helpers'

/** A page that counts clicks, and says in its title whether it could reach the app's page. */
const COUNTER_PAGE = `<!doctype html>
<html><body>
<h1 id="n">0</h1><button onclick="n.textContent = +n.textContent + 1">Add</button>
<script>
try { parent.document.title; document.title = "reached the app" } catch { document.title = "sandboxed" }
</script>
</body></html>`

test('a web page in a reply opens sandboxed in the side panel', async ({ page, app }) => {
  await seedConversations(app, [
    {
      id: 'c1',
      title: 'A page',
      created: 0,
      messages: [
        { role: 'user', content: 'make a counter' },
        {
          role: 'assistant',
          content: 'Here:\n\n```html\n' + COUNTER_PAGE + '\n```',
          finish: 'stop',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'A page')

  const card = page.locator('.artifact-card')
  await expect(card).toContainText('page.html')
  await card.getByRole('button', { name: 'Open' }).click()
  await expect(page.locator('.app')).toHaveAttribute('data-preview', 'open')

  const iframe = page.locator('.artifact-content iframe')
  await expect(iframe).toHaveAttribute('sandbox', 'allow-scripts')
  const frame = iframe.contentFrame()
  await frame.getByRole('button', { name: 'Add' }).click()
  await expect(frame.locator('#n')).toHaveText('1')
  await expect.poll(() => frame.locator('title').textContent()).toBe('sandboxed')

  await page.getByRole('tab', { name: 'Code' }).click()
  await expect(page.locator('.artifact-code')).toContainText('<h1 id="n">0</h1>')
  await page.getByTitle('Close the panel').click()
  await expect(page.locator('.app')).toHaveAttribute('data-preview', 'closed')
})
