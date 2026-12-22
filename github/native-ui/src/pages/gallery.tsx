/** The artifacts of a pull request on a wide screen (G19): before and after side by side, the versions, what was said. */

import {
  type Accessor,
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
  Show,
  Steps,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import { approve, approveAsking } from '../actions'
import { Body, Film } from '../body'
import { type Artifact, type ArtifactCard, type Artifacts, type Entry, type Item, type Ref, urlOf } from '../model/api'
import { count, why } from '../model/say'
import { type Frame, fileOf, framesOf } from '../model/text'
import { useSeen } from '../seen'
import { FilmTile, Tile, Whole } from '../shots'
import { artifactsSlot, itemSlot, useSlot } from '../store'
import { Act, LateLine, Section, under, Waiting } from '../ui'
import { artifactMenu, Missing, Older, Report, sayAbout, useArtifact, type Versions } from './artifact'
import { freshness, what } from './pull'
import { Said, Write } from './shared'

/** `url`: the picture to begin with. */
export function Gallery(props: { at: Ref; first: number; url: string }) {
  const item = useSlot(() => itemSlot(props.at))
  const all = useSlot(() => artifactsSlot(props.at))
  const [on, setOn] = createSignal(props.first)
  const of = useArtifact(props.at, on)
  const tight = () => under(1100)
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
  return (
    <Page
      title={item.value()?.card.title ?? 'Artifacts'}
      subtitle={`${props.at.repo} #${props.at.number}, artifacts`}
      actions={
        <Row gap={12} align="center">
          <Text role="small" tone={says()?.tone === 'default' ? 'muted' : (says()?.tone ?? 'muted')} maxLines={1}>
            {says()?.text ?? ''}
          </Text>
          <Act
            testTag="approve"
            about={seen.about()}
            kind="outline"
            small
            keys="a"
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
                )
            }}
          />
        </Row>
      }
      shortcuts={[{ id: 'approve', keys: 'a', label: 'Approve' }]}
      onShortcut={() => void yes(approveAsking)}
    >
      <Row weight={1} align="stretch">
        <Scroll width={tight() ? 240 : 288}>
          <LateLine of={all} />
          <Show when={all.value()} fallback={<Waiting of={all} on={urlOf(props.at)} />}>
            {(a: Accessor<Artifacts>) => (
              <Column testTag="artifacts" padding={[8, 0]}>
                <For each={a().artifacts}>
                  {(one) => (
                    <Made at={props.at} artifact={one} on={one.number === on()} pick={() => setOn(one.number)} />
                  )}
                </For>
              </Column>
            )}
          </Show>
          <Show when={(of.shown()?.versions.length ?? 0) > 1}>
            <Divider />
            <VersionList of={of} />
          </Show>
          <Show when={tight()}>
            <Divider />
            <About at={props.at} item={item.value()} artifact={of.shown()} />
          </Show>
        </Scroll>
        <Divider vertical />
        <Column weight={1}>
          <Show when={of.shown()} fallback={<Waiting of={of.reading} on={urlOf(props.at)} />}>
            {(a: Accessor<Artifact>) => (
              <Show when={a().kind === 'report'} fallback={<Report at={props.at} artifact={a()} />}>
                <Stage at={props.at} of={of} artifact={a()} url={props.url} />
              </Show>
            )}
          </Show>
        </Column>
        <Show when={!tight()}>
          <Divider vertical />
          <Column width={304}>
            <About at={props.at} item={item.value()} artifact={of.shown()} fill />
          </Column>
        </Show>
      </Row>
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
              file={fileOf(props.at.repo, props.at.number, m().url)}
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
function VersionList(props: { of: Versions }) {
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
        }}
      />
    </Column>
  )
}

/** The words under a picture on the stage, with the room over them. */
const LABEL = 36

/** One picture at a time, large: with the one before beside it, or in the same place. */
function Stage(props: { at: Ref; of: Versions; artifact: Artifact; url: string }) {
  const shots = createMemo(() => framesOf(props.artifact.body))
  const [chosen, setPicked] = createSignal<number | null>(null)
  const asked = createMemo(() =>
    Math.max(
      0,
      shots().findIndex((f) => f.url === props.url || f.before?.url === props.url),
    ),
  )
  const picked = () => Math.min(chosen() ?? asked(), Math.max(0, shots().length - 1))
  const [reads, setReads] = createSignal(false)
  const [both, setBoth] = createSignal(true)
  const [side, setSide] = createSignal(1)
  const frame = (): Frame | undefined => shots()[picked()]
  // The surface in the middle, less what is over and under it: what is in a Card has no share of its height.
  const room = () => {
    const [w, h] = [iii.env.width || 1280, iii.env.height || 800]
    const sides = w < 1100 ? 240 : 288 + 304
    return { w: Math.max(200, w - 88 - sides - 82), h: Math.max(200, h - 56 - (close() ? 250 : 210) - LABEL) }
  }
  // Beside the two choices there is no room left for what it says.
  const close = () => under(900)
  const Caption = () => (
    <Text weight={close() ? 0 : 1} maxLines={2} testTag="caption">
      {frame()?.alt || (frame()?.video ? 'The recording' : '')}
    </Text>
  )
  const place = () => ({ ...props.at, artifact: props.artifact.number, version: props.artifact.version })
  return (
    <Show
      when={shots().length && !reads()}
      fallback={
        <Scroll weight={1}>
          <Column gap={16} padding={24}>
            <Row visible={shots().length > 0}>
              <Segmented compact options={['Pictures', 'Text']} selected={1} onSelect={() => setReads(false)} />
            </Row>
            <Older of={props.of} />
            <Missing of={props.of} />
            <Body
              text={props.artifact.body}
              at={place()}
              on={props.artifact.url}
              cut={props.artifact.cut}
              empty="There is nothing in it."
            />
          </Column>
        </Scroll>
      }
    >
      <Show when={frame()}>
        {(f: Accessor<Frame>) => (
          <Column weight={1} gap={12} padding={[14, 20]}>
            <Older of={props.of} />
            <Missing of={props.of} />
            <Show when={close()}>
              <Caption />
            </Show>
            <Row gap={12} align="center">
              <Show when={!close()}>
                <Caption />
              </Show>
              <Segmented
                testTag="how"
                compact
                visible={!!f().before}
                options={['Both', 'Same place']}
                selected={both() ? 0 : 1}
                onSelect={(i: number) => setBoth(i === 0)}
              />
              <Segmented
                testTag="read"
                compact
                options={['Pictures', 'Text']}
                selected={0}
                onSelect={() => setReads(true)}
              />
            </Row>
            <Show
              when={!f().video}
              fallback={
                <Column weight={1} justify="center">
                  <Film url={f().url} at={props.at} label={f().alt} />
                </Column>
              }
            >
              <Card testTag="stage" width={-1} padding={20}>
                <Show
                  when={f().before && both()}
                  fallback={
                    <Column width={-1} height={room().h + LABEL} align="center" justify="center" gap={12}>
                      <Whole
                        at={props.at}
                        url={side() || !f().before ? f().url : (f().before?.url ?? '')}
                        alt={f().alt}
                        room={room().w}
                        most={room().h}
                        zoom
                      />
                      <Segmented
                        visible={!!f().before}
                        compact
                        options={['Before', 'After']}
                        selected={side()}
                        onSelect={setSide}
                      />
                    </Column>
                  }
                >
                  <Row width={-1} height={room().h + LABEL} gap={32} align="end" justify="center">
                    <Column gap={12} align="center">
                      <Whole
                        at={props.at}
                        url={f().before?.url ?? ''}
                        alt={`Before: ${f().before?.alt ?? ''}`}
                        room={(room().w - 32) / 2}
                        most={room().h}
                        zoom
                      />
                      <Text role="small" tone="muted">
                        Before
                      </Text>
                    </Column>
                    <Column gap={12} align="center">
                      <Whole
                        at={props.at}
                        url={f().url}
                        alt={f().alt}
                        room={(room().w - 32) / 2}
                        most={room().h}
                        zoom
                      />
                      <Text role="small">{`After, version ${props.artifact.version}`}</Text>
                    </Column>
                  </Row>
                </Show>
              </Card>
              <Column weight={1} />
            </Show>
            <Scroll axis="horizontal" gap={8} visible={shots().length > 1} testTag="film">
              <For each={shots()}>
                {(s, i) => (
                  <Show
                    when={!s.video}
                    fallback={
                      <FilmTile
                        testTag={`frame-${i()}`}
                        height={72}
                        selected={i() === picked()}
                        onPress={() => setPicked(i())}
                      />
                    }
                  >
                    <Tile
                      testTag={`frame-${i()}`}
                      at={props.at}
                      url={s.url}
                      alt={s.alt || `Picture ${i() + 1}`}
                      height={72}
                      selected={i() === picked()}
                      onPress={() => setPicked(i())}
                    />
                  </Show>
                )}
              </For>
            </Scroll>
          </Column>
        )}
      </Show>
    </Show>
  )
}
const PREFIX = /^About \[[^\]]*\]\([^)]*\), version (\d+):\s*/
/** What the conversation says of this artifact: a comment that links to it or names it. */
export function About(props: { at: Ref; item: Item | null; artifact: Artifact | null; fill?: boolean }) {
  const said = createMemo(() => {
    const a = props.artifact
    if (!a) return []
    return (props.item?.talk ?? []).filter(
      (e: Entry) => !e.hidden && (e.body.includes(a.url) || e.body.includes(a.name)),
    )
  })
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
        <Column gap={14} padding={16}>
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
