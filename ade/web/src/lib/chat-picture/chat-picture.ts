import {
  readAppearance,
  subscribeAppearance,
  writeAppearance,
} from '../appearance-prefs'
import type { Role } from '../theme/palette'
import { type ChatPicture, loadPicture } from './picture-file'
import { veilColor, veilOver, WRITTEN_ROLES } from './veil'

let shown: { picture: ChatPicture; url: string } | null = null
let asked: string | null = null

/** The colours on the page right now, whichever theme and contrast. */
function drawnColors(): Partial<Record<Role, string>> {
  const style = getComputedStyle(document.documentElement)
  const colors: Partial<Record<Role, string>> = {}
  for (const role of ['background', ...WRITTEN_ROLES] as Role[]) {
    // iii's own look has a few of them only under the name components read.
    const names = [`--${role}`, `--color-${role}`]
    colors[role] = names
      .map((name) => style.getPropertyValue(name).trim())
      .find(Boolean)
  }
  return colors
}

function takeAway(): void {
  const root = document.documentElement
  delete root.dataset.chatPicture
  root.style.removeProperty('--chat-picture')
  root.style.removeProperty('--chat-picture-veil')
}

function drop(): void {
  takeAway()
  if (shown) URL.revokeObjectURL(shown.url)
  shown = null
}

/** The veil belongs to the colours: it is worked out again with each theme. */
function draw(): void {
  if (!shown) {
    takeAway()
    return
  }
  const colors = drawnColors()
  const needed = veilOver(shown.picture.spots, colors)
  const veil =
    needed !== null && colors.background
      ? veilColor(
          colors.background,
          needed,
          readAppearance().chatPictureStrength,
        )
      : null
  // Without a veil nothing may lie behind the text.
  if (!veil) {
    takeAway()
    return
  }
  const root = document.documentElement
  root.style.setProperty('--chat-picture', `url("${shown.url}")`)
  root.style.setProperty('--chat-picture-veil', veil)
  root.dataset.chatPicture = ''
}

async function follow(): Promise<void> {
  const id = readAppearance().chatPicture
  if (id === asked) {
    draw()
    return
  }
  asked = id
  if (id === null) {
    drop()
    return
  }
  let picture: ChatPicture | null
  try {
    picture = await loadPicture(id)
  } catch {
    // It may well be there: the choice stays, and the next change of the
    // settings or a reload tries again.
    if (asked === id) {
      asked = null
      drop()
    }
    return
  }
  // Another one was chosen while this one was read.
  if (asked !== id) return
  drop()
  if (!picture) {
    // The browser no longer has it: nothing is chosen then, and the contrast
    // is the person's again. Another tab may have chosen a new one meanwhile.
    if (readAppearance().chatPicture === id) {
      writeAppearance({ chatPicture: null })
    }
    return
  }
  shown = { picture, url: URL.createObjectURL(picture.blob) }
  draw()
}

/** Draw the chosen picture and follow the choice, the theme and the contrast. */
export function startChatPicture(): () => void {
  void follow()
  const unsubscribe = subscribeAppearance(() => void follow())
  const observer = new MutationObserver(draw)
  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme', 'data-theme-id', 'data-contrast'],
  })
  return () => {
    unsubscribe()
    observer.disconnect()
    asked = null
    drop()
  }
}
