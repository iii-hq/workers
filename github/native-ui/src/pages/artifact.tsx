/**
 * What an agent built, to look at (G15, G16): the text of the artifact with
 * its pictures and its recording, or a report to play with, in any of its
 * versions, each with the commit it was made for.
 */

import {
  type Accessor,
  Badge,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  HtmlView,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Slider,
  Spinner,
  StatusPanel,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { comment, copy, type MenuItem, menu } from '../actions'
import { Body, follow, openPicture, type Place } from '../body'
import { type Artifact, num, type Ref, text, type Version } from '../model/api'
import { count, failureText, nameOf } from '../model/say'
import { framesOf } from '../model/text'
import { artifactSlot, FN, type Reading, type Slot, useSlot } from '../store'
import { isWide, LateLine, Waiting } from '../ui'
import { Gallery } from './gallery'
import { refOf } from './item'
import { Write } from './shared'

/**
 * One artifact, in the version picked. While another version is read, or when
 * it can't be, the one before stays, for as long as its own reading has it:
 * what that lost, as when somebody else signed in, is not shown from here.
 */
export function useArtifact(at: Ref, artifact: Accessor<number>, first: number | null = null) {
  const [picked, setPicked] = createSignal<number | null>(first)
  const slot = createMemo(() => artifactSlot(at, artifact(), picked()))
  const reading = useSlot(slot)
  let there: Slot<Artifact> | undefined
  const shown = createMemo<Artifact | null>(() => {
    if (slot().value()) there = slot()
    const a = there?.value()
    return a?.number === artifact() ? a : null
  })
  const last = (): number => Math.max(1, ...(shown()?.versions ?? []).map((v) => v.version))
  const version = (): Version | undefined => shown()?.versions.find((v) => v.version === shown()?.version)
  return {
    reading,
    shown,
    last,
    version,
    picked: () => picked() ?? last(),
    pick: (v: number) => setPicked(v === last() ? null : v),
    busy: () => !reading.value() && !reading.error(),
  }
}
export type Versions = ReturnType<typeof useArtifact>

/** For which commit it was made, in a badge. */
export function Behind(props: { version: Version | undefined }) {
  const behind = () => props.version?.behind
  return (
    <Badge
      testTag="behind"
      visible={!!props.version}
      text={
        behind() === 0
          ? 'newest commit'
          : behind()
            ? `${count(behind() as number, 'commit')} behind`
            : 'an older commit'
      }
      variant={behind() === 0 ? 'ok' : 'warn'}
    />
  )
}

/** An older version says which one it is, and what came after it. */
export function Older(props: { of: Versions }) {
  const old = () => props.of.shown() && (props.of.shown() as Artifact).version < props.of.last()
  const commit = () => props.of.version()?.commit
  return (
    <Show when={old()}>
      <StatusPanel
        testTag="older"
        variant="warn"
        icon="history"
        headline={`This is version ${props.of.shown()?.version} of ${props.of.last()}`}
        detail={commit() ? `Made for ${commit()?.sha.slice(0, 7)}: ${commit()?.headline}` : undefined}
        action={
          <Button testTag="newest" small kind="outline" onPress={() => props.of.pick(props.of.last())}>
            Newest
          </Button>
        }
      />
    </Show>
  )
}

export function Report(props: { at: Ref; artifact: Artifact }) {
  const [failed, setFailed] = createSignal('')
  return (
    <Show
      when={failed()}
      fallback={
        <HtmlView
          testTag="report"
          weight={1}
          label={props.artifact.name}
          src={{
            fn: FN.media,
            payload: {
              repo: props.at.repo,
              number: props.at.number,
              artifact: props.artifact.number,
              version: props.artifact.version,
            },
          }}
          onLink={(href) => follow(href, props.at.repo)}
          onError={setFailed}
        />
      }
    >
      <Column gap={12} padding={24} align="center" testTag="report-failed">
        <Icon name="circle-alert" tone="warning" />
        <Text align="center">{`It can’t show here: ${failed()}`}</Text>
        <Button kind="outline" onPress={() => void iii.openUrl(props.artifact.url)}>
          Open it on GitHub
        </Button>
      </Column>
    </Show>
  )
}

/** What is said about an artifact goes to the conversation, with its name and version. */
export const sayAbout = (at: Ref, a: Artifact, words: string): Promise<boolean> =>
  comment(at, 'pr', `About [${a.name.replace(/[[\]@]/g, '')}](${a.url}), version ${a.version}:\n\n${words.trim()}`)

/** Asks whoever made it for one of the newest commit. The words are the person's to change. */
export async function askAgain(at: Ref, a: Artifact, of: Version | undefined): Promise<void> {
  const by = `@${a.by.login.replace(/\[bot\]$/, '')}`
  const sha = of?.commit?.sha.slice(0, 7)
  const typed = await iii.ui.prompt({
    title: 'Ask for a new one',
    message: `Your comment on ${at.repo}#${at.number}.`,
    initial: `${by} “${a.name}” was made for ${sha ?? 'an older commit'}. Can you make it again for the newest commit?`,
    confirm: 'Send',
  })
  if (typed?.trim()) await comment(at, 'pr', typed)
}

export const artifactMenu = (
  anchor: NodeRef | null,
  at: Place,
  a: Artifact,
  of: Version | undefined,
  own: MenuItem[] = [],
): Promise<void> => {
  const first = framesOf(a.body).find((f) => !f.video)
  const items: MenuItem[] = [...own, ['Copy the link', 'link', () => copy(a.url, 'The link is')]]
  if (first) items.push(['Only the pictures', 'image', () => openPicture(at, first.url)])
  if (of?.behind !== 0) items.push(['Ask for a new one', 'refresh-cw', () => askAgain(at, a, of)])
  items.push(['Open on GitHub', 'external-link', () => iii.openUrl(a.url)])
  return menu(anchor, a.name, `Artifact ${a.number} of #${at.number}`, items)
}

export function ArtifactPage(props: { params: JsonObject }) {
  const at = refOf(props.params)
  return (
    <Show
      when={!isWide()}
      fallback={<Gallery at={at} first={num(props.params.artifact)} url={text(props.params.url)} />}
    >
      <OneArtifact at={at} number={num(props.params.artifact)} />
    </Show>
  )
}

function OneArtifact(props: { at: Ref; number: number }) {
  const of = useArtifact(props.at, () => props.number)
  const place = (): Place => ({ ...props.at, artifact: props.number, version: of.shown()?.version })
  let more: NodeRef | undefined
  return (
    <Page
      title={of.shown()?.name ?? 'Artifact'}
      subtitle={`Artifact ${props.number} of #${props.at.number}${of.shown() ? `, by ${nameOf((of.shown() as Artifact).by)}` : ''}`}
      actions={
        <IconButton
          testTag="more"
          ref={more}
          icon="ellipsis-vertical"
          label="More"
          enabled={!!of.shown()}
          onPress={() => {
            const a = of.shown()
            if (a) void artifactMenu(more ?? null, place(), a, of.version())
          }}
        />
      }
      bottom={
        <Show when={of.shown()}>
          {(a: Accessor<Artifact>) => (
            <Column gap={4} padding={[12, 16]}>
              <Row gap={10} align="center">
                <Text testTag="version" role="strong">
                  {of.last() > 1 ? `Version ${of.picked()} of ${of.last()}` : 'One version'}
                </Text>
                <Timestamp at={of.version()?.at ?? null} style="relative" role="small" tone="muted" weight={1} />
                <Show when={of.busy()} fallback={<Behind version={of.version()} />}>
                  <Spinner size={16} />
                </Show>
              </Row>
              <Pick of={of} />
              <Row gap={12} align="center" visible={a().kind === 'html' && of.version()?.behind !== 0}>
                <Text role="small" tone="muted" weight={1} maxLines={2}>
                  {of.version()?.commit
                    ? `Made for ${of.version()?.commit?.sha.slice(0, 7)}: ${of.version()?.commit?.headline}`
                    : ''}
                </Text>
                <Button
                  testTag="ask-again"
                  small
                  kind="outline"
                  onPress={() => void askAgain(props.at, a(), of.version())}
                >
                  Ask for a new one
                </Button>
              </Row>
            </Column>
          )}
        </Show>
      }
    >
      <LateLine of={of.reading as Reading<Artifact>} />
      <Show when={of.shown()} fallback={<Waiting of={of.reading} />}>
        {(a: Accessor<Artifact>) => (
          <Show when={a().kind === 'report'} fallback={<Report at={props.at} artifact={a()} />}>
            <Scroll weight={1} testTag="artifact">
              <Column gap={16} padding={16}>
                <Older of={of} />
                <Missing of={of} />
                <Body text={a().body} at={place()} on={a().url} cut={a().cut} empty="There is nothing in it." />
                <Write
                  testTag="about"
                  repo={props.at.repo}
                  about={`artifact ${a().url}`}
                  placeholder="Say something about it"
                  send={(words) => sayAbout(props.at, a(), words)}
                />
              </Column>
            </Scroll>
          </Show>
        )}
      </Show>
    </Page>
  )
}

/** Another version that could not be read: the one before is still on screen. */
export function Missing(props: { of: Versions }) {
  const problem = () => (props.of.shown() && !props.of.reading.value() ? props.of.reading.error() : null)
  return (
    <Show when={problem()}>
      {(p) => (
        <Text role="small" tone="warning">
          {`Version ${props.of.picked()} could not be read: ${failureText(p().code, p().message).title}. This is version ${props.of.shown()?.version}.`}
        </Text>
      )}
    </Show>
  )
}

/** The versions on a line; let go at one, and it is the one on screen. */
function Pick(props: { of: Versions }) {
  const all = createMemo(() => (props.of.shown()?.versions ?? []).map((v) => v.version).sort((a, b) => a - b))
  const [at, setAt] = createSignal(props.of.picked())
  createEffect(() => setAt(props.of.picked()))
  return (
    <Slider
      testTag="versions"
      visible={all().length > 1}
      min={1}
      max={props.of.last()}
      step={1}
      marks={all()}
      value={at()}
      a11yLabel="Version"
      onChange={setAt}
      onCommit={(v: number) => {
        setAt(v)
        props.of.pick(v)
      }}
    />
  )
}
