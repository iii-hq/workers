/**
 * The wall: who needs the person first, then the desktop in use, big and
 * live, the others under it, and the last things done on all of them.
 */

import {
  Button,
  Card,
  Column,
  createMemo,
  createRoot,
  For,
  IconButton,
  Image,
  iii,
  ListRow,
  Row,
  Scroll,
  Show,
  Spacer,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Desktop } from '../api'
import {
  type Action,
  control,
  desktops,
  feedOf,
  nameFor,
  openedAt,
  select,
  selected,
  stuckOn,
  stuckTitle,
  taskOf,
} from '../state'
import { clock } from '../words'
import { closeDesktop, openControl } from './actions'
import { ActionRow, actionItem, Section, Shot, Warning } from './parts'

/** Another desktop takes the big place only once this one has been quiet for a while: nothing jumps. */
const QUIET_MS = 20_000
const lastAt = (id: string): number => feedOf(id).actions()[0]?.at ?? 0

/** The desktop in the big place: the one last used. */
export const mainDesktop = createRoot(() =>
  createMemo<Desktop | undefined>((shown) => {
    const all = desktops()
    if (all.length === 0) return undefined
    const used = (d: Desktop) => Math.max(lastAt(d.id), d.usedAt)
    const newest = all.reduce((a, b) => (used(b) > used(a) ? b : a))
    const now = all.find((d) => d.id === shown?.id)
    return now && used(newest) - used(now) < QUIET_MS ? now : newest
  }),
)

/** What the line under a desktop's name says; the time beside it is the host's. */
export function statusOf(id: string): { text: string; at: number | null; tone: 'ok' | 'warn' | 'accent' | 'ink' } {
  const d = desktops().find((x) => x.id === id)
  if (control()?.session === id) return { text: 'You are in control', at: null, tone: 'accent' }
  if (d?.controlled) return { text: 'Someone is in control', at: null, tone: 'accent' }
  if (taskOf(id)?.asks) return { text: 'Waits for your answer', at: null, tone: 'warn' }
  if (taskOf(id)?.running) return { text: 'Doing your task', at: null, tone: 'ok' }
  if (d?.coordinates.supported === false) return { text: 'No picture of this one', at: null, tone: 'ink' }
  const [last] = feedOf(id).actions()
  if (!last) return { text: 'Quiet', at: null, tone: 'ink' }
  return { text: last.title, at: last.at, tone: Date.now() - last.at < 60_000 ? 'ok' : 'ink' }
}

export function Status(props: { id: string }) {
  const s = () => statusOf(props.id)
  return (
    <Row gap={6} align="center">
      <StatusDot tone={s().tone} size={7} />
      <Text role="small" tone={s().tone === 'warn' ? 'attention' : 'muted'} maxLines={1}>
        {s().text}
      </Text>
      <Show when={s().at !== null}>
        <Timestamp at={s().at ?? 0} style="relative" role="small" tone="faint" />
      </Show>
    </Row>
  )
}

const GUTTER = 16

export function Wall() {
  const wide = () => iii.env.windowClass === 'wide'
  // 0 on an older iii app: a phone's width then.
  const width = () => (wide() ? 360 : iii.env.width || 390) - 2 * GUTTER
  const main = mainDesktop
  const others = createMemo(() => desktops().filter((d) => d.id !== main()?.id))
  const stuck = createMemo(() =>
    desktops().flatMap((d) => {
      const row = stuckOn(feedOf(d.id).actions())
      return row ? [{ id: d.id, title: stuckTitle(row) }] : []
    }),
  )
  const asking = createMemo(() => desktops().filter((d) => taskOf(d.id)?.asks))
  const recent = createMemo(() =>
    desktops()
      .flatMap((d) => feedOf(d.id).actions().slice(0, 6))
      .sort((a: Action, b: Action) => b.at - a.at)
      .slice(0, 6),
  )

  return (
    <Scroll weight={1} testTag="wall">
      <Show when={asking().length + stuck().length > 0}>
        <Column gap={8} padding={[14, GUTTER, 0, GUTTER]}>
          <For each={asking()}>
            {(d) => (
              <Warning
                testTag="asks"
                title={`What goes in “${taskOf(d.id)?.asks}”?`}
                detail={`Your task on ${nameFor(d.id)} waits for you`}
                onPress={() => void iii.nav.push('task', { session: d.id })}
              />
            )}
          </For>
          <For each={stuck()}>
            {(s) => (
              <Warning
                testTag="stuck"
                title={`${s.title} on ${nameFor(s.id)}`}
                detail="The agent may be stuck"
                onPress={() => select(s.id)}
              />
            )}
          </For>
        </Column>
      </Show>

      <Show when={main()} keyed>
        {(d: Desktop) => (
          <Column padding={[14, GUTTER, 0, GUTTER]}>
            <Card
              testTag="main"
              padding={0.5}
              gap={0}
              selected={wide() && selected() === d.id}
              onPress={() => select(d.id)}
            >
              <Shot
                testTag="main-picture"
                src={feedOf(d.id).picture()?.src ?? null}
                desktop={d}
                width={width() - 2}
                maxHeight={460}
                radius={11}
              />
              <Row padding={[12, 8, 12, 14]} gap={8} align="center">
                <Column weight={1} gap={3}>
                  <Text role="strong" maxLines={1}>
                    {nameFor(d.id)}
                  </Text>
                  <Status id={d.id} />
                </Column>
                <Show when={!wide()}>
                  <Button testTag="main-take" kind="primary" enabled={takeable(d)} onPress={() => openControl(d.id)}>
                    Take control
                  </Button>
                </Show>
                <IconButton
                  testTag="main-menu"
                  icon="ellipsis-vertical"
                  label={`More for ${nameFor(d.id)}`}
                  onPress={() => void desktopMenu(d.id)}
                />
              </Row>
            </Card>
          </Column>
        )}
      </Show>

      <Show when={others().length > 0}>
        <Section title="The others" />
        <For each={others()}>{(d) => <OtherRow d={d} />}</For>
      </Show>

      <Show when={recent().length > 0}>
        <Section title="What they did" note={`Since ${clock(openedAt)}`} />
        <For each={recent()}>
          {(a) => (
            <ActionRow
              item={actionItem(a, desktops().length > 1 ? nameFor(a.session) : '')}
              onPress={() => void iii.nav.push('history', { session: a.session, action: a.key })}
            />
          )}
        </For>
      </Show>
      <Spacer height={24} />
    </Scroll>
  )
}

export const takeable = (d: Desktop | undefined): boolean =>
  iii.env.online && !!d && d.coordinates.supported && (!d.controlled || control()?.session === d.id)

function OtherRow(props: { d: Desktop }) {
  const src = () => feedOf(props.d.id).picture()?.src
  return (
    <ListRow
      testTag="other"
      title={nameFor(props.d.id)}
      subtitle={statusOf(props.d.id).text}
      selected={iii.env.windowClass === 'wide' && selected() === props.d.id}
      onPress={() => select(props.d.id)}
      onLongPress={() => void desktopMenu(props.d.id)}
      leading={
        <Show when={src()} fallback={<Text role="small" tone="faint" width={84} align="center" text="No picture" />}>
          <Image src={src() ?? ''} width={84} height={53} fit="cover" radius={6} />
        </Show>
      }
      trailing={
        <Show when={taskOf(props.d.id)?.asks} fallback={null}>
          <Button small onPress={() => void iii.nav.push('task', { session: props.d.id })}>
            Answer
          </Button>
        </Show>
      }
    />
  )
}

async function desktopMenu(id: string): Promise<void> {
  const d = desktops().find((x) => x.id === id)
  if (!d) return
  const items: [Parameters<typeof iii.ui.actionMenu>[1]['actions'][number], () => unknown][] = [
    [{ label: 'Watch', icon: 'monitor' }, () => select(id)],
    ...(takeable(d)
      ? [[{ label: 'Take control', icon: 'hand' }, () => openControl(id)] as (typeof items)[number]]
      : []),
    ...(d.semantic.supported
      ? [
          [
            { label: 'Give it a task', icon: 'sparkles' },
            () => iii.nav.push('task', { session: id }),
          ] as (typeof items)[number],
        ]
      : []),
    [{ label: 'What it did', icon: 'history' }, () => iii.nav.push('history', { session: id })],
    [{ label: 'Close it…', icon: 'x', destructive: true }, () => closeDesktop(id)],
  ]
  const choice = await iii.ui.actionMenu(null, { title: nameFor(id), actions: items.map(([a]) => a) })
  await items[choice]?.[1]()
}
