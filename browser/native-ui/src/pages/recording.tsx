/**
 * A recording (Phone-Recorded): the video, then what to do with it. It says
 * until when the worker keeps it, and what of all this the worker or the iii
 * app can't do, before the person tries.
 */

import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  IconButton,
  IiiError,
  Image,
  iii,
  type JsonObject,
  on,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Text,
  untrack,
  usePage,
  Video,
} from '@iii-dev/native-ui'
import { displayUrl } from '../address'
import { browser, EVENT, listen, type Recording, type Step } from '../api'
import { asking, talkOf, tell, wordsFor } from '../chat'
import { day, long, readable, size } from '../format'
import { FETCH_MOST, fileOf, isLarge, keep, MESSAGE_MOST, madeIn, momentsOf, toShow, videoOf } from '../keep'
import {
  byWhom,
  filmOf,
  isMade,
  isYours,
  nameOf,
  readRecordings,
  recordingsError,
  stopRecording,
  whoOf,
} from '../recordings'
import { desk, inOrder, sessionOf, since } from '../state'
import { When } from './dock'
import { Clock } from './recorder'

/** Whether the iii app can give it on at all. */
const canLeave = (r: Recording): boolean => r.bytes <= (since(7) ? FETCH_MOST : MESSAGE_MOST)

/** The most marks on a video (limits.maxVideoMarks). */
const MOST_MARKS = 64
/** How tall the video is at most, in dp, so that what is done with it stays in sight, and how wide all of it is. */
const TALL = 380
const WIDE = 640
/** The least width there is on a phone. */
const LEAST = 288

const wide = () => iii.env.windowClass === 'wide'

export function RecordingPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const page = usePage()
  const online = () => iii.env.online
  const [rec, setRec] = createSignal<Recording | null>(null)
  const [still, setStill] = createSignal<string | undefined>()
  const [steps, setSteps] = createSignal<readonly Step[]>([])
  const [gone, setGone] = createSignal(false)
  const [error, setError] = createSignal<string | null>(null)
  /** Why there is nothing of it, though it was stopped here. */
  const [lost, setLost] = createSignal<string | null>(null)
  const [busy, setBusy] = createSignal<'save' | 'share' | 'delete' | null>(null)
  let here = true
  onCleanup(() => {
    here = false
  })
  let asked = 0
  const stepReads = inOrder()

  const load = async () => {
    const ask = ++asked
    try {
      const read = await browser.recording(id)
      if (ask !== asked || !here) return
      setLost(null)
      setGone(false)
      // The list leaves out what can't be read: that it isn't there says nothing.
      setError(read.recording ? null : "The worker answered with something this screen doesn't know")
      if (!read.recording) return
      setStill(read.poster)
      setRec(read.recording)
    } catch (err) {
      // The worker says it in words: its list tells a recording that is gone from one that can't be read.
      const list = await readRecordings()
      if (ask !== asked || !here) return
      if (list && !list.some((r) => r.id === id)) setGone(true)
      else setError(readable(err))
    }
  }

  /** It may have changed; not while it is being deleted, which the page ends with. */
  const follow = () => {
    if (untrack(busy) !== 'delete') void load()
  }

  // Back online: what was said of it meanwhile is lost.
  createEffect(
    on(online, (now, before) => {
      if (now && before === false && iii.env.visible) follow()
    }),
  )

  createEffect(() => {
    if (!iii.env.visible) return
    const source = { filters: { 'input.recording_id': { $eq: id } } }
    const off = listen<{ recording_id?: string }>(EVENT.recording, source, (p) => {
      if (p.recording_id === id) follow()
    })
    void off.ready.then(() => {
      if (here) void load()
    })
    onCleanup(off)
  })

  // A worker that keeps nothing with it has the agents' steps, while the tab is there.
  createEffect(() => {
    const r = rec()
    if (!r || r.state === 'recording' || r.moments || !untrack(() => sessionOf(r.tab))) return
    const isNew = stepReads()
    browser.steps(r.tab).then(
      (read) => isNew() && setSteps(read),
      () => {},
    )
  })
  const moments = createMemo(() => {
    const r = rec()
    return r ? momentsOf(r, steps()) : []
  })

  const run = async (what: 'save' | 'share' | 'delete', act: () => Promise<unknown>) => {
    if (busy()) return
    setBusy(what)
    try {
      await act()
    } catch (err) {
      const code = err instanceof IiiError ? err.code : null
      if (what === 'save' && code === 'timeout')
        iii.ui.toast('It is still being copied. It says here when it is in Storage')
      // The person thought better of it, where the iii app asked them: nothing happened.
      else if (code !== 'cancelled') iii.ui.toast(readable(err), 'error')
    } finally {
      setBusy(null)
    }
  }
  const save = (r: Recording) =>
    run('save', async () => {
      if (r.kept) {
        await iii.clipboard.writeText(r.kept.uri ?? `${r.kept.bucket}/${r.kept.key}`)
        iii.ui.toast('Copied where it is in Storage')
      } else {
        await keep(r, () => here)
        await load()
      }
    })
  const share = (r: Recording) =>
    run('share', async () => {
      const file = await fileOf(r, () => here)
      if (!file) return
      try {
        if (!desk()) await iii.share(file)
        else iii.ui.toast(`Saved to ${(await iii.saveFile(file)).path}`, 'success')
      } catch (err) {
        // Some iii apps take a worker's file only from a screen made for catalogue 7, which this one isn't.
        if (!isLarge(r) || !(err instanceof IiiError) || err.code !== 'unsupported') throw err
        const or = r.kept ? '' : ', or save the video to Storage'
        throw new Error(`This iii app can't ${desk() ? 'download' : 'share'} a video this large: update the app${or}`)
      }
    })
  const remove = async (r: Recording) => {
    let deleted = false
    await run('delete', async () => {
      const who = whoOf(r)
      const said = [
        isYours(r) ? '' : who ? `It was recorded by ${who}.` : 'It was not begun on this device.',
        r.ours ? "It can't be brought back." : 'Its file stays where it is; it only leaves this list.',
        r.kept ? 'Its copy in Storage stays.' : '',
      ]
      const ok = await iii.ui.confirm({
        title: r.ours ? 'Delete this recording?' : 'Take it off the list?',
        message: said.filter(Boolean).join(' '),
        confirm: r.ours ? 'Delete' : 'Take it off',
        destructive: true,
      })
      if (!ok) return
      await browser.deleteRecording(r.id)
      deleted = true
      if (here) page.pop()
    })
    // What was heard of it meanwhile was left out.
    if (!deleted && here) await load()
  }

  const stop = async (r: Recording) => {
    // The tab may be recorded anew by now, or the list not be read yet: then this page is behind.
    const isRead = isMade(r) || (await readRecordings()) !== null
    if (!here) return
    if (!isMade(r)) {
      // Which one Stop would end, nobody knows.
      if (!isRead) iii.ui.toast(recordingsError() ?? '', 'error')
      return load()
    }
    const why = await stopRecording(r, () => here)
    if (!here) return
    if (!why) return load()
    // What is still being read is from before.
    asked++
    setLost(why)
    setGone(true)
  }

  const talk = (r: Recording) => madeIn(r) ?? talkOf(r.tab)

  return (
    <Page
      testTag="recording"
      title={rec() ? nameOf(rec() as Recording) : 'Recording'}
      subtitle={rec() && !gone() ? factsOf(rec() as Recording) : null}
      actions={
        <Show when={!gone() && rec() && rec()?.state !== 'recording'}>
          <IconButton
            testTag="recording-delete"
            icon="trash-2"
            label={rec()?.ours ? 'Delete' : 'Take it off the list'}
            enabled={online() && busy() === null}
            onPress={() => void remove(rec() as Recording)}
          />
        </Show>
      }
    >
      <Show
        when={!gone()}
        fallback={
          <EmptyState
            testTag="recording-gone"
            icon="film"
            title={lost() ? "This recording wasn't saved" : 'This recording is gone'}
            description={lost() ?? 'It was deleted, or its time here was over.'}
          />
        }
      >
        <Scroll weight={1} padding={16}>
          <Column width={-1} align="center">
            <Column width={wide() ? WIDE : -1} gap={16}>
              <Show when={error()}>
                {(words: () => string) => (
                  <StatusPanel
                    testTag="recording-error"
                    variant="alert"
                    headline="Couldn't read the recording"
                    detail={words()}
                    action={
                      <Button testTag="recording-retry" small onPress={() => void load()}>
                        Retry
                      </Button>
                    }
                  />
                )}
              </Show>
              <Show when={rec()} fallback={error() ? null : <Spinner testTag="recording-loading" padding={24} />}>
                {(r: () => Recording) => (
                  <>
                    <Show
                      when={r().state !== 'recording'}
                      fallback={<Making rec={r()} onStop={() => void stop(r())} />}
                    >
                      <Player rec={r()} still={still()} moments={moments()} />
                    </Show>
                    <Column gap={2}>
                      <Row gap={6}>
                        <Text testTag="recording-who" role="small" maxLines={1} text={byWhom(r())} />
                        <When testTag="recording-when" at={r().started} />
                      </Row>
                      <Show when={r().url}>
                        {(url: () => string) => (
                          <Text
                            testTag="recording-url"
                            role="codeSmall"
                            tone="muted"
                            maxLines={1}
                            text={displayUrl(url())}
                          />
                        )}
                      </Show>
                    </Column>
                    <Show when={whole(r())}>
                      <Button
                        testTag="recording-show"
                        kind="primary"
                        icon="at-sign"
                        width={-1}
                        loading={asking()}
                        onPress={() => void tell(r(), talk(r()), toShow(r(), moments()))}
                      >
                        {wordsFor(talk(r()), (name) => `Show it to ${name}`)}
                      </Button>
                      <Row gap={8}>
                        <Button
                          testTag="recording-save"
                          icon={r().kept ? 'circle-check' : 'database'}
                          weight={1}
                          enabled={online()}
                          loading={busy() === 'save'}
                          onPress={() => void save(r())}
                        >
                          {r().kept ? 'In Storage' : 'Save'}
                        </Button>
                        <Button
                          testTag="recording-share"
                          icon={desk() ? 'download' : 'share-2'}
                          weight={1}
                          enabled={online() && canLeave(r())}
                          loading={busy() === 'share'}
                          onPress={() => void share(r())}
                        >
                          {desk() ? 'Download' : 'Share'}
                        </Button>
                      </Row>
                      <Show when={!canLeave(r())}>
                        <Text
                          testTag="recording-large"
                          role="small"
                          tone="muted"
                          text={`Too large to ${desk() ? 'download' : 'share'} from here.${r().kept ? '' : ' Save it to Storage.'}`}
                        />
                      </Show>
                    </Show>
                    <Show when={r().state !== 'recording' && !r().missing}>
                      <Text testTag="recording-until" role="small" tone="muted" text={untilOf(r())} />
                    </Show>
                  </>
                )}
              </Show>
            </Column>
          </Column>
        </Scroll>
      </Show>
    </Page>
  )
}

/** There is a video, to be seen and passed on. */
const whole = (r: Recording) => (r.state === 'ready' || r.state === 'recovered') && !r.missing

const factsOf = (r: Recording): string =>
  [
    r.state === 'recording' ? 'Recording now' : long(r.ms),
    r.width && r.height ? `${r.width} × ${r.height}` : '',
    r.bytes && r.state !== 'recording' ? size(r.bytes) : '',
    r.format.toUpperCase(),
  ]
    .filter(Boolean)
    .join(' · ')

/** Until when it is here, and what Save adds to that. */
export function untilOf(r: Recording): string {
  const copy = r.kept ? `A copy is in Storage, in ${r.kept.bucket}. ` : ''
  const adds = r.kept || !whole(r) ? '' : ' Save puts a copy in Storage.'
  if (!r.ours) return `${copy}Its file is where whoever recorded it wanted it, and stays there: ${r.path}.${adds}`
  const until = r.expires
    ? `until ${day(r.expires)}, or less if space runs out`
    : 'until somebody deletes it, or space runs out'
  return `${copy}${r.kept ? 'This one is kept' : 'Kept'} here ${until}.${adds}`
}

/** It is being made: how long it has been, and its end. */
function Making(props: { rec: Recording; onStop: () => void }) {
  /** Not that of another recording of the same tab. */
  const film = () => {
    const now = filmOf(props.rec.tab)
    return now?.rec?.id === props.rec.id ? now : undefined
  }
  return (
    <StatusPanel
      testTag="recording-making"
      variant="info"
      icon="film"
      headline="Still recording"
      detail="The video is here once it is stopped."
      action={
        <Row gap={12}>
          <Show when={film()?.since}>{(from: () => number) => <Clock from={from()} />}</Show>
          <Button
            testTag="recording-stop"
            small
            enabled={iii.env.online}
            loading={film()?.busy !== undefined}
            onPress={props.onStop}
          >
            Stop
          </Button>
        </Row>
      }
    />
  )
}

function Player(props: { rec: Recording; still?: string; moments: { at: number; text: string }[] }) {
  const r = () => props.rec
  const shape = () => (r().width && r().height ? r().width / r().height : 16 / 9)
  /** As wide as its height allows. How wide a phone is, nobody says to a script of catalogue 1: one that may not fit fills it. */
  const width = () => {
    const w = Math.min(WIDE, Math.round(TALL * shape()))
    return wide() || w <= LEAST ? w : -1
  }
  /** Why it can't be played, in words. */
  const not = () => {
    if (r().missing) return 'This video is gone: its file was moved, replaced or deleted.'
    if (r().state === 'unfinished')
      return 'There is no video yet: it broke off. The worker tries again when a recording is added or deleted, and when it starts.'
    if (r().bytes > FETCH_MOST) return `Too large to play here.${r().kept ? '' : ' Save it to Storage.'}`
    return since(6) ? null : "This iii app doesn't play videos."
  }
  return (
    <Column gap={12}>
      <Show when={r().note}>
        {(note: () => string) => (
          <StatusPanel testTag="recording-note" variant="warn" headline="It isn't whole" detail={note()} />
        )}
      </Show>
      <Show
        when={not()}
        fallback={
          <Column width={-1} align="center">
            <Video
              testTag="recording-video"
              width={width()}
              label={nameOf(r())}
              src={videoOf(r())}
              poster={props.still}
              // Whole ones: some iii apps round it and others don't, and the title has it too.
              seconds={Math.floor(r().ms / 1000)}
              aspect={shape()}
              marks={props.moments.slice(0, MOST_MARKS).map((m) => ({ at: m.at / 1000, label: m.text || undefined }))}
            />
          </Column>
        }
      >
        {(why: () => string) => (
          <>
            <Show when={props.still}>
              {(src: () => string) => (
                <Column width={-1} align="center">
                  <Image
                    testTag="recording-still"
                    width={width()}
                    height={Math.min(TALL, Math.round((width() < 0 ? LEAST : width()) / shape()))}
                    radius={12}
                    src={src()}
                  />
                </Column>
              )}
            </Show>
            <Text testTag="recording-not" tone="secondary" text={why()} />
          </>
        )}
      </Show>
    </Column>
  )
}
