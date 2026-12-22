/** One desktop, live: watch it, see what was done, stop it or take control. */

import {
  Button,
  Card,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  IconButton,
  iii,
  List,
  Page,
  RemoteScreen,
  Row,
  Show,
  Spacer,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { WATCH_WIRE } from '../api'
import { control, desktopOf, feedOf, nameFor, openedAt, stuckOn, stuckTitle, taskOf } from '../state'
import { clock } from '../words'
import { closeDesktop, openControl } from './actions'
import { ActionRow, type ActionRowItem, actionItem, fitBox, Section, Shot, Warning } from './parts'
import { Status, takeable } from './wall'

/** The list beside this page on a wide window (`ListDetail`). */
const LIST_WIDTH = 360

export function ComputerPage(props: { id: string }) {
  const id = props.id
  const feed = feedOf(id)
  const d = () => desktopOf(id)
  const wide = () => iii.env.windowClass === 'wide'
  /** Room for the actions beside the picture: a tablet on its side, a Mac. */
  const beside = () => wide() && iii.env.width >= 1160
  /** A wide but short window (a Duo, open): the picture takes the room, the actions are one tap away. */
  const short = () => wide() && !beside() && iii.env.height < 800
  const [viewError, setViewError] = createSignal<string | null>(null)
  const [live, setLive] = createSignal(true)

  const height = () =>
    fitBox(d()?.width ?? 0, d()?.height ?? 0, (iii.env.width || 390) - (wide() ? LIST_WIDTH : 0), 460).height
  const stuck = createMemo(() => stuckOn(feed.actions()))
  const hasPicture = () => d()?.coordinates.supported !== false

  const restart = () => {
    setViewError(null)
    setLive(false)
    setTimeout(() => setLive(true), 100)
  }

  const notes = () => (
    <Column>
      <Show when={viewError()}>
        <StatusPanel
          testTag="view-error"
          variant="alert"
          headline="The live picture stopped"
          detail={viewError()}
          action={
            <Button testTag="view-retry" small enabled={iii.env.online} onPress={restart}>
              Retry
            </Button>
          }
        />
      </Show>
      <Show when={taskOf(id)?.asks}>
        <Column padding={[12, 16, 0, 16]}>
          <Warning
            testTag="asks"
            title={`What goes in “${taskOf(id)?.asks}”?`}
            detail="Your task waits for you"
            onPress={() => void iii.nav.push('task', { session: id })}
          />
        </Column>
      </Show>
      <Show when={stuck()}>
        {(row) => (
          <Column padding={[12, 16, 0, 16]}>
            <Card
              testTag="stuck"
              tone="attention"
              onPress={() => void iii.nav.push('history', { session: id, action: row()[0].key })}
            >
              <Row gap={12} align="center">
                <Shot src={row()[0].before} desktop={row()[0]} width={88} maxHeight={60} radius={6} />
                <Column weight={1} gap={2}>
                  <Text role="strong">{stuckTitle(row())}</Text>
                  <Text role="small" tone="attention">
                    {`${row()[0].title}, at ${clock(row()[0].at)}`}
                  </Text>
                </Column>
              </Row>
            </Card>
          </Column>
        )}
      </Show>
    </Column>
  )

  const screen = () => (
    <Show
      when={hasPicture()}
      fallback={
        <EmptyState
          testTag="no-picture"
          icon="eye-off"
          title="There is no picture of this one"
          description={`${d()?.coordinates.reason ?? ''} Agents can still press its buttons and fill in its fields.`.trim()}
        />
      }
    >
      <RemoteScreen
        testTag="screen"
        weight={beside() || short() ? 1 : 0}
        height={beside() || short() ? null : height()}
        session={id}
        wire={WATCH_WIRE}
        mode="view"
        // One live view at a time: the control page has its own.
        enabled={live() && control()?.session !== id}
        placeholder="Waiting for the picture…"
        onReady={() => setViewError(null)}
        onError={(message: string) => setViewError(message || 'No picture comes from this computer.')}
      />
    </Show>
  )

  return (
    <Page
      testTag="desktop"
      title={nameFor(id)}
      actions={[
        <IconButton
          testTag="larger"
          icon="maximize-2"
          label="Only the screen"
          visible={hasPicture()}
          onPress={() => void iii.nav.push('control', { session: id, watch: true })}
        />,
        <Show when={d()?.semantic.supported}>
          <IconButton
            testTag="task"
            icon="sparkles"
            label="Give it a task"
            enabled={iii.env.online}
            onPress={() => void iii.nav.push('task', { session: id })}
          />
        </Show>,
      ]}
      bottom={
        <Row gap={10} padding={[10, 16]}>
          <Button testTag="stop" icon="x" kind="outline" enabled={iii.env.online} onPress={() => void closeDesktop(id)}>
            Close
          </Button>
          <Show when={short() && feed.actions().length > 0}>
            <Button testTag="all" kind="ghost" onPress={() => void iii.nav.push('history', { session: id })}>
              What it did
            </Button>
          </Show>
          <Spacer weight={wide() ? 1 : 0} />
          <Button
            testTag="take"
            icon="hand"
            kind="primary"
            weight={wide() ? 0 : 1}
            enabled={takeable(d())}
            onPress={() => openControl(id)}
          >
            {d()?.controlled && control()?.session !== id ? 'Someone is in control' : 'Take control'}
          </Button>
        </Row>
      }
    >
      <Row padding={[10, 16]} gap={8} align="center">
        <Column weight={1}>
          <Status id={id} />
        </Column>
        <Text role="small" tone="faint">
          Only watching
        </Text>
      </Row>
      <Divider />
      <Show
        when={beside()}
        fallback={
          <Column weight={1}>
            {screen()}
            {notes()}
            <Show when={!short()} fallback={<Spacer size={12} />}>
              <Did id={id} />
            </Show>
          </Column>
        }
      >
        <Row weight={1} align="stretch">
          <Column weight={1}>{screen()}</Column>
          <Divider vertical />
          <Column width={320}>
            {notes()}
            <Did id={id} />
          </Column>
        </Row>
      </Show>
    </Page>
  )
}

/** The actions on this desktop, newest first. */
function Did(props: { id: string }) {
  const feed = feedOf(props.id)
  const rows = createList<ActionRowItem & { [key: string]: string | boolean }>({ key: 'key' })
  createEffect(() => rows.set(feed.actions().map((a) => ({ ...actionItem(a) }))))
  const open = (item?: ActionRowItem) =>
    void iii.nav.push('history', item ? { session: props.id, action: item.key } : { session: props.id })
  return (
    <Column weight={1}>
      <Section title="What it did">
        <Show when={feed.actions().length > 0}>
          <Button testTag="all" small kind="ghost" onPress={() => open()}>
            {`All since ${clock(openedAt)}`}
          </Button>
        </Show>
      </Section>
      <List
        testTag="did"
        weight={1}
        dividers
        source={rows}
        templates={[(row) => <ActionRow item={row as unknown as ActionRowItem} onPress={open} />]}
        empty={
          <Text role="small" tone="muted" padding={[8, 16]}>
            {`Nothing since you opened Computer, at ${clock(openedAt)}. What agents do shows here.`}
          </Text>
        }
      />
    </Column>
  )
}
