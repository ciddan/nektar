import '@fontsource/figtree/400.css'
import '@fontsource/figtree/500.css'
import '@fontsource/figtree/600.css'
import '@fontsource/figtree/700.css'
import '@fontsource/figtree/900.css'
// the global layer: the theme, the page, and the controls many components share; each
// component's own styles are in its <style>
import './styles/tokens.css'
import './styles/base.css'
import './styles/page.css'
import './styles/controls.css'
import './styles/markdown.css'
import './styles/library.css'
import { mount } from 'svelte'
import App from './App.svelte'

import { refreshConversations } from './lib/convs.svelte'
import { loadProjects } from './lib/projects.svelte'
import { loadBin } from './lib/bin.svelte'
import { loadPrompts } from './lib/prompts.svelte'
import { loadSandbox } from './lib/sandbox.svelte'
import { loadSettings } from './lib/settings.svelte'
import { watchSettings } from './lib/settings-sync.svelte'
import { loadAliases } from './lib/shortcuts.svelte'
import { loadSkills } from './lib/skills.svelte'

const target = document.getElementById('app')!

async function start() {
  try {
    await Promise.all([
      loadSettings(),
      loadPrompts(),
      loadSkills(),
      loadAliases(),
      refreshConversations(),
    ])
    // after the settings, as it drops projects no longer there from the open ones
    void loadProjects()
    // for its count in the chat list
    void loadBin()
    // whether Podman is there, for what the composer takes: not waited for
    void loadSandbox()
  } catch {
    const notice = document.createElement('p')
    notice.className = 'notice'
    notice.setAttribute('role', 'alert')
    notice.textContent = 'Couldn’t load settings, prompts or skills. '
    const retry = document.createElement('button')
    retry.type = 'button'
    retry.className = 'sbtn'
    retry.textContent = 'Retry'
    retry.addEventListener('click', () => {
      retry.disabled = true
      void start()
    })
    notice.append(retry)
    target.replaceChildren(notice)
    return
  }
  target.replaceChildren()
  watchSettings()
  mount(App, { target })
}

// The page kept pictures in a cache of its own before the browser fetched them itself.
if ('caches' in globalThis) void caches.delete('nektar-files').catch(() => false)

void start()
