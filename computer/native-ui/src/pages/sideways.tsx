/**
 * Only the screen, over everything (D14): the phone held sideways, or a
 * window. At the wheel, the keys go to the sides; watching, there is only the
 * way back.
 */
import {
  Button,
  Column,
  createSignal,
  IconButton,
  iii,
  type JsonObject,
  Page,
  type PageRef,
  Row,
  Show,
  Spacer,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { ARROWS, ChordRow, chord, Driven, KEYS, NotYours, press, SPACE, TypeField, useWheel } from '../drive'
import type { Session } from '../model/api'
import { nameOf, session, sessions } from '../store'
import { LiveScreen, stateOf, useBusy, useView, Waiting } from '../ui'
import { Gone } from './gone'

export function SidewaysPage(props: { params: JsonObject }) {
  const of = () => session(String(props.params.session ?? ''))
  return (
    <Show
      when={sessions()}
      fallback={
        <Page title="Computer">
          <Waiting />
        </Page>
      }
    >
      <Show when={of()} fallback={<Gone />}>
        {(s: () => Session) => (
          <Show when={props.params.watch === true} fallback={<Wheel of={s()} />}>
            <Watch of={s()} />
          </Show>
        )}
      </Show>
    </Show>
  )
}

const Leave = (props: { label: string }) => {
  const page: PageRef = usePage()
  return <IconButton testTag="leave" icon="minimize-2" label={props.label} onPress={() => iii.nav.pop(page)} />
}

function Watch(props: { of: Session }) {
  const view = useView(() => props.of, false)
  return (
    <Page topBar={false}>
      <Column weight={1}>
        <Row gap={8} padding={[4, 12]} align="center">
          <Leave label="Leave the full screen" />
          <Text role="smallStrong">{nameOf(props.of)}</Text>
          <Text role="small" tone="muted" weight={1} maxLines={1} testTag="watching">
            {stateOf(props.of).text}
          </Text>
        </Row>
        <LiveScreen of={props.of} view={view} weight={1} />
      </Column>
    </Page>
  )
}

function Wheel(props: { of: Session }) {
  const _page: PageRef = usePage()
  const wheel = useWheel(() => props.of)
  const view = useView(() => props.of, false)
  const [typing, setTyping] = createSignal(false)
  const [busy, once] = useBusy()
  const on = () => wheel.mine()
  /** Held upright there is no room at the sides: the keys go under it. */
  const upright = () => iii.env.height > iii.env.width
  const key = (id: string) => {
    const [, face, name, key] = KEYS.find(([one]) => one === id) ?? SPACE
    return (
      <Button
        testTag={`key-${id}`}
        a11yLabel={name}
        kind="outline"
        small
        weight={1}
        enabled={on()}
        onPress={() => void press(props.of, [key])}
      >
        {face}
      </Button>
    )
  }
  const arrow = (id: string) => {
    const [key, icon, name] = ARROWS.find(([one]) => one === id) ?? ARROWS[0]
    return (
      <IconButton
        testTag={`key-${key}`}
        icon={icon}
        label={name}
        enabled={on()}
        onPress={() => void press(props.of, [key])}
      />
    )
  }
  const zoomButton = () => (
    <IconButton
      testTag="near"
      icon={view.near() ? 'zoom-out' : 'zoom-in'}
      label={view.near() ? 'Whole screen' : 'Larger'}
      onPress={() => view.toggle()}
    />
  )
  const keyboardButton = () => (
    <IconButton
      testTag="keyboard"
      icon="keyboard"
      label={typing() ? 'Put the keyboard away' : 'Type'}
      active={typing()}
      onPress={() => setTyping(!typing())}
    />
  )
  const back = () => (
    <Button
      testTag="give-back"
      kind="primary"
      width={-1}
      loading={busy()}
      onPress={() =>
        void once(async () => {
          await wheel.back()
          iii.nav.popToRoot()
        })
      }
    >
      {wheel.end()}
    </Button>
  )
  return (
    <Page topBar={false}>
      <Show
        when={!upright()}
        fallback={
          <Column weight={1}>
            <Row gap={8} padding={[4, 12]} align="center">
              <Leave label="Show the whole page" />
              <Text role="smallStrong" weight={1} maxLines={1}>
                {nameOf(props.of)}
              </Text>
              {zoomButton()}
              {keyboardButton()}
            </Row>
            <Driven of={props.of} mine={on()} view={view} weight={1} />
            <Column gap={8} padding={12}>
              <NotYours of={props.of} wheel={wheel} />
              <Show when={typing()}>
                <TypeField of={props.of} enabled={on()} />
              </Show>
              <Row gap={6}>
                {key('esc')}
                {key('tab')}
                {key('enter')}
                {key('del')}
              </Row>
              <ChordRow of={props.of} enabled={on()} />
              {back()}
            </Column>
          </Column>
        }
      >
        <Row weight={1} align="stretch">
          <Column width={132} gap={8} padding={10}>
            <Row justify="center">
              <Leave label="Show the whole page" />
            </Row>
            <Row gap={8}>
              {key('esc')}
              {key('tab')}
            </Row>
            <Row gap={8}>
              {key('enter')}
              {key('del')}
            </Row>
            <Row>{key('space')}</Row>
            <Button
              testTag="copy"
              kind="outline"
              small
              width={-1}
              enabled={on()}
              onPress={() => void chord(props.of, 'copy')}
            >
              Copy
            </Button>
            <Button
              testTag="paste"
              kind="outline"
              small
              width={-1}
              enabled={on()}
              onPress={() => void chord(props.of, 'paste')}
            >
              Paste
            </Button>
            <Spacer weight={1} />
            <Text role="codeSmall" tone="muted" align="center" width={-1} testTag="time" visible={on()}>
              {wheel.time()}
            </Text>
          </Column>
          <Column weight={1}>
            <Driven of={props.of} mine={on()} view={view} weight={1} />
            <Column gap={8} padding={8} visible={typing() || wheel.lost()}>
              <NotYours of={props.of} wheel={wheel} />
              <Show when={typing()}>
                <TypeField of={props.of} enabled={on()} />
              </Show>
            </Column>
          </Column>
          <Column width={132} gap={4} padding={10} align="center">
            <Row gap={8}>
              {zoomButton()}
              {keyboardButton()}
            </Row>
            {arrow('up')}
            <Row gap={4}>
              {arrow('left')}
              {arrow('down')}
              {arrow('right')}
            </Row>
            <Spacer weight={1} />
            {back()}
          </Column>
        </Row>
      </Show>
    </Page>
  )
}
