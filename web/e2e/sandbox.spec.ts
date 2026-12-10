// Settings' "Advanced tool calling" builds the sandbox the first time it is turned on, and shows
// the build as it goes. The server's podman is the stand-in (crates/nektar-server/tests/
// fake-podman), whose state the tests set.
import { writeFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from './fixtures'
import { podmanState } from './backend'

/** the stand-in podman's state, for the backend the `app` fixture started */
const state = (name: string) => join(podmanState(test.info().outputPath('backend')), name)

test('turning advanced tool calling on builds the sandbox, and says what it has', async ({
  page,
  app,
}) => {
  writeFileSync(state('build-seconds'), '2')
  await page.goto(app + '/#settings')
  const card = page.locator('#advanced-tools')
  await expect(card.locator('.status')).toHaveText('Not built yet')
  await expect(card).toContainText('downloads about 300 MB and takes about 1 GB on disk')

  await card.getByRole('switch', { name: 'Turn on advanced tool calling' }).click()
  await expect(card.locator('.status')).toHaveText('Building the sandbox…')
  await expect(card.getByLabel("The build's output")).toContainText('STEP 1/8')

  await expect(card.locator('.status')).toHaveText('The sandbox is ready', { timeout: 10_000 })
  await expect(card.getByLabel("The build's output")).toHaveCount(0)
  await card.getByText('What the sandbox has').click()
  await expect(card.locator('.inventory pre')).toContainText('Python 3.13 (fake), with Pillow.')
})

test('a build that fails says why, and can be tried again', async ({ page, app }) => {
  writeFileSync(state('fail-build'), '')
  await page.goto(app + '/#settings')
  const card = page.locator('#advanced-tools')
  await card.getByRole('switch', { name: 'Turn on advanced tool calling' }).click()

  await expect(card.locator('.status')).toHaveText('The build failed')
  await expect(card.getByLabel("The build's output")).toContainText('the fake build fails')

  rmSync(state('fail-build'))
  await card.getByRole('button', { name: 'Build again' }).click()
  await expect(card.locator('.status')).toHaveText('The sandbox is ready')
  await expect(card.getByRole('button', { name: 'Build again' })).toHaveCount(0)
})
