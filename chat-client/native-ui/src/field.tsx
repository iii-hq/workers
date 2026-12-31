/**
 * The pieces around a message that is being written. They know nothing of the chat but its choices: names, words and
 * what a press does are given to them.
 */
import type { IconName } from '@iii-dev/native-ui'
import {
  Avatar,
  Card,
  Column,
  Divider,
  For,
  Icon,
  IconButton,
  Image,
  iii,
  ListRow,
  Progress,
  Row,
  Scroll,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { type Choice, LISTS } from '../../ui/src/complete'
import type { PersonRef } from './api'
import type { Attached } from './attached'
import { Face, isWide } from './parts'
import { emojiFile, fileIcon, size } from './rows'

/** What stands over the words where a place has a rule: who writes there, and what the rule is. */
export function Tray(props: { who: PersonRef; icon: IconName; rule: string }) {
  return (
    <Column gap={8}>
      <Row testTag="tray" gap={8} align="center" padding={[0, 4]}>
        <Face of={props.who} size={20} />
        <Text role="small" tone="muted" weight={1} maxLines={1} text={props.who.display_name} />
        <Icon name={props.icon} size={14} tone="muted" />
        <Text role="small" tone="muted" text={props.rule} />
      </Row>
      <Divider />
    </Column>
  )
}

const ICONS: Record<string, IconName> = {
  me: 'pencil',
  msg: 'message-circle',
  invite: 'user-plus',
  topic: 'hash',
  remind: 'clock',
  status: 'moon',
  pause: 'bell',
  mute: 'volume-x',
  leave: 'log-out',
}

/** A row of one line, and of two. As many show as leave the messages in sight; the half of one says there are more. */
const ONE = 48
const TWO = 56
const most = () => (iii.env.height > 700 ? 312 : 216)

const Glyph = (props: { of: Choice }) => {
  const c = props.of
  if (c.person) return <Face of={c.person} size={24} />
  if (c.team) return <Image file={emojiFile(c.team)} width={20} height={20} fit="contain" a11yLabel={c.label} />
  if (c.emoji) return <Text size={18} text={c.emoji} />
  const icon = c.command ? (ICONS[c.key] ?? 'terminal') : c.tells === undefined ? 'hash' : 'users'
  return <Icon name={icon} size={16} tone="muted" />
}

/** What completes the word at the end, over the field and as wide as it. */
export function Offer(props: { mark: string; choices: readonly Choice[]; onChoose: (choice: Choice) => void }) {
  // Side by side on a phone, what is said of a command would leave no room for its name. Of a person it is short.
  const isNarrow = () => !isWide() && props.mark === '/'
  const row = () => (isNarrow() ? TWO : ONE)
  return (
    <Card testTag="choices" padding={[10, 4, 4, 4]} gap={0}>
      <Text role="micro" tone="muted" padding={[0, 10, 4, 10]} text={LISTS[props.mark]} />
      <Scroll height={Math.min(props.choices.length * row(), most())}>
        <For each={props.choices}>
          {(c) => (
            <ListRow
              testTag={`choice-${c.key}`}
              height={row()}
              padding={[0, 10]}
              title={c.label}
              subtitle={isNarrow() ? c.hint : ''}
              leading={<Glyph of={c} />}
              trailing={
                <Text testTag="hint" visible={!isNarrow()} role="small" tone="faint" maxLines={1} text={c.hint} />
              }
              onPress={() => props.onChoose(c)}
            />
          )}
        </For>
      </Scroll>
    </Card>
  )
}

/** A file on its way into the message: how far it is, that it is there, or why it cannot go. */
export function Going(props: { of: Attached; onOut: () => void }) {
  const on = () => !props.of.error && !props.of.file
  const how = () => {
    const { error, part, size: bytes } = props.of
    return error ?? (on() ? `${Math.round(part * 100)}% of ${size(bytes)}` : size(bytes))
  }
  return (
    <Card
      testTag={`attached-${props.of.id}`}
      padding={[6, 4, 6, 6]}
      gap={6}
      width={240}
      tone={props.of.error ? 'danger' : 'default'}
    >
      <Row gap={10} align="center">
        <Show
          when={props.of.preview}
          fallback={
            <Avatar
              name=""
              shape="rounded"
              icon={props.of.error ? 'circle-alert' : fileIcon(props.of)}
              size={44}
              a11yLabel="File"
            />
          }
        >
          <Image src={props.of.preview ?? ''} width={44} height={44} radius={8} fit="cover" a11yLabel="Picture" />
        </Show>
        <Column gap={0} weight={1}>
          <Text role="smallStrong" maxLines={1} overflow="middle" text={props.of.name} />
          <Text testTag="how" role="small" tone={props.of.error ? 'danger' : 'faint'} maxLines={2} text={how()} />
        </Column>
        <IconButton
          testTag={`take-out-${props.of.id}`}
          icon="x"
          label={`Take ${props.of.name} out`}
          size={32}
          tone="faint"
          onPress={props.onOut}
        />
      </Row>
      <Progress visible={on()} value={props.of.part} />
    </Card>
  )
}
