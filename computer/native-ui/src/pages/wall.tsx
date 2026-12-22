/**
 * The opening on a phone (D11 A): the computer in use, large, as it was a
 * moment ago, with the pointer where it was last pressed; the others under it,
 * and what was done on all of them.
 */
import {
  Button,
  Card,
  Column,
  Divider,
  IconButton,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { mayTake, push } from '../actions'
import { type Group, triedText } from '../model/acts'
import type { Session } from '../model/api'
import { asks, MINUTE, SECOND } from '../model/words'
import {
  acts,
  grouped,
  inUse,
  load,
  nameOf,
  needsYou,
  sessions,
  setChosen,
  since,
  stuck,
  usePicture,
  waiting,
  wall,
} from '../store'
import {
  ActRow,
  AskedRow,
  Blind,
  Each,
  More,
  Notice,
  Quiet,
  Section,
  SIDE,
  Since,
  StateLine,
  stateOf,
  Thumb,
  tall,
  useAimed,
  Waiting,
} from '../ui'
import { First } from './add'

/** How old the picture of the one on top may be. */
const PREVIEW_MS = 2 * SECOND
/** How many rows of what they did the wall shows; the rest is a page away. */
const ROWS = 6

export const openText = (): string => {
  const all = sessions() ?? []
  if (!all.length) return 'None is open yet'
  const used = all.filter(inUse).length
  return used ? `${all.length} open, ${used} in use` : `${all.length} open`
}

export const go = {
  live: (s: Session) => push('live', { session: s.session }),
  wheel: (s: Session) =>
    void mayTake(s).then(
      (may) => may && push('wheel', { session: s.session, ...(s.hold ? { over: s.hold.since } : {}) }),
    ),
  task: (s: Session) => push('task', { session: s.session }),
  did: (params: { computer?: string; act?: string } = {}) => push('did', params),
}

type Line = { at: number; group: Group; asks?: undefined } | { at: number; asks: Session; group?: undefined }
/** What was done, and the tasks that stopped to ask, the newest first. */
const lines = (): Line[] =>
  [
    ...wall()
      .filter(asks)
      .map((s): Line => ({ at: s.run?.endedAt ?? 0, asks: s })),
    ...grouped()
      .slice(0, ROWS)
      .map((group): Line => ({ at: group.act.at, group })),
  ]
    .sort((a, b) => b.at - a.at)
    .slice(0, ROWS)

export function WallPage() {
  /** One that needs the person is named; more of them are a page of their own. */
  const notice = () => {
    const all = waiting()
    if (all.length > 1) return { text: `${all.length} computers need you`, go: () => push('now') }
    const [one] = all
    if (!one) return null
    const st = stuck(one)
    if (st) return { text: `${triedText(st)} on ${nameOf(one)} changed nothing`, go: () => go.live(one) }
    return { text: `Your task on ${nameOf(one)} waits for an answer`, go: () => go.task(one) }
  }
  const noticed = useAimed(notice, (n) => n?.text ?? '')
  return (
    <Page
      title="Computer"
      subtitle={sessions() ? openText() : undefined}
      actions={
        <>
          <IconButton testTag="did" icon="history" label="What they did" onPress={() => go.did()} />
          <IconButton testTag="add" icon="plus" label="Open a computer" onPress={() => push('add')} />
        </>
      }
    >
      <Show when={sessions()} fallback={<Waiting />}>
        <Show when={wall()[0]?.session} keyed fallback={<First />}>
          {(top: string) => {
            const main = () => wall().find((s) => s.session === top) ?? wall()[0]
            return (
              <Scroll weight={1} onRefresh={() => void load()} testTag="wall">
                <Column gap={16} padding={[16, 0]}>
                  <Column gap={16} padding={[0, SIDE]}>
                    <Show when={notice()?.text}>
                      <Notice testTag="notice" text={notice()?.text ?? ''} onPress={() => noticed()?.go()} />
                    </Show>
                    <Main of={main()} />
                  </Column>
                  <Show when={wall().length > 1}>
                    <Others />
                  </Show>
                  <Section testTag="acts" title="WHAT THEY DID" aside={<Since at={since()} />}>
                    <Show
                      when={acts().length}
                      fallback={<Quiet>Nothing yet. What is clicked and typed on them shows up here.</Quiet>}
                    >
                      <Column>
                        <Each of={lines()} by={(line) => line.asks?.session ?? line.group?.act.id ?? ''}>
                          {(line) => {
                            const { asks, group } = untrack(line)
                            return asks ? (
                              <AskedRow of={line().asks ?? asks} onPress={() => go.task(asks)} />
                            ) : (
                              <ActRow
                                group={line().group ?? group}
                                named
                                onPress={() => go.did({ computer: group.act.computer, act: group.act.id })}
                              />
                            )
                          }}
                        </Each>
                      </Column>
                    </Show>
                  </Section>
                </Column>
              </Scroll>
            )
          }}
        </Show>
      </Show>
    </Page>
  )
}

/** The one on top: its screen is the button. */
function Main(props: { of: Session }) {
  // A picture now and then: a live one would keep the computer busy, and use up a phone's data, for a page to choose from.
  const picture = usePicture(() => props.of, PREVIEW_MS)
  const width = () => iii.env.width - 2 * SIDE - 2
  return (
    <Card testTag="main" onPress={() => go.live(props.of)} gap={0} padding={1}>
      <Show when={props.of.sees} fallback={<Blind of={props.of} height={160} />}>
        <Thumb of={props.of} picture={picture()} width={width()} height={tall(props.of, width())} pointed />
      </Show>
      <Row gap={8} align="center" padding={[12, 8, 12, 14]}>
        <Column weight={1} gap={2}>
          <Text role="heading" maxLines={1} testTag="main-name">
            {nameOf(props.of)}
          </Text>
          <StateLine of={props.of} testTag="main-state" lines={2} />
        </Column>
        <Show
          when={asks(props.of)}
          fallback={
            <Button testTag="wheel" kind="primary" visible={props.of.sees} onPress={() => go.wheel(props.of)}>
              Take the wheel
            </Button>
          }
        >
          <Button testTag="answer" kind="primary" onPress={() => go.task(props.of)}>
            Answer
          </Button>
        </Show>
        <More of={props.of} />
      </Row>
    </Card>
  )
}

function Others() {
  const need = () => wall().slice(1).filter(needsYou).length
  return (
    <Section
      testTag="others"
      title="THE OTHERS"
      aside={
        <Text role="small" tone="muted" visible={need() > 0} testTag="others-need">
          {need() === 1 ? '1 needs you' : `${need()} need you`}
        </Text>
      }
    >
      <Column>
        <Each of={wall().slice(1)} by={(s) => s.session}>
          {(s, i) => (
            <>
              <Show when={i() > 0}>
                <Divider />
              </Show>
              <Other of={s()} />
            </>
          )}
        </Each>
      </Column>
    </Section>
  )
}

/** A press brings it to the top. */
function Other(props: { of: Session }) {
  const picture = usePicture(() => props.of, MINUTE)
  return (
    <ListRow
      testTag={`other-${props.of.session}`}
      title={nameOf(props.of)}
      subtitle={stuck(props.of) ? 'Stuck' : stateOf(props.of).text}
      subtitleTone={needsYou(props.of) ? 'attention' : undefined}
      onPress={() => setChosen(props.of.session)}
      leading={
        <Column padding={[8, 0]}>
          <Thumb of={props.of} picture={picture()} width={96} height={60} />
        </Column>
      }
      trailing={
        <Show when={asks(props.of)}>
          <Button testTag={`answer-${props.of.session}`} kind="outline" small onPress={() => go.task(props.of)}>
            Answer
          </Button>
        </Show>
      }
    />
  )
}
