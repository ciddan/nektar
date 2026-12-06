import '@fontsource/figtree/400.css'
import '@fontsource/figtree/500.css'
import '@fontsource/figtree/600.css'
import '@fontsource/figtree/700.css'
import '@fontsource/figtree/900.css'
import './app.css'
import { mount } from 'svelte'
import App from './App.svelte'

import { refreshConversations } from './lib/convs.svelte'
import { loadPrompts } from './lib/prompts.svelte'
import { loadSettings, watchSettings } from './lib/settings.svelte'

const target = document.getElementById('app')!

async function start() {
  try {
    await Promise.all([loadSettings(), loadPrompts(), refreshConversations()])
  } catch {
    const notice = document.createElement('p')
    notice.className = 'notice'
    notice.setAttribute('role', 'alert')
    notice.textContent = 'Couldn’t load settings or prompts. '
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

void start()
