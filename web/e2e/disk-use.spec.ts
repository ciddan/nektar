// Settings' "Disk use": its tile says how much Nektar keeps in all, and its drawer shows each
// kind and each chat, the largest first; a chat opens from there, and one in the bin is marked.
import { expect, test } from './fixtures'
import { seedConversations, storeRequest } from './helpers'

test('disk use shows the total, each kind, and the chats largest first, and opens a chat', async ({
  page,
  app,
}) => {
  const stored = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/octet-stream' },
    body: new Uint8Array(300_000).fill(7),
  })
  const { hash } = (await stored.json()) as { hash: string }
  await seedConversations(app, [
    {
      id: 'photos',
      title: 'Holiday photos',
      created: 3,
      messages: [
        {
          role: 'user',
          content: 'Here is the archive',
          files: [{ name: 'photos.bin', mime: 'application/octet-stream', size: 300_000, hash }],
        },
      ],
    },
    {
      id: 'trip',
      title: 'Trip planning',
      created: 2,
      messages: [{ role: 'user', content: 'Where shall we go?' }],
    },
    {
      id: 'old',
      title: 'Old notes',
      created: 1,
      messages: [{ role: 'user', content: 'Forget this' }],
    },
  ])
  await storeRequest(app, '/conversations/old/bin', 'POST')

  await page.goto(`${app}/#settings`)
  const tile = page.getByRole('button', { name: 'Disk use', exact: true })
  await expect(tile).toContainText(/in all/)
  await expect(tile).toHaveAccessibleDescription(/3 chats · models/)
  await tile.click()

  const drawer = page.getByRole('dialog', { name: 'Disk use' })
  await expect(page).toHaveURL(/#settings\/disk-use$/)
  await expect(drawer.getByText(/^Measured just now$/)).toBeVisible()
  // what the attachments folder takes on disk, as du counts it: the file's 300,000 bytes in
  // whole blocks (296 KB in 4 KB blocks), and the folder's own blocks, which depend on the file
  // system (none on btrfs, 4 KB on ext4, as GitHub's runners have)
  await expect(drawer.locator('.legend li[data-part="files"]')).toContainText(
    /Files in chats and documents\s*(29[3-9]|30\d)\.\d KB/,
  )
  await expect(drawer.locator('.legend li[data-part="database"]')).not.toContainText('–')

  const rows = drawer.locator('.chats tbody tr')
  await expect(rows).toHaveCount(3)
  await expect(rows.first().locator('th')).toHaveText('Holiday photos')
  await expect(rows.first().locator('td').nth(1)).toHaveText(/29\d\.\d KB/)
  const binned = rows.filter({ hasText: 'Old notes' })
  await expect(binned).toContainText('in the bin')
  await expect(binned.getByRole('button')).toHaveCount(0)

  const measured = page.waitForRequest((r) => r.url().includes('/store/disk-use?again=true'))
  await drawer.getByRole('button', { name: 'Measure again' }).click()
  await measured
  await expect(drawer.getByText(/^Measured just now$/)).toBeVisible()

  await rows.getByRole('button', { name: 'Trip planning' }).click()
  await expect(page.getByText('Where shall we go?')).toBeVisible()
  await expect(drawer).toHaveCount(0)
})
