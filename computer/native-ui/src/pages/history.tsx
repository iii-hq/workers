/** What was done on one desktop, picture by picture: before and after each action. */

import {
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  IconButton,
  iii,
  type JsonObject,
  List,
  onCleanup,
  Page,
  Row,
  Segmented,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { feedOf, nameFor, openedAt } from '../state'
import { clock } from '../words'
import { ActionRow, type ActionRowItem, actionItem, outcomeOf, Shot } from './parts'

const STEP_MS = 1100

export function HistoryPage(props: { params: JsonObject }) {
  const id = String(props.params.session ?? '')
  const feed = feedOf(id)
  const wide = () => iii.env.windowClass === 'wide'
  const [picked, setPicked] = createSignal<string | null>(
    typeof props.params.action === 'string' ? props.params.action : null,
  )
  const [after, setAfter] = createSignal(true)
  const [onlyNothing, setOnlyNothing] = createSignal(false)
  const [playing, setPlaying] = createSignal(false)

  const nothing = createMemo(() => feed.actions().filter((a) => a.outcome === 'nothing'))
  const shown = createMemo(() => (onlyNothing() ? nothing() : feed.actions()))
  const action = createMemo(() => shown().find((a) => a.key === picked()) ?? shown()[0])

  const rows = createList<ActionRowItem & { [key: string]: string | boolean }>({ key: 'key' })
  createEffect(() => rows.set(shown().map((a) => ({ ...actionItem(a, '', a.key === action()?.key) }))))

  // Oldest to newest, one a second; a pick by hand stops it.
  createEffect(() => {
    if (!playing()) return
    const timer = setInterval(() => {
      const all = shown()
      const at = all.findIndex((a) => a.key === action()?.key)
      if (at <= 0) setPlaying(false)
      else setPicked(all[at - 1].key)
    }, STEP_MS)
    onCleanup(() => clearInterval(timer))
  })
  const play = () => {
    if (playing()) return setPlaying(false)
    const all = shown().filter((a) => a.before)
    // From the start, unless there is something newer than the one shown.
    if (action()?.key === shown()[0]?.key && all.length > 0) setPicked(all[all.length - 1].key)
    setPlaying(true)
  }
  const pick = (item?: ActionRowItem) => {
    setPlaying(false)
    if (item) setPicked(item.key)
  }

  const picture = () => {
    const a = action()
    return a ? ((after() ? a.after : a.before) ?? null) : null
  }
  const width = () => (wide() ? Math.min((iii.env.width || 900) - 32, 900) : iii.env.width || 390)

  return (
    <Page testTag="history" title="What it did" subtitle={`${nameFor(id)}, since ${clock(openedAt)}`}>
      <Show
        when={feed.actions().length > 0}
        fallback={
          <EmptyState
            testTag="history-empty"
            icon="history"
            title="Nothing yet"
            description={`What agents do on ${nameFor(id)} from now on shows here, with a picture before and after.`}
          />
        }
      >
        <Column align="center">
          <Shot
            testTag="history-picture"
            src={picture()}
            desktop={action() ?? { width: 0, height: 0 }}
            width={width()}
            maxHeight={wide() ? 420 : 320}
            point={action()?.point}
          />
        </Column>
        <Row gap={10} padding={[12, 16, 10, 16]} align="center">
          <IconButton
            testTag="play"
            icon={playing() ? 'square' : 'play'}
            label={playing() ? 'Stop' : 'Play them one by one'}
            size={44}
            onPress={play}
          />
          <Column weight={1} gap={2}>
            <Text role="strong" maxLines={1}>
              {action()?.title ?? ''}
            </Text>
            <Text role="small" tone={action()?.outcome === 'nothing' ? 'attention' : 'muted'} maxLines={1}>
              {action() ? [clock(action().at), outcomeOf(action())].filter(Boolean).join(', ') : ''}
            </Text>
          </Column>
          <Segmented
            testTag="before-after"
            width={156}
            options={['Before', 'After']}
            selected={after() ? 1 : 0}
            onSelect={(i: number) => setAfter(i === 1)}
          />
        </Row>
        <Row gap={8} padding={[0, 16, 8, 16]}>
          <Chip testTag="everything" selected={!onlyNothing()} onPress={() => setOnlyNothing(false)}>
            Everything
          </Chip>
          <Chip
            testTag="only-nothing"
            selected={onlyNothing()}
            enabled={nothing().length > 0}
            onPress={() => setOnlyNothing(true)}
          >
            {`Changed nothing ${nothing().length}`}
          </Chip>
        </Row>
        <List
          testTag="actions"
          weight={1}
          dividers
          source={rows}
          templates={[(row) => <ActionRow item={row as unknown as ActionRowItem} onPress={pick} />]}
        />
      </Show>
    </Page>
  )
}
