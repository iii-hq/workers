'use client'

import { Moon, Sun } from '@iii-workers/icons'
import { useSyncExternalStore } from 'react'

/** The key the bootstrap script in layout.tsx reads (the same as the registry's). */
const KEY = 'iii-theme'

const listeners = new Set<() => void>()

function subscribe(cb: () => void): () => void {
  listeners.add(cb)
  return () => listeners.delete(cb)
}

const current = (): 'dark' | 'light' => (document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light')

export function ThemeToggle() {
  const theme = useSyncExternalStore(subscribe, current, () => 'light' as const)
  const next = theme === 'dark' ? 'light' : 'dark'
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={`Switch to the ${next} theme`}
      title={`Switch to the ${next} theme`}
      onClick={() => {
        document.documentElement.dataset.theme = next
        try {
          localStorage.setItem(KEY, next)
        } catch {
          // A private window: the theme holds for this page.
        }
        for (const l of listeners) l()
      }}
    >
      <Sun size={16} className="when-light" aria-hidden />
      <Moon size={16} className="when-dark" aria-hidden />
    </button>
  )
}

/** Runs before the first paint: the stored theme, else the system's. */
export const THEME_BOOTSTRAP = `try{var t=localStorage.getItem('${KEY}');if(t!=='dark'&&t!=='light')t=matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light';document.documentElement.dataset.theme=t}catch(e){document.documentElement.dataset.theme='light'}`
