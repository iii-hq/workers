/** The artifacts of a pull request on a wide screen (G19): before and after side by side, the versions, what was said. */

import {
  type Accessor,
  Box,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  Image,
  iii,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Steps,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import { approve, approveAsking } from '../actions'
import { Body, Film } from '../body'
import { type Artifact, type ArtifactCard, type Artifacts, type Entry, type Item, type Ref, urlOf } from '../model/api'
import { count, why } from '../model/say'
import { around, type Frame, framesOf } from '../model/text'
import { useSeen } from '../seen'
import { Filling, FilmTile, smaller, Tile } from '../shots'
import { artifactsSlot, itemSlot, useAhead, useSlot } from '../store'
import { Act, LateLine, Read, Section, under, Waiting } from '../ui'
import { artifactMenu, Missing, Older, Report, sayAbout, useArtifact, type Versions } from './artifact'
import { freshness, what } from './pull'
import { Said, Write } from './shared'

/** `url`: the picture to begin with. */
export function Gallery(props: { at: Ref; first: number; url: string }) {
  const item = useSlot(() => itemSlot(props.at))
  const all = useSlot(() => artifactsSlot(props.at))
  const [on, setOn] = createSignal(props.first)
  const of = useArtifact(props.at, on)
  // With this much there is room for what there is to choose, and for what was said, beside the picture.
  const tight = () => under(1100)
  const stage = useStage(of, props.url)
  useAhead(
    () => props.at,
    () => around(stage.shots(), stage.picked()),
  )
  const [only, setOnly] = createSignal(false)
  const [sheet, setSheet] = createSignal<'' | 'choose' | 'said'>('')
  const bare = () => only() && stage.drawn()
  const pick = (n: number) => {
    setOn(n)
    setSheet('')
  }
  const mine = () => {
    const r = item.value()?.pull?.myReview
    return !!r?.approved && !r.older
  }
  const may = () => !!item.value()?.can.review && item.value()?.card.state === 'OPEN' && !mine()
  const seen = useSeen(item, { whole: () => true })
  seen.shows({ of: all, head: () => all.value()?.head ?? '', what: 'artifacts' })
  const [busy, setBusy] = createSignal(false)
  const yes = async (go: typeof approve) => {
    const i = item.value()
    if (!i || !may() || busy() || !seen.ready()) return
    setBusy(true)
    await go(i.card, seen.sha())
    setBusy(false)
  }
  const says = (): { text: string; tone: Tone } | null => {
    const i = item.value()
    if (may() && seen.moved()) return { text: 'Somebody pushed since you looked', tone: 'warning' }
    if (may() && seen.missing())
      return seen.missing()?.of.error()
        ? { text: `The ${seen.missing()?.what} couldn’t be read`, tone: 'warning' }
        : { text: 'Reading the new version', tone: 'muted' }
    return i ? why(i.card, i.viewer) : null
  }
  let more: NodeRef | undefined
  const Choices = () => (
    <>
      <LateLine of={all} />
      <Read of={all} on={urlOf(props.at)}>
        {(a: Accessor<Artifacts>) => (
          <Column testTag="artifacts" padding={[8, 0]}>
            <For each={a().artifacts}>
              {(one) => <Made at={props.at} artifact={one} on={one.number === on()} pick={() => pick(one.number)} />}
            </For>
          </Column>
        )}
      </Read>
      <Show when={(of.shown()?.versions.length ?? 0) > 1}>
        <Divider />
        <VersionList of={of} onPick={() => setSheet('')} />
      </Show>
    </>
  )
  const which = () => {
    const [a, behind] = [of.shown(), of.version()?.behind]
    const made = behind === undefined ? '' : `, ${freshness(behind).text.replace(/^F/, 'f')}`
    return a ? `Version ${a.version} of ${of.last()}${made}, #${props.at.number}` : `#${props.at.number}`
  }
  const words = () => {
    const n = saidOf(item.value(), of.shown()).length
    return n ? count(n, 'comment') : 'Comment'
  }
  return (
    <Page
      topBar={!bare()}
      title={(tight() ? of.shown()?.name : item.value()?.card.title) ?? 'Artifacts'}
      subtitle={tight() ? which() : `${props.at.repo} #${props.at.number}, artifacts`}
      actions={
        <Row gap={tight() ? 4 : 12} align="center">
          <Text
            role="small"
            tone={says()?.tone === 'default' ? 'muted' : (says()?.tone ?? 'muted')}
            maxLines={1}
            visible={!tight() || (may() && !seen.ready())}
          >
            {says()?.text ?? ''}
          </Text>
          <Act
            testTag="approve"
            about={seen.about()}
            kind="outline"
            small
            keys={tight() ? undefined : 'a'}
            enabled={seen.ready()}
            loading={busy()}
            visible={may() && !seen.moved()}
            onPress={() => void yes(approve)}
          >
            Approve
          </Act>
          <Button
            testTag="see-new"
            kind="outline"
            small
            visible={may() && seen.moved()}
            onPress={() => void iii.nav.push('item', { ...props.at, seen: seen.sha() })}
          >
            See what is new
          </Button>
          <IconButton
            testTag="choose"
            icon="chevron-down"
            label="Another artifact or version"
            visible={tight()}
            onPress={() => setSheet('choose')}
          />
          <IconButton
            testTag="only"
            icon="maximize-2"
            label="Only the picture"
            visible={stage.drawn()}
            onPress={() => setOnly(true)}
          />
          <IconButton
            testTag="more"
            ref={more}
            icon="ellipsis-vertical"
            label="More"
            enabled={!!of.shown()}
            onPress={() => {
              const a = of.shown()
              if (a)
                void artifactMenu(
                  more ?? null,
                  { ...props.at, artifact: a.number, version: a.version },
                  a,
                  of.version(),
                  tight() && stage.drawn() ? [['Read its text', 'file', () => stage.setReads(true)]] : [],
                )
            }}
          />
        </Row>
      }
      shortcuts={[{ id: 'approve', keys: 'a', label: 'Approve' }]}
      onShortcut={() => void yes(approveAsking)}
    >
      <Row weight={1} align="stretch">
        <Show when={!tight() && !bare()}>
          <Scroll width={288}>
            <Choices />
          </Scroll>
          <Divider vertical />
        </Show>
        <Column weight={1}>
          <Show
            when={of.shown()}
            fallback={
              <Column weight={1}>
                <Waiting of={of.reading} on={urlOf(props.at)} />
              </Column>
            }
          >
            {(a: Accessor<Artifact>) => (
              <>
                <Column visible={!bare()} gap={8} padding={[0, 12]}>
                  <Older of={of} />
                  <Missing of={of} />
                </Column>
                <Show when={a().kind === 'report'} fallback={<Report at={props.at} artifact={a()} />}>
                  <Show when={stage.drawn()} fallback={<Words at={props.at} artifact={a()} />}>
                    <Box weight={1} width={-1} contentAlign="topEnd">
                      <Stage at={props.at} of={stage} version={a().version} />
                      <Show when={bare()}>
                        <Column align="end" padding={12}>
                          {/* It lies over the picture, whatever its colours are. A padding of 0 is a Card's own, 14. */}
                          <Card padding={1}>
                            <IconButton
                              testTag="all-of-it"
                              icon="minimize-2"
                              label="Show the rest again"
                              onPress={() => setOnly(false)}
                            />
                          </Card>
                        </Column>
                      </Show>
                    </Box>
                  </Show>
                </Show>
                <Show when={!bare() && (tight() || stage.shots().length)}>
                  <Row testTag="bar" gap={14} align="center" padding={[10, 16]}>
                    <Show when={stage.drawn()}>
                      <FilmStrip at={props.at} of={stage} />
                    </Show>
                    <Text weight={1} maxLines={3} testTag="caption">
                      {stage.drawn() ? stage.says() : ''}
                    </Text>
                    <Segmented
                      testTag="how"
                      compact
                      visible={stage.drawn() && !!stage.frame()?.before}
                      options={['Both', 'Same place']}
                      selected={stage.both() ? 0 : 1}
                      onSelect={(i: number) => stage.setBoth(i === 0)}
                    />
                    <Segmented
                      testTag="read"
                      compact
                      visible={stage.shots().length > 0 && (!tight() || stage.reads())}
                      options={['Pictures', 'Text']}
                      selected={stage.reads() ? 1 : 0}
                      onSelect={(i: number) => stage.setReads(i === 1)}
                    />
                    <Button
                      testTag="said"
                      kind="outline"
                      small
                      icon="message-square"
                      visible={tight()}
                      onPress={() => setSheet('said')}
                    >
                      {words()}
                    </Button>
                  </Row>
                </Show>
              </>
            )}
          </Show>
        </Column>
        <Show when={!tight() && !bare()}>
          <Divider vertical />
          <Column width={304}>
            <About at={props.at} item={item.value()} artifact={of.shown()} fill />
          </Column>
        </Show>
      </Row>
      <Sheet
        testTag="choose-sheet"
        open={tight() && sheet() === 'choose'}
        title={`Artifacts of #${props.at.number}`}
        onDismiss={() => setSheet('')}
      >
        <Show when={tight() && sheet() === 'choose'}>
          <Choices />
        </Show>
      </Sheet>
      <Sheet
        testTag="said-sheet"
        open={tight() && sheet() === 'said'}
        title={of.shown()?.name}
        onDismiss={() => setSheet('')}
      >
        <Show when={tight() && sheet() === 'said'}>
          <About at={props.at} item={item.value()} artifact={of.shown()} />
        </Show>
      </Sheet>
    </Page>
  )
}

function Made(props: { at: Ref; artifact: ArtifactCard; on: boolean; pick: () => void }) {
  const a = () => props.artifact
  const first = () => a().media.find((m) => m.kind === 'picture')
  return (
    <ListRow
      testTag={`pick-${a().number}`}
      title={a().name}
      titleLines={2}
      subtitle={[a().kind === 'html' ? 'A report' : what(a()), a().behind ? freshness(a().behind).text : '']
        .filter(Boolean)
        .join(', ')}
      selected={props.on}
      leading={
        <Show
          when={first()}
          fallback={
            <Column width={48} height={48} align="center" justify="center">
              <Icon name={a().kind === 'html' ? 'sliders-horizontal' : 'file'} tone="muted" />
            </Column>
          }
        >
          {(m: Accessor<{ url: string; alt: string }>) => (
            <Image
              file={smaller(props.at, m().url, 86)}
              a11yLabel={m().alt || 'Picture'}
              width={48}
              height={48}
              fit="cover"
              anchor="top"
              radius={8}
            />
          )}
        </Show>
      }
      onPress={props.pick}
    />
  )
}

/** Newest first, each with the commit it was made for. */
function VersionList(props: { of: Versions; onPick: () => void }) {
  const all = createMemo(() => [...(props.of.shown()?.versions ?? [])].sort((a, b) => b.version - a.version))
  return (
    <Column gap={10} padding={16} testTag="versions">
      <Section title="Versions" />
      <Steps
        items={all().map((v) => ({
          title: `Version ${v.version}`,
          detail: [
            v.behind === 0 ? 'The newest commit' : v.behind ? freshness(v.behind).text : 'An older commit',
            v.commit?.headline ?? '',
          ]
            .filter(Boolean)
            .join('. '),
          end: v.commit?.sha.slice(0, 7),
          state: v.version === props.of.shown()?.version ? 'done' : 'pending',
        }))}
        onSelect={(i: number) => {
          const v = all()[i]
          if (v) props.of.pick(v.version)
          props.onPick()
        }}
      />
    </Column>
  )
}

/** Which of its pictures is on the stage, and how: `drawn` while it is one, not the text, nor a report to play with. */
function useStage(of: Versions, url: string) {
  const shots = createMemo<Frame[]>(() => {
    const a = of.shown()
    return a?.kind === 'report' ? framesOf(a.body) : []
  })
  const [chosen, pick] = createSignal<{ of: number; at: number } | null>(null)
  const [reads, setReads] = createSignal(false)
  const [both, setBoth] = createSignal(true)
  const [side, setSide] = createSignal(1)
  const picked = () => {
    const [c, n] = [chosen(), of.shown()?.number]
    const at = c && c.of === n ? c.at : shots().findIndex((f) => f.url === url || f.before?.url === url)
    return Math.max(0, Math.min(at, shots().length - 1))
  }
  const frame = (): Frame | undefined => shots()[picked()]
  return {
    shots,
    picked,
    pick: (at: number) => void pick({ of: of.shown()?.number ?? 0, at }),
    reads,
    setReads,
    both,
    setBoth,
    side,
    setSide,
    frame,
    drawn: () => !!frame() && !reads(),
    says: () => frame()?.alt || (frame()?.video ? 'The recording' : ''),
  }
}
type OnStage = ReturnType<typeof useStage>

/** One picture at a time, in all the room there is: with the one before beside it, or in the same place. */
function Stage(props: { at: Ref; of: OnStage; version: number }) {
  const One = (p: { url: string; alt: string; beside?: number }) => (
    <Filling at={props.at} url={p.url} alt={p.alt} beside={p.beside} />
  )
  return (
    <Show when={props.of.frame()}>
      {(f: Accessor<Frame>) => (
        <Column testTag="stage" width={-1} height={-1}>
          <Show
            when={!f().video}
            fallback={
              <Column weight={1} justify="center" padding={[0, 16]}>
                <Film url={f().url} at={props.at} label={f().alt} />
              </Column>
            }
          >
            <Show
              when={f().before && props.of.both()}
              fallback={
                <>
                  <One {...((!props.of.side() && f().before) || { url: f().url, alt: f().alt })} />
                  <Row justify="center" padding={[8, 0, 0, 0]} visible={!!f().before}>
                    <Segmented
                      testTag="side-of"
                      compact
                      options={['Before', 'After']}
                      selected={props.of.side()}
                      onSelect={props.of.setSide}
                    />
                  </Row>
                </>
              }
            >
              <Row weight={1} width={-1} gap={10} padding={[10, 0, 0, 0]} align="stretch">
                <Column weight={1} gap={6}>
                  <Text role="small" tone="muted" align="center">
                    Before
                  </Text>
                  <One url={f().before?.url ?? ''} alt={`Before: ${f().before?.alt ?? ''}`} beside={2} />
                </Column>
                <Column weight={1} gap={6}>
                  <Text role="small" align="center">
                    {`After, version ${props.version}`}
                  </Text>
                  <One url={f().url} alt={f().alt} beside={2} />
                </Column>
              </Row>
            </Show>
          </Show>
        </Column>
      )}
    </Show>
  )
}

function FilmStrip(props: { at: Ref; of: OnStage }) {
  return (
    <Scroll axis="horizontal" gap={8} weight={1} visible={props.of.shots().length > 1} testTag="film">
      <For each={props.of.shots()}>
        {(s, i) => {
          const same = { testTag: `frame-${i()}`, height: 72, onPress: () => props.of.pick(i()) }
          return (
            <Show when={!s.video} fallback={<FilmTile {...same} selected={i() === props.of.picked()} />}>
              <Tile
                {...same}
                at={props.at}
                url={s.url}
                alt={s.alt || `Picture ${i() + 1}`}
                selected={i() === props.of.picked()}
              />
            </Show>
          )
        }}
      </For>
    </Scroll>
  )
}

/** Its text, with the pictures in their places. */
function Words(props: { at: Ref; artifact: Artifact }) {
  return (
    <Scroll weight={1} padding={24}>
      <Body
        text={props.artifact.body}
        at={{ ...props.at, artifact: props.artifact.number, version: props.artifact.version }}
        on={props.artifact.url}
        cut={props.artifact.cut}
        empty="There is nothing in it."
      />
    </Scroll>
  )
}

const PREFIX = /^About \[[^\]]*\]\([^)]*\), version (\d+):\s*/
/** What the conversation says of this artifact: a comment that links to it or names it. */
const saidOf = (item: Item | null, a: Artifact | null): Entry[] =>
  a ? (item?.talk ?? []).filter((e) => !e.hidden && (e.body.includes(a.url) || e.body.includes(a.name))) : []

function About(props: { at: Ref; item: Item | null; artifact: Artifact | null; fill?: boolean }) {
  const said = createMemo(() => saidOf(props.item, props.artifact))
  const list = () => (
    <Column gap={18}>
      <Section title="Said about it" aside={said().length ? count(said().length, 'comment') : undefined} />
      <Text role="small" tone="muted" visible={!said().length}>
        Nothing yet. A comment that names it shows here.
      </Text>
      <For each={said()}>
        {(e) => {
          const version = PREFIX.exec(e.body)?.[1]
          return (
            <Said
              comment={{ ...e, body: e.body.replace(PREFIX, '') }}
              at={props.at}
              item={props.item as Item}
              badge={version ? { text: `version ${version}`, ok: true } : null}
            />
          )
        }}
      </For>
    </Column>
  )
  const field = () => (
    <Show when={props.artifact}>
      {(a: Accessor<Artifact>) => (
        <Write
          testTag="about"
          repo={props.at.repo}
          about={`artifact ${a().url}`}
          placeholder="Say something about it"
          send={(words) => sayAbout(props.at, a(), words)}
        />
      )}
    </Show>
  )
  return (
    <Show
      when={props.fill}
      fallback={
        <Column gap={14} padding={[0, 0, 16, 0]}>
          {list()}
          {field()}
        </Column>
      }
    >
      <Scroll weight={1} padding={16}>
        {list()}
      </Scroll>
      <Divider />
      <Column padding={16}>{field()}</Column>
    </Show>
  )
}
