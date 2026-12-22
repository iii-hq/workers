/**
 * The other opening (D11 B): what needs the person, one card each, with what
 * to do about it; and what was done, by the marks of time. The wall of
 * screens is one press away.
 */
import {
  type Accessor,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  IconButton,
  iii,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { push } from '../actions'
import { groups } from '../model/acts'
import type { Session, Task } from '../model/api'
import { asks } from '../model/words'
import { acts, load, machineOf, nameOf, sessions, stuck, useTask, waiting, wall } from '../store'
import { ActRow, Each, Quiet, Section, SIDE, stuckText, Touched, Waiting } from '../ui'
import { First } from './add'
import { Bars } from './did'
import { Ask } from './task'
import { go, openText } from './wall'

/** How many of the last things done are listed; the strip has more. */
const ROWS = 8
const BARS = 56

const COUNTS = ['', 'One computer needs you', 'Two computers need you', 'Three computers need you']

export function NowPage() {
  const title = () => COUNTS[waiting().length] || `${waiting().length} computers need you`
  return (
    <Page
      title="Computer"
      subtitle={sessions() ? openText() : undefined}
      actions={
        <>
          <IconButton
            testTag="every-screen"
            icon="layout-grid"
            label="Every screen"
            onPress={() => iii.nav.popToRoot()}
          />
          <IconButton testTag="add" icon="plus" label="Open a computer" onPress={() => push('add')} />
        </>
      }
    >
      <Show when={sessions()} fallback={<Waiting />}>
        <Show when={wall().length} fallback={<First />}>
          <Scroll weight={1} onRefresh={() => void load()} testTag="now">
            <Column gap={16} padding={[16, 0, 24, 0]}>
              <Column gap={12} padding={[0, SIDE]}>
                <Text role="title" size={26} testTag="need">
                  {waiting().length ? title() : 'Nobody needs you'}
                </Text>
                <Text tone="muted" visible={!waiting().length} testTag="calm">
                  A task that asks for a text, or clicks that change nothing, show up here.
                </Text>
                <Each of={waiting()} by={(s) => s.session}>
                  {(s) => (
                    <Show when={asks(s())} fallback={<Stuck of={s()} />}>
                      <Asks of={s()} />
                    </Show>
                  )}
                </Each>
              </Column>
              <Did />
            </Column>
          </Scroll>
        </Show>
      </Show>
    </Page>
  )
}

function Asks(props: { of: Session }) {
  const task = useTask(() => props.of)
  return <Show when={task()}>{(t: Accessor<Task>) => <Ask of={props.of} task={t()} wide />}</Show>
}

/** One that goes on without getting anywhere, with the place it does it at. */
export function Stuck(props: { of: Session }) {
  return (
    <Show when={stuck(props.of)}>
      {(st) => (
        <Card tone="attention" testTag={`stuck-${props.of.session}`} onPress={() => go.live(props.of)}>
          <Row gap={12} align="center">
            <Touched act={st().act} width={104} height={66} />
            <Column weight={1} gap={2}>
              <Text role="strong" maxLines={1}>
                {nameOf(props.of)}
              </Text>
              <Text role="small" tone="attention" maxLines={2}>
                {stuckText(props.of) ?? ''}
              </Text>
            </Column>
            <Button testTag="help" kind="outline" small visible={props.of.sees} onPress={() => go.wheel(props.of)}>
              Help it
            </Button>
          </Row>
        </Card>
      )}
    </Show>
  )
}

/** A strip of marks, and what was done around the one that was pressed. */
function Did() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const shown = createMemo(() => acts().slice(0, BARS))
  const rows = createMemo(() => {
    const at = Math.max(
      0,
      shown().findIndex((a) => a.id === picked()),
    )
    return groups(shown().slice(at, at + 24), machineOf).slice(0, ROWS)
  })
  return (
    <Section
      testTag="acts"
      title="WHAT THEY DID"
      aside={
        <Text role="small" tone="muted" visible={shown().length > 1}>
          Press a mark
        </Text>
      }
    >
      <Show
        when={shown().length}
        fallback={<Quiet>Nothing yet. What is clicked and typed on them shows up here.</Quiet>}
      >
        <Column gap={4} padding={[0, SIDE]}>
          <Bars acts={shown()} places={BARS} picked={picked() ?? undefined} onPick={(a) => setPicked(a.id)} />
          <Row align="center">
            <Timestamp at={shown()[shown().length - 1]?.at ?? null} style="time" role="codeSmall" tone="muted" />
            <Text weight={1} />
            <Timestamp at={shown()[0]?.at ?? null} style="time" role="codeSmall" tone="muted" />
          </Row>
        </Column>
        <Column>
          <Each of={rows()} by={(g) => g.act.id}>
            {(g) => (
              <ActRow
                group={g()}
                named
                pictured
                selected={g().act.id === picked()}
                onPress={() => go.did({ computer: g().act.computer, act: g().act.id })}
              />
            )}
          </Each>
        </Column>
        <Row padding={[0, 8]}>
          <Button testTag="all" kind="ghost" small onPress={() => go.did()}>
            All of it
          </Button>
        </Row>
      </Show>
    </Section>
  )
}
