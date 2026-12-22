/**
 * What the computers put on Home: the one in use, who needs the person, what
 * was done, every screen, and the last minutes. They read what the pages
 * read (one VM, one store). The pictures are the newest the worker has, a
 * minute old at most: a live screen on Home would keep the computer busy.
 */
import {
  Button,
  Column,
  createMemo,
  defineWidget,
  For,
  type JSX,
  Row,
  Show,
  Spinner,
  Text,
  Timeline,
  Timestamp,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { push } from './actions'
import type { Stuck } from './model/acts'
import type { Session } from './model/api'
import { actions, asks, MINUTE } from './model/words'
import {
  actsOf,
  cutFrom,
  grouped,
  keeps,
  loadError,
  nameOf,
  needsYou,
  now,
  sessions,
  stuck,
  useComputers,
  usePicture,
  useTask,
  waiting,
  wall,
} from './store'
import { ActRow, Each, StateLine, stateOf, stuckText, Thumb, Touched, useAimed } from './ui'

/** The view once the worker answered; before that, why not. */
const Ready = (props: { children: JSX.Element }) => (
  <Show
    when={sessions()}
    fallback={
      <Column weight={1} align="center" justify="center">
        <Show when={loadError()} fallback={<Spinner />}>
          <Text role="small" tone="muted" align="center" maxLines={4} testTag="widget-error">
            {loadError()}
          </Text>
        </Show>
      </Column>
    }
  >
    {props.children}
  </Show>
)
const Empty = (props: { children: string }) => (
  <Column weight={1} justify="center">
    <Text tone="muted" align="center" maxLines={3} testTag="widget-empty">
      {props.children}
    </Text>
  </Column>
)
const NONE = 'No computer is open'

/** From Home the page is asked for with nothing taken from anybody: the page of the wheel says whose it is. */
const open = (page: string, s: Session) => push(page, { session: s.session })

export const one = defineWidget({
  title: 'On a computer',
  icon: 'monitor',
  blurb: 'The computer in use, and what is being done on it.',
  sizes: ['S', 'L'],
  size: 'L',
  view: One,
})
function One() {
  useComputers()
  const w = useWidget()
  const main = () => wall()[0]
  const picture = usePicture(main, MINUTE)
  const large = () => w.size() === 'L'
  // Here the one in use takes its place by itself: a press is for the one that was there.
  const pressed = useAimed(main, (s) => s?.session ?? '')
  const go = (page: string) => {
    const s = pressed()
    if (s) open(page, s)
  }
  /** Under the picture: two lines, and at L a row of buttons. */
  const height = () => Math.max(48, Math.min(w.box().w / 1.6, w.box().h - (large() ? 88 : 42)))
  return (
    <Widget
      testTag="one"
      title={main() ? nameOf(main()) : undefined}
      open={main() ? 'live' : 'root'}
      openParams={main() ? { session: main().session } : undefined}
    >
      <Ready>
        <Show when={main()} fallback={<Empty>{NONE}</Empty>}>
          {(s) => (
            <Column weight={1} gap={8}>
              <Thumb of={s()} picture={picture()} width={w.box().w} height={height()} pointed />
              <Show when={stuck(s())} fallback={<StateLine of={s()} testTag="state" />}>
                <Text role="small" tone="attention" maxLines={1} testTag="state">
                  {large() ? (stuckText(s()) ?? '') : 'Stuck'}
                </Text>
              </Show>
              <Show when={large()}>
                <Row gap={8}>
                  <Button testTag="larger" kind="outline" onPress={() => go('live')}>
                    Larger
                  </Button>
                  <Button testTag="wheel" kind="primary" weight={1} visible={s().sees} onPress={() => go('wheel')}>
                    Take the wheel
                  </Button>
                </Row>
              </Show>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

export const needs = defineWidget({
  title: 'Needs you',
  icon: 'message-circle-question-mark',
  blurb: 'A task that asks, or clicks that change nothing.',
  sizes: ['S', 'M'],
  size: 'M',
  view: Needs,
})
function Needs() {
  useComputers()
  const w = useWidget()
  const first = () => waiting()[0]
  const said = () => (waiting().length === 1 ? 'computer needs you' : 'computers need you')
  return (
    <Widget
      testTag="needs"
      title={w.size() === 'M' && first() ? nameOf(first()) : undefined}
      badge={w.size() === 'M' && waiting().length > 1 ? `1 of ${waiting().length}` : null}
      tone={waiting().length ? 'attention' : 'default'}
      open={waiting().length ? 'now' : 'root'}
    >
      <Ready>
        <Show
          when={w.size() === 'M' && first()}
          fallback={
            <Column weight={1} justify="end">
              <Text role="display" testTag="count">
                {String(waiting().length)}
              </Text>
              <Text role="small" tone={waiting().length ? 'default' : 'muted'} maxLines={2}>
                {said()}
              </Text>
            </Column>
          }
        >
          {(s) => <First of={s()} width={w.box().w} height={w.box().h} />}
        </Show>
      </Ready>
    </Widget>
  )
}

/** The question, or the place where nothing happens, and what to do about it. */
function First(props: { of: Session; width: number; height: number }) {
  const task = useTask(() => props.of)
  const picture = usePicture(() => props.of, MINUTE)
  const width = () => Math.round(Math.min(props.width * 0.42, props.height * 1.6))
  const st = (): Stuck | null => (asks(props.of) ? null : stuck(props.of))
  const pressed = useAimed(
    () => props.of,
    (s) => `${s.session} ${asks(s)}`,
  )
  return (
    <Row weight={1} gap={12} align="stretch">
      <Show when={st()} fallback={<Thumb of={props.of} picture={picture()} width={width()} height={props.height} />}>
        {(s) => <Touched act={s().act} width={width()} height={props.height} />}
      </Show>
      <Column weight={1} gap={8}>
        <Text role="strong" maxLines={2} testTag="needs-text">
          {st()
            ? (stuckText(props.of) ?? '')
            : task()?.asks
              ? `What goes in “${task()?.asks}”?`
              : 'It waits for an answer'}
        </Text>
        <Column weight={1} />
        <Button
          testTag="needs-go"
          kind={st() ? 'outline' : 'primary'}
          small
          width={-1}
          onPress={() => open(asks(pressed()) ? 'task' : 'wheel', pressed())}
        >
          {st() ? 'Take the wheel' : 'Answer'}
        </Button>
      </Column>
    </Row>
  )
}

export const did = defineWidget({
  title: 'What they did',
  icon: 'history',
  blurb: 'The last things clicked and typed, with what they touched.',
  sizes: ['M', 'L'],
  size: 'L',
  view: Did,
})
const ROW = 62
function Did() {
  useComputers()
  const w = useWidget()
  const rows = createMemo(() => grouped().slice(0, Math.max(1, Math.floor(w.box().h / ROW))))
  return (
    <Widget testTag="did" open="did">
      <Ready>
        <Show
          when={rows().length}
          fallback={
            <Empty>
              {keeps().enabled ? 'Nothing on the list from the last day' : 'What they do is not remembered'}
            </Empty>
          }
        >
          <Column>
            <Each of={rows()} by={(g) => g.act.id}>
              {(g) => (
                <ActRow
                  group={g()}
                  named={(sessions() ?? []).length > 1}
                  pictured
                  onPress={() => push('did', { computer: g().act.computer, act: g().act.id })}
                />
              )}
            </Each>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

export const screens = defineWidget({
  title: 'Every computer',
  icon: 'layout-grid',
  blurb: 'The open ones side by side: who is stuck, who waits.',
  sizes: ['M', 'L'],
  size: 'M',
  view: Screens,
})
function Screens() {
  useComputers()
  const w = useWidget()
  const GAP = 12
  const across = 3
  const width = () => Math.floor((w.box().w - (across - 1) * GAP) / across)
  /** A picture, a name and a line of state. */
  const tall = () => Math.min(width() / 1.6, w.box().h - 44)
  const lines = () => {
    const fit = Math.max(1, Math.floor((w.box().h + GAP) / (tall() + 44 + GAP)))
    const all = wall().slice(0, fit * across)
    return Array.from({ length: Math.ceil(all.length / across) }, (_, i) => all.slice(i * across, (i + 1) * across))
  }
  return (
    <Widget testTag="screens" badge={sessions() ? `${wall().length} open` : null}>
      <Ready>
        <Show when={wall().length} fallback={<Empty>{NONE}</Empty>}>
          <Column gap={GAP}>
            <For each={lines()}>
              {(line) => (
                <Row gap={GAP} align="start">
                  <For each={line}>{(s) => <Small of={s} width={width()} height={tall()} />}</For>
                </Row>
              )}
            </For>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
function Small(props: { of: Session; width: number; height: number }) {
  const picture = usePicture(() => props.of, MINUTE)
  const said = () => (stuck(props.of) ? 'Stuck' : asks(props.of) ? 'Waits for you' : stateOf(props.of).text)
  return (
    <Column width={props.width} gap={2}>
      <Thumb of={props.of} picture={picture()} width={props.width} height={props.height} />
      <Text role="smallStrong" maxLines={1}>
        {nameOf(props.of)}
      </Text>
      <Text role="small" tone={needsYou(props.of) ? 'attention' : 'muted'} maxLines={1}>
        {said()}
      </Text>
    </Column>
  )
}

const SPAN = 5 * MINUTE
export const minutes = defineWidget({
  title: 'The last 5 minutes',
  icon: 'monitor',
  blurb: 'When the computer in use was clicked and typed on.',
  sizes: ['M'],
  size: 'M',
  view: Minutes,
})
function Minutes() {
  useComputers()
  const main = () => wall()[0]
  const recent = createMemo(() => {
    const s = main()
    return s ? actsOf(s.computer).filter((a) => a.at > now() - SPAN) : []
  })
  const cut = () => cutFrom(now() - SPAN)
  return (
    <Widget
      testTag="minutes"
      badge={main() && recent().length ? `${recent().length}${cut() ? '+' : ''} on ${nameOf(main())}` : null}
      open={main() ? 'did' : 'root'}
      openParams={main() ? { computer: main().computer } : undefined}
    >
      <Ready>
        <Show when={main()} fallback={<Empty>{NONE}</Empty>}>
          {(s) => (
            <Column weight={1} gap={4} justify="center">
              <Timeline
                testTag="marks"
                a11yLabel={`${actions(recent().length, cut())} on ${nameOf(s())} in the last 5 minutes`}
                width={-1}
                dense
                labelWidth={0}
                from={now() - SPAN}
                to={now()}
                tracks={[
                  { id: s().computer, label: nameOf(s()), marks: recent().map((a) => ({ at: a.at, id: a.id })) },
                ]}
                highlights={nowhere(s())}
              />
              <Row>
                <Timestamp at={now() - SPAN} style="time" role="codeSmall" tone="muted" />
                <Text role="codeSmall" tone="muted" weight={1} align="end">
                  now
                </Text>
              </Row>
              <Text role="small" tone={stuck(s()) ? 'attention' : 'muted'} maxLines={1} testTag="minutes-said">
                {stuckText(s()) ?? stateOf(s()).text}
              </Text>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

/** The time in which nothing came of what was tried. */
function nowhere(s: Session) {
  const st = stuck(s)
  if (!st) return []
  const from = actsOf(s.computer)[st.count - 1]?.at ?? st.act.at
  return [{ at: from, for: Math.max(1, st.act.at - from), tone: 'attention' as const, label: 'Nothing changed' }]
}
