/**
 * Only the screen, over everything (D14): the phone held sideways, or a
 * window. At the wheel, the keys go to the sides; watching, there is only the
 * way back.
 */
import {
  Button,
  Column,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  type JsonObject,
  Page,
  type PageRef,
  Row,
  Scroll,
  Show,
  Spacer,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { push } from '../actions'
import { box, controls, keys } from '../device'
import {
  ChordRow,
  ControlsButton,
  chooseKeys,
  Driven,
  Key,
  KeyRow,
  NotYours,
  PadButton,
  TypeField,
  useWheel,
} from '../drive'
import type { Session } from '../model/api'
import { type Chord, iconOf, isCap } from '../model/keys'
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
          <Show when={props.params.watch === true} fallback={<Sideways of={s()} />}>
            <Watch of={s()} />
          </Show>
        )}
      </Show>
    </Show>
  )
}

const Leave = (props: { label: string; back?: boolean }) => {
  const page: PageRef = usePage()
  return (
    <IconButton
      testTag="leave"
      icon={props.back ? 'arrow-left' : 'minimize-2'}
      label={props.label}
      onPress={() => iii.nav.pop(page)}
    />
  )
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

/** `inPage`: in the place of the page of a phone that was turned, and not over everything. */
export function Sideways(props: { of: Session; over?: number; inPage?: boolean }) {
  const wheel = useWheel(
    () => props.of,
    () => true,
    props.over,
  )
  const view = useView(() => props.of, false)
  const [typing, setTyping] = createSignal(false)
  const [busy, once] = useBusy()
  const on = () => wheel.mine()
  /** Held upright there is no room at the sides: the keys go under it. */
  const upright = () => box().height > box().width
  const cap = (chord: Chord) => <Key of={props.of} chord={chord} enabled={on()} weight={1} />
  /** The ones at the start side: the arrows are at the end, where the other thumb is. */
  const caps = createMemo(() => keys().filter((chord) => isCap(chord) && !iconOf(chord)))
  const words = createMemo(() => keys().filter((chord) => !isCap(chord)))
  const pairs = createMemo(() => caps().flatMap((_, i, all) => (i % 2 ? [] : [all.slice(i, i + 2)])))
  const arrow = (chord: Chord) => (
    <Show when={keys().includes(chord)}>
      <Key of={props.of} chord={chord} enabled={on()} />
    </Show>
  )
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
  const ways = () => (
    <>
      <Leave label={props.inPage ? 'Back' : 'Show the whole page'} back={props.inPage} />
      <Show when={props.inPage}>
        <IconButton
          testTag="sideways"
          icon="maximize-2"
          label="Only the screen"
          onPress={() => push('sideways', { session: props.of.session })}
        />
      </Show>
    </>
  )
  /** `small`: with the keys away there is room for its icon alone. */
  const back = (small = false) => (
    <Button
      testTag="give-back"
      kind="primary"
      width={small ? 44 : -1}
      icon={small ? 'log-out' : undefined}
      a11yLabel={wheel.end()}
      loading={busy()}
      onPress={() =>
        void once(async () => {
          await wheel.back()
          iii.nav.popToRoot()
        })
      }
    >
      {small ? undefined : wheel.end()}
    </Button>
  )
  return (
    <Page topBar={false}>
      <Show
        when={!upright()}
        fallback={
          <Column weight={1}>
            <Row gap={8} padding={[4, 12]} align="center">
              {ways()}
              <Text role="smallStrong" weight={1} maxLines={1}>
                {nameOf(props.of)}
              </Text>
              {zoomButton()}
              <PadButton />
              {keyboardButton()}
              <ControlsButton />
              <Show when={!controls()}>{back(true)}</Show>
            </Row>
            <Driven of={props.of} mine={on()} view={view} weight={1} />
            <Column gap={8} padding={12} visible={controls() || typing() || wheel.lost()}>
              <NotYours of={props.of} wheel={wheel} />
              <Show when={typing()}>
                <TypeField of={props.of} enabled={on()} />
              </Show>
              <Show when={controls()}>
                <KeyRow of={props.of} enabled={on()} />
                <ChordRow of={props.of} enabled={on()} />
                {back()}
              </Show>
            </Column>
          </Column>
        }
      >
        <Row weight={1} align="stretch">
          <Show when={controls()}>
            <Column width={132} gap={8} padding={10}>
              <Row justify="spaceBetween">
                {ways()}
                <IconButton
                  testTag="keys-edit"
                  icon="pencil"
                  label="Choose your keys"
                  onPress={() => chooseKeys(props.of)}
                />
              </Row>
              <Scroll weight={1}>
                <Column gap={8}>
                  <For each={pairs()}>
                    {(pair) => (
                      <Row gap={8}>
                        <For each={pair}>{cap}</For>
                      </Row>
                    )}
                  </For>
                  <For each={words()}>{(chord) => <Key of={props.of} chord={chord} enabled={on()} width={-1} />}</For>
                </Column>
              </Scroll>
              <Text role="codeSmall" tone="muted" align="center" width={-1} testTag="time" visible={on()}>
                {wheel.time()}
              </Text>
            </Column>
          </Show>
          <Column weight={1}>
            <Driven of={props.of} mine={on()} view={view} weight={1} />
            <Column gap={8} padding={8} visible={typing() || wheel.lost()}>
              <NotYours of={props.of} wheel={wheel} />
              <Show when={typing()}>
                <TypeField of={props.of} enabled={on()} />
              </Show>
            </Column>
          </Column>
          <Show
            when={controls()}
            fallback={
              <Column width={64} gap={4} padding={10} align="center">
                {ways()}
                {zoomButton()}
                <PadButton />
                {keyboardButton()}
                <Spacer weight={1} />
                <ControlsButton />
                {back(true)}
              </Column>
            }
          >
            <Column width={132} gap={4} padding={10} align="center">
              <Row gap={2}>
                {zoomButton()}
                {keyboardButton()}
                <ControlsButton />
              </Row>
              {arrow('up')}
              <Row gap={4}>
                {arrow('left')}
                {arrow('down')}
                {arrow('right')}
              </Row>
              <Spacer weight={1} />
              <PadButton />
              {/* Not a thumb's width from what ends it. */}
              <Spacer weight={1} />
              {back()}
            </Column>
          </Show>
        </Row>
      </Show>
    </Page>
  )
}
