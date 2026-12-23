/**
 * The library. On a phone: what changed since last time, then a shelf per
 * project. Wide: the list beside a canvas, or the table when there is room.
 */

import {
  type Accessor,
  Avatar,
  Blocks,
  Box,
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  IconButton,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  StatusDot,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { ask, askRepair, canvasMenu, open } from '../actions'
import { askIn, phoneRoom, say, unbroken } from '../fit'
import type { Canvas, Listing, News } from '../model/api'
import { type Group, goesOn, groupsOf, type Picture, projectCount, strip, tagsOf } from '../model/library'
import {
  agentName,
  blocksLabel,
  canvases,
  canvasLine,
  count,
  grouped,
  newsLine,
  openBlocks,
  openLine,
} from '../model/words'
import { clock, hues, listing, load, loadError, now, useListing, useNews } from '../store'
import {
  Each,
  isRoomy,
  isWide,
  NoCanvas,
  NoPicturesNotice,
  Notices,
  pictured,
  ROW,
  Shot,
  usePull,
  Waiting,
} from '../ui'
import { PairPage } from './pair'
import { TablePage } from './table'

export function RootPage() {
  useListing()
  /** The size of the page decides, not the canvases: a list that changes never swaps the page. */
  const ready = () => listing()
  return (
    <Show
      when={ready()}
      fallback={
        <Page title="Canvas">
          <Waiting what="the canvases" error={loadError()} retry={() => void load()} />
        </Page>
      }
    >
      {(l: Accessor<Listing>) => (
        <Show
          when={l().total}
          fallback={
            <Page title="Canvas">
              <Column weight={1} justify={isWide() ? 'center' : 'start'}>
                <NoCanvas />
              </Column>
              <Show when={l().archived}>
                <Away count={l().archived} />
              </Show>
              <Unreadable listing={l()} />
            </Page>
          }
        >
          <Show when={isWide()} fallback={<ShelvesPage listing={l()} />}>
            <Show when={isRoomy()} fallback={<PairPage listing={l()} />}>
              <TablePage listing={l()} />
            </Show>
          </Show>
        </Show>
      )}
    </Show>
  )
}

/** `48 canvases in 6 projects`. */
export function libraryLine(l: Listing): string {
  if (l.cursor) return `The last ${grouped(l.canvases.length)} of ${canvases(l.total)}`
  const projects = projectCount(l.canvases)
  return projects ? `${canvases(l.total)} in ${count(projects, 'project')}` : canvases(l.total)
}

/** More than a library shows: how many are here, and the way to the others. */
export const NotAll = (props: { listing: Listing }) => (
  <Show when={props.listing.cursor}>
    <Row gap={12} padding={[10, 16]} testTag="not-all">
      <Text role="small" tone="muted" weight={1}>
        {`${count(props.listing.total - props.listing.canvases.length, 'older canvas', 'older canvases')} not shown here. Look for words on their screens, or open their project.`}
      </Text>
      <Button
        testTag="projects"
        small
        visible={props.listing.projects.length > 0}
        onPress={() => void openProject(props.listing)}
      >
        Projects
      </Button>
    </Row>
  </Show>
)

async function openProject(listing: Listing): Promise<void> {
  const all = [...listing.projects].sort((a, b) => b.canvases - a.canvases)
  const choice = await iii.ui.actionMenu(null, {
    title: 'Open a project',
    actions: all.map(({ name, canvases: n }) => ({ label: `${name}, ${canvases(n)}` })),
  })
  if (all[choice]) void iii.nav.push('shelf', { project: all[choice].name })
}

/** The ones put away, and the folders nobody can read: at the end of every way to see the library. */
export const Away = (props: { count: number }) => (
  <ListRow
    testTag="away"
    padding={ROW}
    icon="archive"
    title="Put away"
    subtitle={canvases(props.count)}
    chevron
    onPress={() => void iii.nav.push('shelf', { away: true })}
  />
)

export function Unreadable(props: { listing: Listing }) {
  const broken = () => props.listing.unreadable
  return (
    <StatusPanel
      testTag="unreadable"
      visible={broken().length > 0}
      variant="warn"
      padding={[10, 16]}
      headline={`${canvases(broken().length)} can’t be read`}
      detail={`Nothing was written over ${broken().length === 1 ? 'it' : 'them'}.`}
      action={
        <Button testTag="repair" small onPress={() => void askRepair(broken())}>
          Ask an agent
        </Button>
      }
    />
  )
}

/** A shelf's pictures: their height, and the most width one canvas takes. */
const SHELF = { h: 158, w: 300, gap: 5, start: 16, between: 18, least: 140 }
/** Canvases on a shelf before `See all`, and shelves before the projects are only named. */
const ON_SHELF = 8
const MOST_SHELVES = 12
/** The pictures of what is new. */
const NEW = { w: 104, h: 212 }
/** Two of them leave a word its room on the narrowest phone too. */
const newWidth = () => ((iii.env.width || 390) < 380 ? 91 : NEW.w)
const SEE_IT = ['See it', 'See']

function ShelvesPage(props: { listing: Listing }) {
  const [tag, setTag] = createSignal<string | null>(null)
  const tags = createMemo(() => tagsOf(props.listing))
  /** A tag that nothing has any more filters nothing. */
  const only = () => (tag() !== null && tags().includes(tag() as string) ? tag() : null)
  const groups = createMemo(() => {
    const by = only()
    const mine = by === null ? props.listing.canvases : props.listing.canvases.filter((c) => c.tags.includes(by))
    const projects = by === null ? props.listing.projects : undefined
    return groupsOf(mine, 'project', { clock: clock(), now: now(), hues: hues(), projects })
  })
  const news = createMemo(() => props.listing.canvases.filter((c) => c.news))
  const drawing = createMemo(() => props.listing.canvases.filter((c) => c.open))
  const pull = usePull(load)
  return (
    <Page
      title="Canvas"
      subtitle={libraryLine(props.listing)}
      actions={
        <>
          <IconButton
            testTag="search"
            icon="search"
            label="Find words on any screen"
            onPress={() => void iii.nav.push('search')}
          />
          <IconButton testTag="new" icon="plus" label="Ask an agent for a canvas" onPress={() => void ask()} />
        </>
      }
    >
      <Notices stale={loadError()} disk={props.listing.diskTrouble} retry={() => void load()} />
      <Scroll testTag="library" weight={1} {...pull}>
        <NoPicturesNotice why={props.listing.noPictures} />
        <Show when={news()[0]}>{(c: Accessor<Canvas>) => <NewsHero canvas={c()} />}</Show>
        <Each each={news().slice(1, 4)} key={(c) => c.id}>
          {(c) => (
            <>
              <NewsRow canvas={c()} />
              <Divider />
            </>
          )}
        </Each>
        <Each each={drawing().slice(0, 4)} key={(c) => c.id}>
          {(c) => (
            <>
              <DrawingRow canvas={c()} />
              <Divider />
            </>
          )}
        </Each>
        <Show when={tags().length}>
          <Scroll axis="horizontal" gap={8} padding={[14, 16, 6, 16]} testTag="tags">
            <Chip testTag="tag-all" text="All" selected={only() === null} onPress={() => setTag(null)} />
            <For each={tags().slice(0, 40)}>
              {(name) => (
                <Chip testTag={`tag-${name}`} text={name} selected={only() === name} onPress={() => setTag(name)} />
              )}
            </For>
          </Scroll>
        </Show>
        <Each each={groups().slice(0, MOST_SHELVES)} key={(group) => group.key} atOnce={2}>
          {(group) => <Shelf group={group()} tag={only()} />}
        </Each>
        <Each each={groups().slice(MOST_SHELVES)} key={(group) => group.key} atOnce={20}>
          {(group) => (
            <ListRow
              padding={ROW}
              title={group().name}
              subtitle={canvases(group().count)}
              leading={<StatusDot hue={group().hue} />}
              chevron
              onPress={() => openShelf(group(), only())}
            />
          )}
        </Each>
        <Column padding={[12, 0, 24, 0]}>
          <NotAll listing={props.listing} />
          <Show when={props.listing.archived}>
            <Divider />
            <Away count={props.listing.archived} />
          </Show>
          <Unreadable listing={props.listing} />
        </Column>
      </Scroll>
    </Page>
  )
}

/** The arrow at a row's end, and what is before it. */
const CHEVRON = 16 + 12

function NewsRow(props: { canvas: Canvas }) {
  const news = useNews(() => props.canvas)
  const questions = () => props.canvas.news?.questions ?? 0
  const under = () =>
    news.question() && questions() > 1
      ? `${props.canvas.title} · ${count(questions(), 'question')}`
      : props.canvas.title
  return (
    <ListRow
      testTag={`news-${props.canvas.id}`}
      padding={ROW}
      title={news.question() ? askIn(news.title(), phoneRoom() - CHEVRON, 2) : news.title()}
      titleLines={news.question() ? 2 : 1}
      a11yLabel={news.question() ? `${news.question()} ${under()}` : undefined}
      subtitle={under()}
      chevron
      onPress={() => open(props.canvas.id)}
    />
  )
}

/** What an agent did since the person looked: the screens it changed, and the way to them. */
function NewsHero(props: { canvas: Canvas }) {
  const news = () => props.canvas.news as News
  const said = useNews(() => props.canvas)
  const pictures = pictured(() => {
    const { boards, last } = props.canvas
    const changed = last?.changed.map((c) => c.board) ?? []
    const mine = boards.filter((b) => b.drawn && changed.includes(b.id))
    const some = mine.length ? mine : boards.filter((b) => b.drawn)
    // Two phones, or one screen that is wider.
    const [first] = some
    if (!first) return []
    if (first.w > first.h * 0.9) return strip([first], NEW.h, newWidth() * 2, 0)
    return some.slice(0, 2).flatMap((b) => strip([b], NEW.h, newWidth(), 0))
  })
  /** What the pictures leave. */
  const room = () => phoneRoom() - 14 - pictures().reduce((w, one, i) => w + one.w + (i ? 10 : 0), 0)
  const title = () => (said.question() ? askIn(said.title(), room(), 5, 22) : said.title())
  return (
    <>
      <Row gap={14} padding={16} align="start" testTag="news">
        <Row gap={10} align="start">
          <For each={pictures()}>
            {(picture) => (
              <Shot picture={picture} radius={10} onPress={() => open(props.canvas.id, { board: picture.board })} />
            )}
          </For>
        </Row>
        {/* As tall as the pictures, with the button at their end; taller when the letters are large. */}
        <Box weight={1} contentAlign="bottomStart">
          <Row width={-1} align="start">
            <Column height={NEW.h} />
            <Column weight={1} gap={6} padding={[0, 0, 52, 0]}>
              <Text
                testTag="news-title"
                role="title"
                size={unbroken(room(), title(), [22, 18, 16])}
                // Of a question no short one is cut, however large the letters are.
                maxLines={said.question() ? 8 : 5}
                a11yLabel={said.question() ?? undefined}
              >
                {title()}
              </Text>
              <Text testTag="news-line" role="small" tone="muted" maxLines={4}>
                {newsLine(props.canvas, news())}
              </Text>
            </Column>
          </Row>
          <Button testTag="see" kind="primary" width={-1} onPress={() => open(props.canvas.id)}>
            {say(
              room(),
              said.question() ? ['Open it', 'Open'] : news().boards === 1 ? SEE_IT : ['See them', ...SEE_IT],
            )}
          </Button>
        </Box>
      </Row>
      <Divider />
    </>
  )
}

/** A canvas being drawn, or whose notes wait: how far it is. */
export const DrawingRow = (props: { canvas: Canvas }) => (
  <Show when={props.canvas.open}>
    {(round) => (
      <ListRow
        testTag={`open-${props.canvas.id}`}
        padding={ROW}
        title={props.canvas.title}
        subtitle={openLine(round())}
        subtitleTone={round().stuck ? 'warning' : 'default'}
        onPress={() => open(props.canvas.id)}
        trailing={
          <Blocks
            label={blocksLabel(round())}
            size="tile"
            height={28}
            items={openBlocks(round(), props.canvas.boards)}
          />
        }
      />
    )}
  </Show>
)

const openShelf = (group: Group, tag: string | null) =>
  void iii.nav.push('shelf', { project: group.canvases[0]?.project ?? null, ...(tag === null ? {} : { tag }) })

/** The first screens of a canvas at one height, no wider than `most` together. */
const onShelf = (c: Canvas, most: number): Picture[] => {
  const drawn = c.boards.filter((b) => b.drawn)
  return strip(drawn.length ? drawn : c.boards, SHELF.h, most, SHELF.gap)
}
const widthOnShelf = (c: Canvas, most: number): number =>
  Math.max(
    Math.min(most, SHELF.least),
    onShelf(c, most).reduce((w, p) => w + p.w + SHELF.gap, -SHELF.gap),
  )

function Shelf(props: { group: Group; tag: string | null }) {
  const many = () => props.group.count
  const shown = () => props.group.canvases.slice(0, ON_SHELF)
  /** As wide as they may be for the window to end in the middle of one. */
  const most = createMemo(() => {
    const all = shown()
    const widths = goesOn(
      all.map((c) => (w: number) => widthOnShelf(c, w)),
      SHELF.w,
      { start: SHELF.start, gap: SHELF.between, edge: iii.env.width || 390 },
    )
    return new Map(all.map((c, i) => [c.id, widths[i]]))
  })
  return (
    <Column testTag={`shelf-${props.group.name}`}>
      <Row gap={8} padding={[14, 16, 0, 16]}>
        <StatusDot hue={props.group.hue} visible={props.group.hue !== 'none'} />
        <Text role="heading" weight={1} maxLines={1} padding={[6, 0]} onPress={() => openShelf(props.group, props.tag)}>
          {props.group.name}
        </Text>
        <Text role="small" tone="muted" padding={[8, 0]} onPress={() => openShelf(props.group, props.tag)}>
          {props.tag === null ? canvases(many()) : `${many()} with this tag`}
        </Text>
      </Row>
      <Scroll axis="horizontal" snap="start" gap={SHELF.between} padding={[6, SHELF.start, 0, SHELF.start]}>
        <Each each={shown()} key={(c) => c.id}>
          {(c) => <OnShelf canvas={c()} most={most().get(c().id) ?? SHELF.w} />}
        </Each>
        <Show when={many() > ON_SHELF}>
          <Button
            testTag={`all-${props.group.name}`}
            kind="ghost"
            trailingIcon="chevron-right"
            onPress={() => openShelf(props.group, props.tag)}
          >
            {`All ${many()}`}
          </Button>
        </Show>
      </Scroll>
    </Column>
  )
}

/** A canvas on a shelf: its first screens at one height, its name, how many and when. */
function OnShelf(props: { canvas: Canvas; most: number }) {
  const pictures = pictured(() => onShelf(props.canvas, props.most))
  const width = () => widthOnShelf(props.canvas, props.most)
  const press = () => open(props.canvas.id)
  return (
    <Column gap={10} width={width()} testTag={`canvas-${props.canvas.id}`}>
      <Row gap={SHELF.gap} height={SHELF.h} align="start">
        <For
          each={pictures()}
          fallback={
            <Shot
              picture={{ board: '', title: 'No screens yet', file: undefined, w: 73, h: SHELF.h }}
              radius={7}
              onPress={press}
            />
          }
        >
          {(picture) => (
            <Shot picture={picture} radius={7} label={`${props.canvas.title}, ${picture.title}`} onPress={press} />
          )}
        </For>
      </Row>
      <Column>
        <Text
          role="strong"
          maxLines={1}
          onPress={press}
          onLongPress={() => void canvasMenu(props.canvas, props.canvas.count, null)}
        >
          {props.canvas.title}
        </Text>
        <Text role="small" tone="muted" maxLines={1}>
          {canvasLine(props.canvas, clock(), now())}
        </Text>
      </Column>
    </Column>
  )
}

/** Who hears the notes of a canvas, with the way to talk to it, or to give the canvas to another. */
export function AgentRow(props: { canvas: Pick<Canvas, 'id' | 'agent'>; line: string; inset: number }) {
  const agent = () => props.canvas.agent
  return (
    <Column padding={[0, props.inset]}>
      <ListRow
        testTag="agent"
        leading={<Avatar name="" icon="bot" size={28} />}
        title={agentName(agent())}
        subtitle={props.line}
        chevron
        onPress={() => void iii.nav.push('agent', { id: props.canvas.id })}
      />
    </Column>
  )
}
