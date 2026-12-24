/**
 * A canvas: its screens on one surface, the notes on them, the round being
 * drawn and what came of it. A phone has what can be done under the surface;
 * a wide window has the notes beside it and the rounds along its bottom.
 */

import {
  type Accessor,
  Box,
  Button,
  Card,
  Column,
  createSignal,
  Divider,
  EmptyState,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { canvasMenu, openChat, share } from '../actions'
import { type Desk, useDesk } from '../desk'
import { noSide, sideWidth } from '../fit'
import type { Drawing } from '../model/api'
import { ZOOM_ROOM } from '../model/look'
import { agentLine, agentName, bornLine, screens } from '../model/words'
import { Over, PhonePanel, SidePanel } from '../panel'
import { unsaid } from '../pen'
import { isPutAway, toast } from '../store'
import { RoundStrip } from '../strip'
import { DeskSurface } from '../surface'
import { Each, FLUSH, isRoomy, isWide, NoPicturesNotice, Notices, SideButton, Waiting } from '../ui'
import { AgentRow } from './library'
import { ZoomControl } from './table'

export function CanvasPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : ''
  const desk = useDesk(id, props.params)
  return (
    <Show when={!desk.gone()} fallback={<Gone desk={desk} />}>
      <Show
        when={desk.drawing()}
        fallback={
          <Page title="Canvas">
            <Waiting what="this canvas" error={desk.error()} retry={() => void desk.reload()} />
          </Page>
        }
      >
        {(d: Accessor<Drawing>) => <Opened desk={desk} drawing={d()} />}
      </Show>
    </Show>
  )
}

/** Deleted by somebody: what the person wrote for it and never sent is still theirs. */
function Gone(props: { desk: Desk }) {
  const { desk } = props
  const lines = (): readonly string[] => [
    ...desk.drafts().map((note) => note.words),
    ...unsaid(desk.id).map((one) => one.words.trim()),
  ]
  const copy = () =>
    iii.clipboard.writeText(lines().join('\n\n')).then(
      () => toast('Copied your words'),
      () => toast('Couldn’t copy them. Hold the words to choose and copy them', 'error'),
    )
  return (
    <Page title="Canvas">
      <Scroll weight={1}>
        <EmptyState
          testTag="gone"
          icon="layout-dashboard"
          title="This canvas is gone"
          description={
            lines().length ? 'Somebody deleted it. What you wrote and didn’t send is below.' : 'Somebody deleted it.'
          }
          actions={<Button onPress={() => iii.nav.popToRoot()}>All canvases</Button>}
        />
        <Show when={lines().length}>
          <Column
            gap={12}
            padding={[8, 16, 24, 16]}
            testTag="unsaid"
            width={isWide() ? 560 : undefined}
            alignSelf={isWide() ? 'center' : 'stretch'}
          >
            <Each each={lines().map((words, i) => ({ words, i }))} key={(line) => `${line.i}`} atOnce={20}>
              {(line) => (
                <Card padding={14}>
                  <Text selectable>{line().words}</Text>
                </Card>
              )}
            </Each>
            <Button testTag="copy-words" kind="primary" icon="copy" alignSelf="stretch" onPress={() => void copy()}>
              {lines().length === 1 ? 'Copy it' : 'Copy them'}
            </Button>
          </Column>
        </Show>
      </Scroll>
    </Page>
  )
}

const SHORTCUTS = [
  { id: 'note', keys: 'n', label: 'Write notes, or stop' },
  { id: 'play', keys: 'p', label: 'Play the screen' },
  { id: 'png', keys: 'c', label: 'Copy the screen as PNG' },
  { id: 'html', keys: 'shift+c', label: 'Copy the screen as HTML' },
  { id: 'all', keys: '0', label: 'See every screen' },
  { id: 'save', keys: 'mod+enter', label: 'Add the note, or send them' },
]

function Opened(props: { desk: Desk; drawing: Drawing }) {
  const { desk } = props
  const head = () => props.drawing.head
  const under = () => {
    if (desk.born()) return bornLine(props.drawing)
    const n = desk.past() ?? desk.last()
    return isWide()
      ? [head().project, ...head().tags].filter(Boolean).join(' · ') || screens(desk.boards().length)
      : [head().project, screens(desk.boards().length), n ? `round ${n}` : ''].filter(Boolean).join(' · ')
  }
  const more = () =>
    void canvasMenu(head(), desk.boards().length, null, {
      inside: true,
      watch: !isRoomy() && desk.canWatch() ? desk.watch : undefined,
      gone: () => iii.nav.popToRoot(),
    })
  const act = (what: string) => {
    if (what === 'note') void (desk.aiming() ? desk.stopPointing() : desk.startNote())
    else if (what === 'play' && desk.selected()) desk.play(desk.selected() as string)
    else if (what === 'png') void desk.copyAs('png')
    else if (what === 'html') void desk.copyAs('html')
    else if (what === 'all') desk.all()
    // The key works in every field: the one of the words to find has nothing to send.
    else if (what === 'save' && !desk.looking()) void (desk.writing() ? desk.save() : desk.sendAll())
  }
  const firstLive = () =>
    desk.picked()?.page ? desk.picked() : desk.boards().find((b) => b.page && b.state === 'ready')
  return (
    <Page
      title={head().title}
      subtitle={under()}
      shortcuts={SHORTCUTS}
      onShortcut={act}
      actions={
        <Show
          when={isWide()}
          fallback={
            <>
              <IconButton
                testTag="agent"
                icon="bot"
                label={`${agentName(head().agent)}, ${agentLine(head().agent)}`}
                onPress={() => void iii.nav.push('agent', { id: desk.id })}
              />
              <IconButton testTag="more" icon="ellipsis" label="More for this canvas" onPress={more} />
            </>
          }
        >
          <Row gap={10}>
            <Text testTag="found" role="small" tone="muted" visible={!!desk.finding.found() || !!desk.finding.error()}>
              {desk.finding.error() ||
                `${desk.finding.found()?.canvases[0]?.boards.length ?? 0} of ${desk.boards().length}`}
            </Text>
            <TextField
              testTag="find"
              visible={!desk.born()}
              width={isRoomy() ? 280 : 132}
              value={desk.text()}
              placeholder={isRoomy() ? 'Find in the screens' : 'Find'}
              leadingIcon="search"
              keyboard="search"
              imeAction="search"
              clearable
              onChange={desk.setText}
              onFocus={desk.setLooking}
              onSubmit={desk.findNext}
            />
            <Button
              testTag="watch"
              icon="rotate-ccw"
              visible={isRoomy() && desk.canWatch()}
              enabled={!desk.watching()}
              onPress={desk.watch}
            >
              Watch it again
            </Button>
            <IconButton
              testTag="agent"
              icon="bot"
              label={`${agentName(head().agent)}, ${agentLine(head().agent, true)}`}
              visible={desk.quiet()}
              onPress={() => void iii.nav.push('agent', { id: desk.id })}
            />
            {/* A page that fills the surface leaves no room for the bar with its Stop. */}
            <Button
              testTag="play"
              icon={desk.playing() ? 'square' : 'circle-play'}
              visible={!!desk.playing() || !!firstLive()}
              onPress={() => (desk.playing() ? desk.stopPlaying() : void desk.playWhole(firstLive()?.id as string))}
            >
              {desk.playing() ? 'Stop' : 'Play'}
            </Button>
            <SideButton what="the notes and the rounds" visible={!desk.quiet()} />
            <IconButton testTag="more" icon="ellipsis" label="More for this canvas" onPress={more} />
          </Row>
        </Show>
      }
    >
      <NoPicturesNotice why={props.drawing.noPictures} />
      <Notices stale={desk.error()} disk={desk.drawing()?.diskTrouble} retry={() => void desk.reload()} />
      <Show when={isWide()} fallback={<OnPhone desk={desk} />}>
        <Wide desk={desk} drawing={props.drawing} />
      </Show>
      <Sheet
        testTag="kept-first"
        open={desk.keptFirst() !== null}
        title={`${desk.keptFirst() ?? ''} is kept`}
        onDismiss={desk.gotIt}
      >
        <Column gap={16}>
          <Text>To see it on Home, add the widget “A screen” there once. What you keep next shows by itself.</Text>
          <Button testTag="got-it" kind="primary" alignSelf="stretch" onPress={desk.gotIt}>
            Got it
          </Button>
        </Column>
      </Sheet>
    </Page>
  )
}

/** Before the agent plans anything: the surface has nothing to show. */
const NoScreens = (props: { desk: Desk }) => (
  <EmptyState
    testTag="no-screens"
    icon="layout-dashboard"
    title="No screens yet"
    description={
      props.desk.underWay()
        ? 'They come here as they are planned, and then drawn one by one.'
        : 'Tell its agent what to draw. The screens come here as outlines first.'
    }
    actions={
      <Button
        visible={!!props.desk.drawing()?.head.agent}
        onPress={() => void openChat(props.desk.drawing()?.head.agent?.session as string)}
      >
        Open the chat
      </Button>
    }
  />
)

function OnPhone(props: { desk: Desk }) {
  const { desk } = props
  const [copying, setCopying] = createSignal(false)
  const picked = () => desk.picked()
  /** What one writes with is always there, for as long as one writes. */
  const isClosed = () => !!isPutAway() && desk.surface().length > 0 && !desk.writing() && !desk.playing()
  const take = (act: () => unknown) => {
    setCopying(false)
    act()
  }
  return (
    <>
      <Column weight={1}>
        <Show when={desk.surface().length} fallback={<NoScreens desk={desk} />}>
          <Box weight={1} contentAlign="bottomStart">
            <DeskSurface desk={desk} inset={isClosed() ? ZOOM_ROOM : undefined} onCopy={() => setCopying(true)} />
            <Show when={isClosed()}>
              <Over desk={desk} />
            </Show>
          </Box>
        </Show>
      </Column>
      <Show when={!isClosed()}>
        <PhonePanel desk={desk} onCopy={() => setCopying(true)} />
      </Show>
      <Sheet
        testTag="copy"
        open={copying() && !!picked()}
        title={picked()?.name ?? ''}
        onDismiss={() => setCopying(false)}
      >
        <ListRow
          testTag="copy-png"
          padding={FLUSH}
          icon="image"
          title="Copy as PNG"
          subtitle={picked() ? `${(picked()?.w ?? 0) * 2} × ${(picked()?.h ?? 0) * 2}, ready to paste` : ''}
          onPress={() => take(() => desk.copyAs('png'))}
        />
        <Show when={picked()?.live}>
          <ListRow
            testTag="copy-html"
            padding={FLUSH}
            icon="code"
            title="Copy as HTML"
            subtitle="One file that opens anywhere"
            onPress={() => take(() => desk.copyAs('html'))}
          />
        </Show>
        <ListRow
          testTag="share"
          padding={FLUSH}
          icon="share-2"
          title="Share the picture"
          subtitle="To another app on this phone"
          onPress={() => {
            const of = picked()
            if (of) take(() => share(desk.id, of))
          }}
        />
      </Sheet>
    </>
  )
}

function Wide(props: { desk: Desk; drawing: Drawing }) {
  const { desk } = props
  /** In the narrow one there is no room to say that it hears: only its harness. */
  const hears = () => {
    const { head, drawing } = props.drawing
    const line = agentLine(head.agent, !!drawing)
    return isRoomy() || drawing ? line : (head.agent?.harness ?? line)
  }
  return (
    <Row weight={1} align="stretch">
      <Column weight={1}>
        <Show
          when={desk.surface().length}
          fallback={
            <Column weight={1} justify="center">
              <NoScreens desk={desk} />
            </Column>
          }
        >
          <Box testTag="stage" weight={1} contentAlign={desk.over() === 'end' ? 'bottomEnd' : 'bottomStart'}>
            <Box width={-1} height={-1} contentAlign="bottomEnd">
              {/* While one writes where there is but a line, all of it is the canvas's. */}
              <DeskSurface desk={desk} inset={desk.isLine() ? undefined : ZOOM_ROOM} />
              <Show when={desk.over() !== 'end' && !desk.isLine()}>
                <ZoomControl
                  zoom={desk.region().zoom}
                  all="See every screen"
                  onStep={(n) => desk.setView({ by: n })}
                  onAll={desk.all}
                />
              </Show>
            </Box>
            <Show when={noSide() || desk.over()}>
              <Over desk={desk} />
            </Show>
          </Box>
        </Show>
        <Show when={!desk.isBare()}>
          <RoundStrip desk={desk} />
        </Show>
      </Column>
      <Show when={!desk.isBare()}>
        <Divider vertical />
        <Column width={sideWidth()}>
          <SidePanel desk={desk} agent={<AgentRow inset={6} canvas={props.drawing.head} line={hears()} />} />
        </Column>
      </Show>
    </Row>
  )
}
