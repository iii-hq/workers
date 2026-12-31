/** What is pinned in a conversation: a part of its details. The pin that was made last stands first. */
import {
  type Bound,
  Button,
  createList,
  createSignal,
  EmptyState,
  IconButton,
  iii,
  type JSX,
  onCleanup,
  Row,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { plain } from '../../../ui/src/plain'
import { lastWins } from '../../../ui/src/reads'
import type { Message } from '../api'
import { call, hear, say } from '../api'
import { Ago, type Line, Lines, line } from '../lines'
import { openTo } from '../links'
import { copyLink, pin, wordsOf } from '../message-actions'
import { firstName } from '../parts'
import { conversation, me, status } from '../state'
import { canWrite } from './conversation'

const who = (name: string, display: string) => (name === me()?.name ? 'you' : firstName(display))

const drawn = (m: Message): Line =>
  line(m.id, plain(wordsOf(m)) || m.files.map((f) => f.name).join(', '), {
    subtitle: `${m.app?.name ?? m.person.display_name}${m.pinned ? ` · pinned by ${who(m.pinned.name, m.pinned.display_name)}` : ''}`,
    who: m.app ? '' : m.person.display_name,
    icon: m.app ? 'bot' : null,
    at: m.at,
    to: { conversation: m.conversation, message: m.id },
  })

export function Pins(props: { conversation: string }): JSX.Element {
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  const [state, setState] = createSignal<'asking' | 'done'>('asking')
  const [error, setError] = createSignal<string | null>(null)
  const ask = lastWins(() => call<{ messages: Message[] }>('conversation::pins', { conversation: props.conversation }))
  const read = async () => {
    try {
      const found = await ask()
      if (!found) return
      list.set(found.messages.map(drawn))
      setError(null)
    } catch (e) {
      setError(say(e))
    }
    setState('done')
  }
  void read()
  onCleanup(
    hear((event) => {
      if ('conversation' in event && [props.conversation, '*'].includes(event.conversation) && event.type !== 'typing')
        void read()
    }),
  )
  const menu = async (row: Line) => {
    const c = conversation(props.conversation)
    const can = !!c && canWrite(c) && !!status()?.can.pins
    const entries = [
      ...(can ? [{ label: 'Unpin', icon: 'pin-off' as const, run: () => pin(row.key, false) }] : []),
      { label: 'Copy link', icon: 'link' as const, run: () => copyLink(row.key) },
    ]
    const which = await iii.ui.actionMenu(null, { actions: entries.map(({ label, icon }) => ({ label, icon })) })
    await entries[which]?.run()
  }
  return (
    <Lines
      testTag="pins"
      source={list}
      lines={3}
      onOpen={(row) => void openTo({ message: row.key })}
      onHold={(row) => void menu(row)}
      trailing={(row: Bound<Line>) => (
        <Row gap={4} align="center">
          <Ago row={row} />
          <IconButton
            icon="ellipsis"
            label="More about this pin"
            size={28}
            tone="faint"
            onPress={(item: Line) => void menu(item)}
          />
        </Row>
      )}
      footer={
        <Text role="small" tone="faint" padding={[12, 16]} visible={list.items().length > 0}>
          Everyone in the channel sees the pins.
        </Text>
      }
      empty={
        <Show when={state() === 'done'} fallback={<Spinner padding={32} />}>
          <Show
            when={error() === null}
            fallback={
              <EmptyState
                icon="triangle-alert"
                title="The pins could not be read"
                description={error() ?? ''}
                actions={<Button onPress={() => void read()}>Try again</Button>}
              />
            }
          >
            <EmptyState
              icon="pin"
              title="No pins yet"
              description="Pin a message from its menu, and everyone here finds it."
            />
          </Show>
        </Show>
      }
    />
  )
}
