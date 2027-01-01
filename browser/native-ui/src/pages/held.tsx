/**
 * A part of the page that the person held (Phone-Hold): what it is, what can
 * be done with it, and a line for the agent that works on the page. In the
 * Dock, where the page's foot is; elsewhere it is a menu.
 */

import { Card, Column, createSignal, Icon, IconButton, Row, Show, Spinner, Text, TextField } from '@iii-dev/native-ui'
import { asking, askWords } from '../chat'
import type { Held } from '../part'
import type { OpenTab } from '../state'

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
          imeAction="send"
          onSubmit={send}
        />
        <Show when={!asking()} fallback={<Spinner testTag="held-busy" size={18} padding={9} />}>
          <IconButton
            testTag="held-send"
            icon="arrow-up"
            label="To the chat"
            enabled={!!wish().trim()}
            onPress={send}
          />
        </Show>
      </Row>
    </Column>
  )
}
