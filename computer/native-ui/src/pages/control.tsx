/**
 * Only the screen, edge to edge. Watching, nothing is sent. In control, a
 * tap clicks, a drag scrolls, a long press offers the other clicks, and the
 * keys the person chose sit at the thumbs. The agent waits meanwhile: the
 * worker refuses it until control is given back.
 */

import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  IconButton,
  iii,
  type JsonObject,
  type MenuAction,
  type NodeRef,
  on,
  onCleanup,
  onMount,
  Page,
  RemoteScreen,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { computer, controlWire, WATCH_WIRE } from '../api'
import { type Chord, chordKeys, keyIcon, keyName, keys } from '../keys'
import { control, desktopOf, fit, giveBack, nameFor, setFit, takeControl } from '../state'
import { readable } from '../words'
import { takeable } from './wall'

export function ControlPage(props: { params: JsonObject }) {
  const page = usePage()
  const id = String(props.params.session ?? '')
  const d = () => desktopOf(id)
  const mine = () => (control()?.session === id ? control() : null)
  const [taking, setTaking] = createSignal(false)
  const [keyboard, setKeyboard] = createSignal(false)
  /** The person's keys can go away, so the picture has all the room. */
  const [bar, setBar] = createSignal(true)
  let left = false
  let menuButton: NodeRef | undefined

  const take = async () => {
    if (taking()) return
    setTaking(true)
    try {
      await takeControl(id)
      // The person went back before the answer: nobody is at the controls.
      if (left) await giveBack()
    } catch (err) {
      if (left) return
      iii.ui.toast(readable(err), 'error')
      if (props.params.watch !== true) page.pop()
    } finally {
      setTaking(false)
    }
  }
  onMount(() => {
    if (props.params.watch !== true && !mine()) void take()
  })
  onCleanup(() => {
    left = true
    if (mine()) void giveBack()
  })
  createEffect(
    on(d, (now, before) => {
      if (!before || now) return
      iii.ui.toast('This computer was closed', 'info')
      page.pop()
    }),
  )

  const back = async () => {
    await giveBack()
    if (props.params.watch !== true) page.pop()
  }

  // A short, wide view (a phone on its side, a closed Duo) has room at the sides, not under the picture.
  const sides = () => {
    const { width, height } = iii.env
    return height > 0 && height < 520 && width > height * 1.2
  }

  const wire = createMemo(() => {
    const c = mine()
    return c ? controlWire(c.token, fit() && d()?.resizable === true) : WATCH_WIRE
  })

  const send = async (action: JsonObject) => {
    const c = mine()
    if (!c) return
    try {
      await computer.act(id, c.token, action)
    } catch (err) {
      iii.ui.toast(readable(err), 'error')
    }
  }
  const press = (chord: Chord) => void send({ action: 'press', keys: chordKeys(chord, d()?.os) })

  const typeText = async () => {
    const text = await iii.ui.prompt({
      title: 'Type on the computer',
      placeholder: 'The text to type',
      confirm: 'Type it',
    })
    if (text) await send({ action: 'type', text })
  }

  const menu = async () => {
    const items: [MenuAction, () => unknown][] = [
      [{ label: 'Type a longer text…', icon: 'type' }, typeText],
      [{ label: 'Choose your keys', icon: 'keyboard' }, () => iii.nav.push('keys')],
      ...(d()?.resizable
        ? [
            [
              fit()
                ? { label: 'Use the desktop’s own shape', icon: 'monitor' as const }
                : { label: 'Fit the desktop to this screen', icon: 'scaling' as const },
              () => setFit(!fit()),
            ] as [MenuAction, () => unknown],
          ]
        : []),
    ]
    const choice = await iii.ui.actionMenu(menuButton ?? null, { title: nameFor(id), actions: items.map(([a]) => a) })
    await items[choice]?.[1]()
  }

  const held = async (x: unknown, y: unknown) => {
    if (!mine() || typeof x !== 'number' || typeof y !== 'number') return
    const choice = await iii.ui.actionMenu(null, {
      actions: [
        { label: 'Right-click here', icon: 'mouse-pointer-click' },
        { label: 'Double-click here', icon: 'mouse-pointer-click' },
        { label: 'Click here and type', icon: 'keyboard' },
      ],
    })
    if (choice === 0) await send({ action: 'right_click', x, y })
    else if (choice === 1) await send({ action: 'double_click', x, y })
    else if (choice === 2) {
      await send({ action: 'click', x, y })
      setKeyboard(true)
    }
  }

  const Key = (p: { chord: Chord; fill?: boolean }) => {
    const icon = keyIcon(p.chord)
    return icon ? (
      <IconButton testTag="key" icon={icon} label={p.chord} size={44} onPress={() => press(p.chord)} />
    ) : (
      <Button testTag="key" kind="outline" width={p.fill ? -1 : null} onPress={() => press(p.chord)}>
        {keyName(p.chord)}
      </Button>
    )
  }

  const keyboardButton = () => (
    <IconButton
      testTag="keyboard"
      icon={keyboard() ? 'keyboard-off' : 'keyboard'}
      label={keyboard() ? 'Hide the keyboard' : 'Show the keyboard'}
      active={keyboard()}
      onPress={() => setKeyboard(!keyboard())}
    />
  )
  const barButton = () => (
    <IconButton
      testTag="keys-toggle"
      icon={bar() ? 'panel-bottom' : 'command'}
      label={bar() ? 'Hide the keys' : 'Show the keys'}
      active={bar()}
      onPress={() => setBar(!bar())}
    />
  )
  const menuDots = () => (
    <IconButton
      testTag="control-menu"
      ref={(node) => {
        menuButton = node
      }}
      icon="ellipsis-vertical"
      label="More"
      onPress={() => void menu()}
    />
  )
  const mainButton = (weight: number) => (
    <Show
      when={mine()}
      fallback={
        <Button
          testTag="take"
          kind="primary"
          icon="hand"
          weight={weight}
          width={sides() ? -1 : null}
          loading={taking()}
          enabled={takeable(d()) && !taking()}
          onPress={() => void take()}
        >
          Take control
        </Button>
      }
    >
      <Button
        testTag="give-back"
        kind="primary"
        weight={weight}
        width={sides() ? -1 : null}
        onPress={() => void back()}
      >
        Give it back
      </Button>
    </Show>
  )

  // Created once: a turn of the phone moves this node, and the stream goes on.
  const screen = (
    <RemoteScreen
      testTag="control-screen"
      weight={1}
      session={id}
      wire={wire()}
      mode={mine() ? 'interact' : 'view'}
      keyboard={mine() !== null && keyboard()}
      placeholder="Waiting for the picture…"
      onKeyboard={(open: boolean) => setKeyboard(open === true)}
      onLongPress={(x: number, y: number) => void held(x, y)}
      onError={(message: string) => iii.ui.toast(message || 'The live picture stopped', 'error')}
    />
  )

  const words = createMemo(() => keys().filter((k) => !keyIcon(k)))
  const arrows = createMemo(() => keys().filter((k) => keyIcon(k)))

  return (
    <Page
      testTag="control"
      topBar={!sides()}
      title={mine() ? 'You are in control' : nameFor(id)}
      subtitle={mine() ? `${nameFor(id)}. The agent waits` : 'Only watching, nothing is sent'}
      actions={[
        <Show when={mine() && !sides()}>
          {keyboardButton()}
          {barButton()}
          {menuDots()}
        </Show>,
      ]}
      bottom={
        <Show when={!sides()}>
          <Column>
            <Show when={mine() && bar()}>
              <Scroll axis="horizontal" gap={6} padding={[8, 12, 0, 12]} testTag="keys">
                <For each={keys()}>{(k) => <Key chord={k} />}</For>
                <IconButton
                  testTag="keys-edit"
                  icon="pencil"
                  label="Choose your keys"
                  size={44}
                  onPress={() => void iii.nav.push('keys')}
                />
              </Scroll>
            </Show>
            <Row gap={10} padding={[10, 12]} align="center">
              <Show when={mine()}>
                <Column weight={1}>
                  <Text role="small" tone="muted">
                    A tap clicks. A drag scrolls.
                  </Text>
                  <Text role="small" tone="faint">
                    Hold for more.
                  </Text>
                </Column>
              </Show>
              {mainButton(mine() ? 0 : 1)}
            </Row>
          </Column>
        </Show>
      }
    >
      <Show when={sides()} fallback={screen}>
        <Row weight={1} align="stretch">
          <Column width={mine() && bar() ? 112 : 60} gap={6} padding={[10, 8]}>
            <IconButton testTag="leave" icon="minimize-2" label="Back" size={44} onPress={() => page.pop()} />
            <Show when={mine() && bar()}>
              <Scroll weight={1} gap={6}>
                <For each={words()}>{(k) => <Key chord={k} fill />}</For>
              </Scroll>
            </Show>
          </Column>
          <Divider vertical />
          {screen}
          <Divider vertical />
          <Column width={148} gap={6} padding={[10, 8]} justify="spaceBetween">
            <Row justify="end" gap={2} visible={mine() !== null}>
              {keyboardButton()}
              {barButton()}
              {menuDots()}
            </Row>
            <Show when={mine() && bar() && arrows().length > 0}>
              <Column align="center">
                <For each={arrows().filter((k) => k === 'up')}>{(k) => <Key chord={k} />}</For>
                <Row>
                  <For each={['left', 'down', 'right'].filter((k) => arrows().includes(k))}>
                    {(k) => <Key chord={k} />}
                  </For>
                </Row>
              </Column>
            </Show>
            <Column gap={8} align="stretch">
              <Show when={mine()}>
                <Timestamp at={mine()?.since ?? 0} style="elapsed" role="idSmall" tone="muted" alignSelf="center" />
              </Show>
              {mainButton(0)}
            </Column>
          </Column>
        </Row>
      </Show>
    </Page>
  )
}
