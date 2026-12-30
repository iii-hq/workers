/**
 * A part of the page that the person held (Phone-Hold): what it is, what can
 * be done with it, and a line for the agent that works on the page. In the
 * Dock, where the page's foot is; elsewhere it is a menu.
 */

import { Card, Column, createSignal, Icon, IconButton, Row, Text, TextField } from '@iii-dev/native-ui'
import type { Picked } from '../api'
import { askWords } from '../chat'
import type { OpenTab } from '../state'

export interface Held {
  name: string
  selector: string
  /** What Copy takes. */
  text: string
  html: string
  bounds: Picked['bounds']
  /** Where the finger was, on the page. */
  x: number
  y: number
}

const KINDS: Record<string, string> = {
  img: 'A picture',
  svg: 'A picture',
  picture: 'A picture',
  canvas: 'A picture',
  video: 'A video',
  button: 'A button',
  a: 'A link',
  input: 'A field',
  textarea: 'A field',
  select: 'A list to choose from',
}

const short = (text: string, most: number) => (text.length > most ? `${text.slice(0, most).trimEnd()}…` : text)

export function heldOf(e: Picked, x: number, y: number): Held {
  const { id, alt, title, placeholder } = e.attributes
  const words = e.attributes['aria-label'] || alt || e.text || title || placeholder || ''
  const name = e.attributes.class?.split(/\s+/).find(Boolean)
  return {
    name: words ? short(words, 80) : (KINDS[e.tag] ?? 'A part of the page'),
    selector: `${e.tag}${id ? `#${id}` : name ? `.${name}` : ''}`,
    text: e.text || words || e.attributes.src || e.html,
    html: e.html,
    bounds: e.bounds,
    x,
    y,
  }
}

/** Its place in a picture of `width` by `height` px of the page, as a fraction of it; null: it is out of view. */
export function markOf(held: Held, width: number, height: number): [number, number, number, number] | null {
  if (!held.bounds || !(width > 0 && height > 0)) return null
  const [x, y, w, h] = held.bounds
  const left = Math.max(0, x)
  const top = Math.max(0, y)
  const right = Math.min(width, x + w)
  const bottom = Math.min(height, y + h)
  if (right <= left || bottom <= top) return null
  return [left / width, top / height, (right - left) / width, (bottom - top) / height]
}

/** What goes to the Chat: what is held, and what the person wants of it. */
export function toChange(url: string, tab: string, held: Held, wish: string): string {
  const what = `On ${url} (browser tab ${tab}), “${held.name}” (${held.selector})`
  return `${what}:\n\n${wish || 'Change this: '}${held.html ? `\n\nIts HTML: ${short(held.html, 600)}` : ''}`
}

/** A small tile: an icon, and a word under it. */
export function Tile(props: { testTag: string; icon: string; text: string; enabled?: boolean; onPress: () => void }) {
  return (
    <Card
      testTag={props.testTag}
      weight={1}
      padding={[10, 4]}
      gap={6}
      onPress={() => {
        if (props.enabled !== false) props.onPress()
      }}
    >
      <Column align="center" gap={6} width={-1}>
        <Icon name={props.icon} size={20} tone={props.enabled === false ? 'faint' : 'default'} />
        <Text role="small" tone={props.enabled === false ? 'faint' : 'default'} maxLines={1} text={props.text} />
      </Column>
    </Card>
  )
}

export function HeldCard(props: {
  tab: OpenTab
  held: Held
  onCopy: () => void
  onNewTab: () => void
  onHtml: () => void
  onMore: () => void
  onAsk: (wish: string) => void
  onClose: () => void
}) {
  const [wish, setWish] = createSignal('')
  const send = () => {
    if (wish().trim()) props.onAsk(wish().trim())
  }
  return (
    <Column testTag="held" gap={12} padding={[10, 12, 12, 14]}>
      <Row gap={12}>
        <Column weight={1} gap={2}>
          <Text testTag="held-name" role="strong" maxLines={2} text={props.held.name} />
          <Text testTag="held-selector" role="codeSmall" tone="muted" maxLines={1} text={props.held.selector} />
        </Column>
        <IconButton testTag="held-close" icon="x" label="Let go" onPress={props.onClose} />
      </Row>
      <Row gap={8}>
        <Tile testTag="held-copy" icon="copy" text="Copy" onPress={props.onCopy} />
        <Tile testTag="held-tab" icon="square-plus" text="New tab" onPress={props.onNewTab} />
        <Tile testTag="held-code" icon="code" text="Code" onPress={props.onHtml} />
        <Tile testTag="held-more" icon="ellipsis" text="More" onPress={props.onMore} />
      </Row>
      <Row gap={8}>
        <TextField
          testTag="held-wish"
          weight={1}
          placeholder={askWords(props.tab.id, 'change it')}
          value={wish()}
          onChange={setWish}
          onSubmit={send}
        />
        <IconButton testTag="held-send" icon="arrow-up" label="To the chat" enabled={!!wish().trim()} onPress={send} />
      </Row>
    </Column>
  )
}
