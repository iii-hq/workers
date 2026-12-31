// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

it('tints the folder tray and the queue above it alike in a theme', () => {
  const css = readFileSync(
    'src/components/chat/conversation-design.css',
    'utf8',
  )
  const at = css.indexOf("/* A theme's own tint")
  const selector = css.slice(css.indexOf('*/', at) + 2, css.indexOf('{', at))
  // As ChatView draws them: the queue stands before the composer.
  document.documentElement.dataset.themeId = 'grove'
  document.body.innerHTML =
    '<div class="composer-queue-layer"></div><div class="composer-shell"><div class="composer-tray"></div></div>'
  for (const one of ['.composer-queue-layer', '.composer-tray']) {
    expect(document.querySelector(one)?.matches(selector), one).toBe(true)
  }
})
