/** Recording a page: what says so while it lasts, the videos after it, and what is done with one. */
import { readFileSync } from 'node:fs'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { callsOf, choose, exists, FakeBrowser, type FakeTab, film, isOpen, openTab, rows, start, subsOf } from './fake'

const NOW = 1_800_000_000_000
const TALK = { id: 'c1', name: 'Checkout redesign' }
const LAMP: FakeTab = { session_id: 's1', url: 'https://shop.acme.example/lamp', title: 'Desk lamp, brass' }
const MAC = { platform: 'macos', windowClass: 'wide' } as const
/** Of an iii app that takes no file from a screen made for an older catalogue than 7. */
const OLD = "This iii app can't share a video this large: update the app"

type Options = Omit<NonNullable<Parameters<typeof start>[0]>, 'fake' | 'tabs'> & {
  tab?: Partial<FakeTab>
  tabs?: FakeTab[]
  recordings?: Record<string, unknown>[]
}

/** The lamp's tab open, with the recordings there are. */
async function opened({ tab, tabs = [], recordings = [], ...options }: Options = {}) {
  const fake = new FakeBrowser([{ ...LAMP, ...tab }, ...tabs])
  fake.recordings = recordings.map((r) => film({ session_id: 's1', ...r }))
  const { host } = await start({ fake, now: NOW, ...options })
  await openTab(host, 's1')
  await host.emit('screen', 'frame', [390, 700, false])
  return { host, fake }
}

const props = (host: TestHost, tag: string) => host.find(tag).props ?? {}
const words = (host: TestHost, tag: string) => String(props(host, tag).text ?? '')
const running = (r: Record<string, unknown> = {}) => ({ recording_id: 'r1', state: 'recording', ...r })
const calls = (host: TestHost, fn: string) => callsOf(host, `browser::recording::${fn}`)

async function record(host: TestHost) {
  await host.press('tab-menu')
  await host.press('more-record')
}

/** What the worker says of several buckets, from its own source: the script knows that answer by these words. */
const SEVERAL = (() => {
  const source = readFileSync(new URL('../../src/recorder/keep.rs', import.meta.url), 'utf8')
  const refuses = source.split('fn the_bucket(')[1]?.match(/_ => Err\(format!\(\s*"([^"]+)"/)?.[1]
  if (!refuses?.includes('{}')) throw new Error('recording::keep no longer refuses there: see `keep` in src/keep.ts')
  return refuses.replace('{}', 'studio, client')
})()

const FULL = 'ffmpeg: No space left on device'

/** Stop answers with ffmpeg's words, and `left` is what there is of the recording: null, nothing. */
function breaksOff(fake: FakeBrowser, left: Record<string, unknown> | null) {
  fake.overrides['browser::recording::stop'] = () => {
    const [r] = fake.recordings
    if (left) Object.assign(r, { duration_ms: 3000, note: FULL, ...left })
    else fake.recordings = []
    void fake.tell(r.recording_id, left ? 'finished' : 'failed')
    return Promise.reject(new HostError('invocation_failed', `${FULL}. What was recorded, 3.0 s, is not lost`))
  }
}

/** The page of recording r1, from the list of all. */
async function seen({ of, tab, ...options }: Options & { of?: Record<string, unknown> } = {}) {
  const fake = new FakeBrowser([{ ...LAMP, ...tab }])
  fake.recordings = [film({ session_id: 's1', recording_id: 'r1', ...of })]
  const { host } = await start({ fake, now: NOW, ...options })
  await host.press('recordings')
  await host.itemPress('recordings-list', 'r1')
  return { host, fake }
}

describe('while a page is recorded', () => {
  it('the bar gives its place to the time, who records and Stop, and comes back', async () => {
    const { host } = await opened()
    expect(props(host, 'bars').visible).not.toBe(false)
    expect(exists(host, 'record')).toBe(false)
    await record(host)
    expect(calls(host, 'start')).toEqual([{ session_id: 's1', requested_by: 'somebody in the iii app' }])
    expect(props(host, 'film-clock')).toMatchObject({ at: NOW, style: 'elapsed' })
    expect(words(host, 'recorder-who')).toBe('Recorded by you')
    expect(words(host, 'recorder-film')).toBe('No sound')
    expect(props(host, 'bars').visible).toBe(false)
    // As high as the bar: the page, and so the video, keeps its size.
    expect(props(host, 'recorder-says').height).toBe(44)
    expect(props(host, 'recorder').padding).toEqual([6, 8, 6, 16])
    expect(props(host, 'address-bar').padding).toEqual([6, 6])

    await host.press('recorder-who')
    expect(props(host, 'bars').visible).not.toBe(false)
    await host.press('recorder-who')
    expect(props(host, 'bars').visible).toBe(false)
    await host.press('recorder-stop')
    expect(calls(host, 'stop')).toEqual([{ session_id: 's1' }])
    expect(host.dialogs).toEqual([])
    await host.back()
    expect(exists(host, 'recorder')).toBe(false)
    expect(props(host, 'bars').visible).not.toBe(false)
  })

  it('a press beside its words does the same, and the next one begins without the bar', async () => {
    const { host } = await opened()
    await record(host)
    const card = host.find('dock').slots?.children?.[0] as { id: number }
    await host.press(card.id)
    expect(props(host, 'bars').visible).not.toBe(false)
    await host.press('recorder-stop')
    await host.back()
    await record(host)
    expect(props(host, 'bars').visible).toBe(false)
  })

  it('Stop shows the video that it makes', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    expect(words(host, 'recorder-who')).toBe('Saving the video')
    expect(exists(host, 'recorder-stop')).toBe(false)
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(props(host, 'recording')).toMatchObject({
      title: 'Desk lamp, brass',
      subtitle: '0:12 · 780 × 1688 · 1.4 MB · MP4',
    })
    // It is what was asked for, so it is no news.
    expect(host.toasts).toEqual([])
    // A long video takes its time to be made whole.
    const stop = host.requests.find((r) => r.args.fn === 'browser::recording::stop')
    expect(stop?.args.timeoutMs).toBe(120_000)
  })

  it('it begins with a word, before the worker answers', async () => {
    const { host, fake } = await opened()
    fake.hold('browser::recording::start')
    await record(host)
    expect(words(host, 'recorder-who')).toBe('Starting to record')
    expect(exists(host, 'recorder-stop')).toBe(false)
    await host.press('recorder-who')
    await host.press('tab-menu')
    // Nothing can be stopped yet: it is faint, and the sheet stays where it is for a press on it.
    const tone = () => host.findAll({ type: 'Text' }).find((n) => n.props?.text === 'Stop' && n.props?.role === 'small')
    expect(tone()?.props?.tone).toBe('faint')
    await host.press('more-record')
    expect(isOpen(host, 'more')).toBe(true)
    await fake.release('browser::recording::start')
    await host.settle()
    expect(tone()?.props?.tone ?? 'default').toBe('default')
    expect(calls(host, 'start')).toHaveLength(1)
    await host.press('more-record')
    expect(calls(host, 'stop')).toHaveLength(1)
  })

  it.each([
    ['about to begin', 'start'],
    ['about to end', 'stop'],
  ])('a computer has no way to stop it that does nothing: %s', async (_, held) => {
    const { host, fake } = await opened({ env: MAC })
    if (held === 'stop') await host.press('record')
    fake.hold(`browser::recording::${held}`)
    await host.press('record')
    expect(props(host, 'record').enabled).toBe(false)
    await host.press('tab-menu')
    const items = (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)
    expect(items).toContain('Picture')
    expect(items).not.toContain('Record')
    expect(items).not.toContain('Stop recording')
    await fake.release(`browser::recording::${held}`)
    await host.settle()
    if (held === 'stop') await host.back()
    expect(props(host, 'record').enabled).not.toBe(false)
  })

  it('nor has its page, where it is heard of before the start answers', async () => {
    const { host, fake } = await opened({ env: { windowClass: 'wide' } })
    fake.hold('browser::recording::start')
    await record(host)
    fake.recordings = [film({ session_id: 's1', ...running() })]
    await fake.tell('r1', 'started')
    await host.press('recordings')
    await host.itemPress('recordings-list', 'r1')
    expect(props(host, 'recording-stop').loading).toBe(true)
    await fake.release('browser::recording::start', { recording_id: 'r1' })
    await host.settle()
    expect(props(host, 'recording-stop').loading ?? false).toBe(false)
  })

  it('an agent’s is told by its conversation, and is stopped only after a question', async () => {
    const by = { kind: 'agent', conversation: TALK }
    const { host } = await opened({
      recordings: [running({ started_by: by, duration_ms: 8000 })],
      ui: { confirm: () => false },
    })
    expect(words(host, 'recorder-who')).toBe('Recorded by Checkout redesign')
    expect(props(host, 'film-clock').at).toBe(NOW - 8000)
    await host.press('recorder-stop')
    expect(host.dialogs.at(-1)).toMatchObject({
      title: 'Stop this recording?',
      message: 'It was begun by Checkout redesign. What there is of it is kept.',
    })
    expect(calls(host, 'stop')).toEqual([])
  })

  it.each([
    ['a conversation of that name', { started_by: { kind: 'agent', conversation: { id: 'c9', name: 'you' } } }],
    ['the words of whoever called an older worker', { requested_by: 'you' }],
  ])('one isn’t yours for being called “you”: %s', async (_, by) => {
    const { host, fake } = await opened({ recordings: [running(by)], ui: { confirm: () => false } })
    await host.press('recorder-stop')
    expect(host.dialogs).toMatchObject([{ title: 'Stop this recording?' }])
    expect(calls(host, 'stop')).toEqual([])
    // Nor is its end news for the person, and deleting it says that it is somebody's.
    Object.assign(fake.recordings[0], { state: 'ready' })
    await fake.tell('r1', 'finished')
    expect(host.toasts).toEqual([])
    const page = await seen({ of: by, ui: { confirm: () => false } })
    await page.host.press('recording-delete')
    expect(page.host.dialogs).toMatchObject([{ message: expect.stringContaining('It was recorded by') }])
  })

  it('nor for what this device remembers, where the worker says that it is an agent’s', async () => {
    const { host } = await opened()
    await record(host)
    const again = await opened({
      recordings: [running({ recording_id: 'rec-1', started_by: { kind: 'agent', conversation: TALK } })],
      storage: Object.fromEntries(host.storage),
      ui: { confirm: () => false },
    })
    await again.host.press('recorder-stop')
    expect(again.host.dialogs).toMatchObject([{ title: 'Stop this recording?' }])
    expect(calls(again.host, 'stop')).toEqual([])
  })

  it('an agent’s is stopped with a yes, but not another that began meanwhile', async () => {
    let meanwhile = () => {}
    const confirm = () => {
      meanwhile()
      return true
    }
    const agents = running({ started_by: { kind: 'agent' } })
    const { host, fake } = await opened({ recordings: [agents], ui: { confirm } })
    meanwhile = () => {
      fake.recordings = [film({ session_id: 's1', ...agents, recording_id: 'r2' })]
      void fake.tell('r2', 'started')
    }
    await host.press('recorder-stop')
    expect(words(host, 'recorder-who')).toBe('Recorded by an agent')
    expect(calls(host, 'stop')).toEqual([])
    meanwhile = () => {}
    await host.press('recorder-stop')
    expect(calls(host, 'stop')).toHaveLength(1)
  })

  it('is asked about once, however often Stop is pressed', async () => {
    const answers: ((yes: boolean) => void)[] = []
    const confirm = () => new Promise<boolean>((resolve) => answers.push(resolve))
    const { host } = await opened({ recordings: [running({ started_by: { kind: 'agent' } })], ui: { confirm } })
    void host.press('recorder-stop')
    void host.press('recorder-stop')
    await host.settle()
    expect(host.dialogs).toHaveLength(1)
    answers[0](false)
    await host.settle()
    // A no is for that question only.
    void host.press('recorder-stop')
    await host.settle()
    expect(host.dialogs).toHaveLength(2)
    answers[1](true)
    await host.settle()
    expect(calls(host, 'stop')).toHaveLength(1)
  })

  it.each([
    ['what it called itself', { requested_by: 'a nightly check' }, 'Recorded by a nightly check'],
    ['nobody', {}, 'Recorded'],
    ['a person', { started_by: { kind: 'person' }, requested_by: 'x' }, 'Recorded by you'],
  ])('a worker says who began it: %s', async (_, by, says) => {
    const { host } = await opened({ recordings: [running(by)] })
    expect(words(host, 'recorder-who')).toBe(says)
  })

  it('what this device began is still yours another day, by its id alone', async () => {
    const { host } = await opened()
    await record(host)
    const again = await opened({
      recordings: [running({ recording_id: 'rec-1' })],
      storage: Object.fromEntries(host.storage),
    })
    expect(words(again.host, 'recorder-who')).toBe('Recorded by you')
  })

  it.each([
    ['a person’s own has all taps', { kind: 'person' }, true, 'Taps are drawn'],
    ['an agent’s has only its own', { kind: 'agent', conversation: TALK }, true, "The agent's taps are drawn"],
    ['a film that draws none', { kind: 'person' }, false, 'No sound'],
  ])('says whose taps are drawn, whoever has the page: %s', async (_, started_by, taps_drawn, says) => {
    const { host } = await opened({
      tab: { holder: { kind: 'agent', conversation: TALK, since: 1 } },
      recordings: [running({ started_by, taps_drawn })],
    })
    expect(words(host, 'recorder-film')).toBe(says)
    await host.emitObserved('browser::on-session-updated', {
      session_id: 's1',
      active: true,
      holder: { kind: 'person', since: 2 },
      timestamp: 1,
    } as never)
    expect(words(host, 'recorder-film')).toBe(says)
  })

  it('the agent’s line, with Take over, stays over it', async () => {
    const { host } = await opened({
      tab: { holder: { kind: 'agent', conversation: TALK, since: 1 } },
      recordings: [running()],
    })
    expect(exists(host, 'take-over')).toBe(true)
    expect(exists(host, 'recorder-stop')).toBe(true)
    // As the person reads on, only that it is recorded stays; a press brings the rest back.
    await host.emit('screen', 'drag', ['up'])
    expect(exists(host, 'take-over')).toBe(false)
    expect(exists(host, 'recorder-stop')).toBe(true)
    await host.press('recorder-who')
    expect(exists(host, 'take-over')).toBe(true)
    expect(props(host, 'bars').visible).toBe(false)
  })

  it('under a question of the page’s it is small, and says so still', async () => {
    const { host } = await opened({ tab: { asks: 1 }, recordings: [running()] })
    expect(props(host, 'dock-small')).toMatchObject({ text: 'Recording', icon: 'film' })
    await host.press('dock-small')
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('its bar is there while an address is written or something is looked for', async () => {
    const { host } = await opened({ recordings: [running()] })
    await host.press('recorder-who')
    await host.press('address')
    await host.press('recorder-who')
    expect(props(host, 'bars').visible).not.toBe(false)
    await host.press('address-cancel')
    expect(props(host, 'bars').visible).toBe(false)
  })

  it('the clock stays with one reading, and follows one that is far from it', async () => {
    const { host, fake } = await opened({ recordings: [running({ duration_ms: 5000 })] })
    fake.recordings[0].duration_ms = 5400
    await fake.tell('r1', 'started')
    expect(props(host, 'film-clock').at).toBe(NOW - 5000)
    fake.recordings[0].duration_ms = 9000
    await fake.tell('r1', 'started')
    expect(props(host, 'film-clock').at).toBe(NOW - 9000)
  })

  it('among the tabs it is told of each, and only of those', async () => {
    const tabs = [{ session_id: 's2', url: 'https://paylane.example/docs', title: 'Docs' }]
    const { host, fake } = await opened({ tabs, env: { windowClass: 'wide' }, recordings: [running()] })
    expect(exists(host, 'recorded:s1')).toBe(true)
    expect(exists(host, 'recorded:s2')).toBe(false)
    fake.recordings = []
    await fake.tell('r1', 'deleted')
    expect(exists(host, 'recorded:s1')).toBe(false)
  })

  it('a tab that waits for the person tells it too', async () => {
    const asks = [{ handoff_id: 'h1', instructions: 'Sign in', confirm_label: 'Done', timestamp: 5 }]
    const fake = new FakeBrowser([{ ...LAMP, handoffs: asks }])
    fake.recordings = [film({ session_id: 's1', ...running() })]
    const { host } = await start({ fake })
    expect(exists(host, 'waits:s1')).toBe(true)
    expect(exists(host, 'recorded:s1')).toBe(true)
  })

  it('in a list of tabs its row tells it', async () => {
    const { host } = await opened({ catalog: 1, recordings: [running()] })
    expect(rows(host).find((r) => r.key === 's1')).toMatchObject({
      subtitle: 'Recording · shop.acme.example/lamp',
      icon: 'film',
    })
    // It says since when: it can't count.
    expect(words(host, 'film-clock')).toMatch(/^Since \d\d:\d\d:\d\d$/)
  })

  it('on a computer it is a pill over the page, and the bar stays, with a button for it', async () => {
    const { host } = await opened({ env: MAC })
    expect(props(host, 'record')).toMatchObject({ icon: 'film', label: 'Record this page' })
    await host.press('record')
    expect(exists(host, 'recorder-pill')).toBe(true)
    expect(props(host, 'bars').visible).not.toBe(false)
    expect(props(host, 'record')).toMatchObject({ icon: 'circle-stop', label: 'Stop recording' })
    await host.press('record')
    expect(calls(host, 'stop')).toHaveLength(1)
    expect(exists(host, 'recording')).toBe(true)
  })

  it('a computer’s menu has it as well', async () => {
    const { host } = await opened({
      env: MAC,
      recordings: [{ recording_id: 'r0' }],
      ui: choose('Record', 'Recordings'),
    })
    await host.press('tab-menu')
    expect(calls(host, 'start')).toHaveLength(1)
    await host.press('tab-menu')
    const items = (host.menus.at(-1) as { actions: { label: string; hint?: string }[] }).actions
    expect(items.some((a) => a.label === 'Stop recording')).toBe(true)
    expect(items.find((a) => a.label === 'Recordings')?.hint).toBe('2')
    expect(exists(host, 'recordings-page')).toBe(true)
  })

  it('a computer’s menu does what it says, though the page is recorded by then', async () => {
    let meanwhile = async () => {}
    const picks = choose('Record')
    const actionMenu = async (args: unknown) => {
      await meanwhile()
      return picks.actionMenu(args)
    }
    const { host, fake } = await opened({ env: MAC, ui: { actionMenu } as never })
    meanwhile = async () => {
      fake.recordings = [film({ session_id: 's1', ...running({ started_by: { kind: 'person' } }) })]
      await fake.tell('r1', 'started')
    }
    await host.press('tab-menu')
    for (let i = 0; i < 5; i++) await host.settle()
    expect(exists(host, 'recorder-stop')).toBe(true)
    expect([...calls(host, 'start'), ...calls(host, 'stop')]).toEqual([])
  })

  it('nor does it stop another than the one it was opened for', async () => {
    let meanwhile = async () => {}
    const picks = choose('Stop recording')
    const actionMenu = async (args: unknown) => {
      await meanwhile()
      return picks.actionMenu(args)
    }
    const mine = running({ started_by: { kind: 'person' } })
    const { host, fake } = await opened({ env: MAC, recordings: [mine], ui: { actionMenu } })
    meanwhile = async () => {
      fake.recordings = [film({ session_id: 's1', ...mine, recording_id: 'r2' })]
      await fake.tell('r2', 'started')
    }
    await host.press('tab-menu')
    expect(calls(host, 'stop')).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe('That recording had ended already')
  })

  it('one that can’t be stopped goes on, and says why', async () => {
    const { host, fake } = await opened({ recordings: [running({ started_by: { kind: 'person' } })] })
    fake.overrides['browser::recording::stop'] = () => Promise.reject(new HostError('invocation_failed', 'Not now'))
    await host.press('recorder-stop')
    expect(host.toasts.at(-1)?.text).toBe('Not now')
    expect(exists(host, 'recorder-stop')).toBe(true)
    expect(exists(host, 'record-error')).toBe(false)
  })

  it('without a connection Stop waits, and the line stays', async () => {
    const { host } = await opened({ recordings: [running()] })
    await host.env({ online: false })
    expect(props(host, 'recorder-stop').enabled).toBe(false)
    expect(exists(host, 'film-clock')).toBe(true)
    const computer = await opened({ env: { ...MAC, online: false } })
    expect(props(computer.host, 'record').enabled).toBe(false)
  })

  it('the three dots stop it', async () => {
    const { host } = await opened({ recordings: [running({ started_by: { kind: 'person' } })] })
    await host.press('recorder-who')
    await host.press('tab-menu')
    expect(host.findAll({ type: 'Text' }).some((n) => n.props?.text === 'Record')).toBe(false)
    await host.press('more-record')
    expect(isOpen(host, 'more')).toBe(false)
    expect(calls(host, 'stop')).toHaveLength(1)
  })
})

describe('a recording that ends without a press', () => {
  it('one of yours is told of, and shown when asked', async () => {
    const { host, fake } = await opened({ ui: { toast: () => true } })
    await record(host)
    Object.assign(fake.recordings[0], { state: 'ready', duration_ms: 3000 })
    await fake.tell('rec-1', 'finished')
    await host.settle()
    expect(host.toasts.at(-1)).toMatchObject({ text: 'The recording of Desk lamp, brass ended', action: 'See it' })
    expect(exists(host, 'recording')).toBe(true)
  })

  it('one of an agent’s is not', async () => {
    const agents = running({ started_by: { kind: 'agent' } })
    const { host, fake } = await opened({ recordings: [agents] })
    fake.recordings[0].state = 'ready'
    await fake.tell('r1', 'finished')
    expect(exists(host, 'recorder')).toBe(false)
    expect(host.toasts).toEqual([])
  })

  it('one of yours is told of in words alone, where a notice has no button', async () => {
    const { host, fake } = await opened({ catalog: 2, ui: choose('Record') })
    await host.press('tab-menu')
    fake.recordings[0].state = 'ready'
    await fake.tell('rec-1', 'finished')
    expect(host.toasts).toMatchObject([{ text: 'The recording of Desk lamp, brass ended. It is in Recordings' }])
  })

  it('nothing is told to nobody: the app went away while the list was read', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.recordings[0].state = 'ready'
    fake.hold('browser::recording::list')
    await fake.tell('rec-1', 'finished')
    await host.env({ visible: false })
    await fake.release('browser::recording::list')
    await host.settle()
    expect(host.toasts).toEqual([])
    expect(exists(host, 'recorder')).toBe(false)
  })

  it('one of yours of which nothing is left is told of', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.recordings = []
    await fake.tell('rec-1', 'failed')
    expect(host.toasts.at(-1)?.text).toBe('The recording of Desk lamp, brass ended, and nothing of it was kept')
  })

  it('Stop from a tab that the person left meanwhile asks before it takes them there', async () => {
    const tabs = [{ session_id: 's2', url: 'https://paylane.example/docs', title: 'Docs' }]
    const { host, fake } = await opened({ tabs, env: { windowClass: 'wide' }, ui: { toast: () => false } })
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await openTab(host, 's2')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(exists(host, 'recording')).toBe(false)
    expect(host.toasts.at(-1)?.text).toBe('The recording is ready')
  })

  it('nor does it take the place of a new tab’s screen, where something is typed', async () => {
    const { host, fake } = await opened({ env: { windowClass: 'wide' }, ui: { toast: () => false } })
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await host.press('new-tab')
    await host.type('new-tab-field', 'oak shelf')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(exists(host, 'recording')).toBe(false)
    expect(props(host, 'new-tab-field').value).toBe('oak shelf')
    expect(host.toasts.at(-1)?.text).toBe('The recording is ready')
  })
})

describe('a video that is there after the person went to another page', () => {
  const RECORDED = { recordings: [{ recording_id: 'r1' }], ui: { toast: () => false } }

  it('is told of, not opened over it; where they are back, it opens', async () => {
    const { host, fake } = await opened(RECORDED)
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await host.press('tab-menu')
    await host.press('more-recordings')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(exists(host, 'recordings-page')).toBe(true)
    expect(exists(host, 'recording')).toBe(false)
    expect(host.toasts.at(-1)?.text).toBe('The recording is ready')
    await host.back()
    await record(host)
    await host.press('recorder-stop')
    expect(exists(host, 'recording')).toBe(true)
  })

  it('nor over the list that was opened beside the tab', async () => {
    const { host, fake } = await opened({ ...RECORDED, env: { windowClass: 'wide' } })
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await host.press('recordings')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(exists(host, 'recording')).toBe(false)
    expect(host.toasts.at(-1)?.text).toBe('The recording is ready')
  })

  it('nor over another video', async () => {
    let see = (_: boolean) => {}
    const toast = () => new Promise<boolean>((resolve) => (see = resolve))
    const { host, fake } = await opened({ ...RECORDED, ui: { toast } })
    const stopAndGo = async () => {
      await record(host)
      fake.hold('browser::recording::stop')
      await host.press('recorder-stop')
    }
    await stopAndGo()
    await host.press('tab-menu')
    await host.press('more-recordings')
    await fake.release('browser::recording::stop')
    await host.back()
    const seeFirst = see
    await stopAndGo()
    seeFirst(true)
    await host.settle()
    expect(exists(host, 'recording')).toBe(true)
    const pages = host.requests.filter((r) => r.method === 'navPush').length
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(host.requests.filter((r) => r.method === 'navPush')).toHaveLength(pages)
    expect(host.toasts.map((t) => t.text)).toEqual(['The recording is ready', 'The recording is ready'])
  })

  it('nor is it lost there without a word', async () => {
    const { host, fake } = await opened(RECORDED)
    await record(host)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await host.press('tab-menu')
    await host.press('more-recordings')
    fake.recordings = []
    fake.waiting('browser::recording::stop')[0].reject(new HostError('invocation_failed', FULL))
    await host.settle()
    expect(host.toasts.map((t) => t.text)).toEqual([`The recording of Desk lamp, brass wasn't saved: ${FULL}`])
  })
})

describe('a recording that doesn’t come to be', () => {
  it('without ffmpeg it says what is missing, and an agent can be asked for it', async () => {
    const { host, fake } = await opened({ tab: { conversation: TALK } })
    fake.ffmpeg = false
    await record(host)
    expect(words(host, 'line-title')).toBe('Recording needs ffmpeg')
    expect(words(host, 'line-sub')).toBe("It isn't on the engine's machine")
    expect(words(host, 'record-ask')).toBe('Ask Checkout redesign to install it')
    // The words of it are many: it has a line of its own, and stays as the person reads on.
    expect(props(host, 'record-ask').width).toBe(-1)
    await host.emit('screen', 'drag', ['up'])
    expect(exists(host, 'record-ask')).toBe(true)
    await host.press('record-ask')
    expect(host.chats.at(-1)).toMatchObject({ session: 'c1', text: expect.stringContaining('Install ffmpeg') })
    expect(exists(host, 'record-error')).toBe(false)
  })

  it('what is wrong by the time the Chat opens stays in view', async () => {
    let answer: (opened: boolean) => void = () => {}
    const ui = { chat: () => new Promise<boolean>((resolve) => (answer = resolve)) }
    const { host, fake } = await opened({ tab: { conversation: TALK }, ui })
    fake.ffmpeg = false
    await record(host)
    await host.press('record-ask')
    await host.press('load-dismiss')
    fake.ffmpeg = true
    fake.overrides['browser::recording::start'] = () =>
      Promise.reject(new HostError('invocation_failed', 'No room left'))
    await record(host)
    expect(words(host, 'line-sub')).toBe('No room left')
    answer(true)
    await host.settle()
    expect(words(host, 'line-sub')).toBe('No room left')
  })

  it('another reason is said in the worker’s words, and can be put aside or tried again', async () => {
    const { host, fake } = await opened()
    fake.overrides['browser::recording::start'] = () =>
      Promise.reject(new HostError('invocation_failed', 'No room left'))
    await record(host)
    expect([words(host, 'line-title'), words(host, 'line-sub')]).toEqual(["The recording didn't begin", 'No room left'])
    await host.press('load-dismiss')
    expect(exists(host, 'record-error')).toBe(false)
    await record(host)
    delete fake.overrides['browser::recording::start']
    await host.press('record-again')
    expect(exists(host, 'record-error')).toBe(false)
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('what was wrong is forgotten once it is recorded, by whomever', async () => {
    const { host, fake } = await opened()
    fake.ffmpeg = false
    await record(host)
    expect(exists(host, 'record-error')).toBe(true)
    fake.recordings = [film({ session_id: 's1', ...running() })]
    await fake.tell('r1', 'started')
    expect(exists(host, 'record-error')).toBe(false)
    fake.recordings = []
    await fake.tell('r1', 'deleted')
    expect(exists(host, 'record-error')).toBe(false)
  })

  it('nor is it said beside one that began while the worker was asked why', async () => {
    const { host, fake } = await opened()
    fake.overrides['browser::recording::start'] = () =>
      Promise.reject(new HostError('invocation_failed', 'No room left'))
    fake.hold('browser::doctor')
    await record(host)
    fake.recordings = [film({ recording_id: 'r9', session_id: 's1', state: 'recording' })]
    await fake.tell('r9', 'started')
    fake.ffmpeg = false
    await fake.release('browser::doctor')
    await host.settle()
    expect(exists(host, 'recorder-stop')).toBe(true)
    expect(exists(host, 'record-error')).toBe(false)
  })

  it('nor beside one that began after the one that was lost', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.overrides['browser::recording::stop'] = () => {
      fake.recordings = [film({ recording_id: 'r9', session_id: 's1', state: 'recording' })]
      return Promise.reject(new HostError('invocation_failed', FULL))
    }
    await host.press('recorder-stop')
    expect(exists(host, 'recorder-stop')).toBe(true)
    expect(exists(host, 'record-error')).toBe(false)
    expect(host.toasts.map((t) => t.text)).toEqual([`The recording of Desk lamp, brass wasn't saved: ${FULL}`])
  })

  describe('where the list can’t be read after the worker began it', () => {
    /** As the worker of today answers. */
    const BEGAN = {
      ok: true,
      recording_id: 'r9',
      path: '/r/r9.mp4',
      format: 'mp4',
      width: 780,
      height: 1688,
      started_by: { kind: 'person' },
      taps_drawn: true,
    }
    const begins = (fake: FakeBrowser) => {
      fake.overrides['browser::recording::start'] = (p) => {
        fake.recordings = [film({ ...BEGAN, session_id: p.session_id, state: 'recording' })]
        return BEGAN
      }
    }
    const unread = (fake: FakeBrowser) => {
      fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    }
    const read = async (host: TestHost, fake: FakeBrowser) => {
      delete fake.overrides['browser::recording::list']
      await fake.tell('r9', 'kept')
      await host.settle()
    }

    it('it has its line and its Stop, by what the worker answered', async () => {
      const { host, fake } = await opened()
      begins(fake)
      fake.hold('browser::recording::list')
      await record(host)
      await host.tick(3000)
      fake.release('browser::recording::list', Promise.reject(new HostError('invocation_failed', 'No disk')))
      await host.settle()
      expect([words(host, 'recorder-who'), words(host, 'recorder-film')]).toEqual(['Recorded by you', 'Taps are drawn'])
      // Since the worker said so, not since the list failed.
      expect(props(host, 'film-clock').at).toBe(NOW)
      expect(exists(host, 'record-error')).toBe(false)
      await read(host, fake)
      expect(exists(host, 'recorder-stop')).toBe(true)
      expect(host.toasts).toEqual([])
    })

    it('Stop ends it, and nothing is left of its line, nor in its page', async () => {
      const { host, fake } = await opened()
      begins(fake)
      unread(fake)
      await record(host)
      await host.press('recorder-stop')
      expect(calls(host, 'stop').map((c) => c.session_id)).toEqual(['s1'])
      expect(exists(host, 'recording-video')).toBe(true)
      await host.back()
      expect(exists(host, 'recorder')).toBe(false)
      await read(host, fake)
      expect(exists(host, 'recorder')).toBe(false)
      expect(host.toasts).toEqual([])
    })

    it('an older worker’s answer does as well', async () => {
      const { host, fake } = await opened()
      unread(fake)
      await record(host)
      expect([words(host, 'recorder-who'), words(host, 'recorder-film')]).toEqual(['Recorded by you', 'No sound'])
      expect(exists(host, 'recorder-stop')).toBe(true)
    })

    it.each([
      ['Desk lamp, brass', {}],
      ['An incognito tab', { incognito: true }],
      ['shop.acme.example', { title: '' }],
    ])('the next reading has the last word, that it ended: %s', async (name, tab) => {
      const { host, fake } = await opened({ tab })
      begins(fake)
      unread(fake)
      await record(host)
      fake.recordings = []
      await read(host, fake)
      expect(exists(host, 'recorder')).toBe(false)
      expect(host.toasts.map((t) => t.text)).toEqual([`The recording of ${name} ended, and nothing of it was kept`])
    })

    it('one that can be read and doesn’t have it is believed', async () => {
      const { host, fake } = await opened()
      fake.overrides['browser::recording::start'] = () => BEGAN
      await record(host)
      expect(exists(host, 'recorder')).toBe(false)
    })

    const OTHER = running({ recording_id: 'r10', started_by: { kind: 'agent', conversation: TALK } })

    it.each([
      ['it ended', [{ recording_id: 'r9' }], null],
      ['it isn’t there', [], null],
      ['another began', [OTHER], 'Recorded by Checkout redesign'],
    ] as const)('what a reading said since is not undone by one that fails: %s', async (_, first, says) => {
      const { host, fake } = await opened()
      begins(fake)
      fake.hold('browser::recording::list')
      await record(host)
      await fake.tell('r9', 'finished')
      unread(fake)
      fake.release('browser::recording::list', { recordings: first.map((r) => film({ session_id: 's1', ...r })) })
      await host.settle()
      expect(calls(host, 'list').length).toBeGreaterThan(2)
      expect(exists(host, 'recorder')).toBe(says !== null)
      if (says) expect(words(host, 'recorder-who')).toBe(says)
    })

    it.each([
      ['from before it began, says nothing of it', [], 'Recorded by you'],
      ['tells that it ended', [{ recording_id: 'r9' }], null],
      ['tells that another began', [OTHER], 'Recorded by Checkout redesign'],
    ] as const)('a reading that was on its way %s', async (_, first, says) => {
      const { host, fake } = await opened()
      begins(fake)
      fake.hold('browser::recording::list')
      await fake.tell('r8', 'deleted')
      await record(host)
      unread(fake)
      fake.release('browser::recording::list', { recordings: first.map((r) => film({ session_id: 's1', ...r })) })
      await host.settle()
      expect(exists(host, 'recorder')).toBe(says !== null)
      if (says) expect(words(host, 'recorder-who')).toBe(says)
    })

    it.each([
      ['timeout', true, 'The recording may not have begun'],
      ['connection_lost', true, 'The recording may not have begun'],
      ['not_connected', true, "The recording didn't begin"],
      ['timeout', false, "The recording didn't begin"],
    ])('a start without an answer claims only what is known: %s, unread %s', async (code, isUnread, title) => {
      const { host, fake } = await opened()
      fake.overrides['browser::recording::start'] = () => Promise.reject(new HostError(code, 'No answer'))
      if (isUnread) unread(fake)
      await record(host)
      expect(words(host, 'line-title')).toBe(title)
    })

    it('its page doesn’t say that it is gone, for a list from before', async () => {
      const { host, fake } = await opened()
      begins(fake)
      unread(fake)
      await record(host)
      fake.overrides['browser::recording::get'] = () => Promise.reject(new HostError('invocation_failed', 'Not now'))
      await host.press('recorder-stop')
      expect(exists(host, 'recording-gone')).toBe(false)
      expect(props(host, 'recording-error').detail).toBe('Not now')
      delete fake.overrides['browser::recording::get']
      await host.press('recording-retry')
      expect(exists(host, 'recording-video')).toBe(true)
    })

    it('a Stop that the worker refuses says so and claims nothing, and the next one settles it', async () => {
      const { host, fake } = await opened()
      begins(fake)
      unread(fake)
      await record(host)
      fake.overrides['browser::recording::stop'] = () => Promise.reject(new HostError('invocation_failed', 'Not now'))
      await host.press('recorder-stop')
      expect(host.toasts.map((t) => t.text)).toEqual(['Not now'])
      expect(exists(host, 'record-error')).toBe(false)
      expect(exists(host, 'recorder-stop')).toBe(true)
      // It was over after all: the worker has none to stop.
      fake.overrides['browser::recording::stop'] = () => ({ ok: false, duration_ms: 0, frames: 0 })
      await host.press('recorder-stop')
      await host.back()
      expect(exists(host, 'recorder')).toBe(false)
    })
  })

  it('a Stop that the worker took leaves no line, though the list can’t be read after it', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    await host.press('recorder-stop')
    expect(exists(host, 'recording-video')).toBe(true)
    await host.back()
    expect(exists(host, 'recorder')).toBe(false)
    // A reading that finds it running still has the last word.
    delete fake.overrides['browser::recording::list']
    Object.assign(fake.recordings[0], { state: 'recording' })
    await fake.tell('rec-1', 'started')
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('nor is the line taken from one that a reading since then found', async () => {
    const { host, fake } = await opened()
    await record(host)
    fake.overrides['browser::recording::stop'] = () => ({ ok: true })
    fake.hold('browser::recording::list')
    await host.press('recorder-stop')
    await fake.tell('rec-1', 'kept')
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    fake.release('browser::recording::list', { recordings: fake.recordings })
    await host.settle()
    await host.back()
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('it had begun, and only the answer was lost', async () => {
    const { host, fake } = await opened()
    fake.overrides['browser::recording::start'] = (p) => {
      fake.recordings = [film({ recording_id: 'r9', session_id: p.session_id, state: 'recording' })]
      return Promise.reject(new HostError('timeout', 'late'))
    }
    await record(host)
    expect(exists(host, 'record-error')).toBe(false)
    expect(exists(host, 'recorder-stop')).toBe(true)
    // The line says that it is recorded: that the answer is late would say that it isn't.
    expect(host.toasts).toEqual([])
  })

  it('somebody else was first, and the worker says so', async () => {
    const { host, fake } = await opened()
    fake.overrides['browser::recording::start'] = (p) => {
      fake.recordings = [film({ recording_id: 'r9', session_id: p.session_id, state: 'recording' })]
      return Promise.reject(new HostError('invocation_failed', 'This tab is already being recorded'))
    }
    await record(host)
    expect(exists(host, 'recorder-stop')).toBe(true)
    expect(host.toasts.at(-1)?.text).toBe('This tab is already being recorded')
  })

  it('one that broke off is shown with what there is of it, or said to be lost', async () => {
    const { host, fake } = await opened()
    const breaks = (left: object | null) => {
      fake.overrides['browser::recording::stop'] = () => {
        if (left) Object.assign(fake.recordings[0], left)
        else fake.recordings.shift()
        return Promise.reject(new HostError('invocation_failed', 'The disk is full'))
      }
    }
    await record(host)
    breaks({ state: 'recovered', note: 'The disk is full', duration_ms: 3000 })
    await host.press('recorder-stop')
    expect(props(host, 'recording-note')).toMatchObject({ headline: "It isn't whole", detail: 'The disk is full' })
    expect(exists(host, 'recording-video')).toBe(true)
    await host.back()
    await record(host)
    breaks(null)
    await host.press('recorder-stop')
    expect(exists(host, 'recording')).toBe(false)
    expect([words(host, 'line-title'), words(host, 'line-sub')]).toEqual([
      "The recording wasn't saved",
      'The disk is full',
    ])
    // Its line is in sight: no notice says the same.
    expect(host.toasts).toEqual([])
  })

  it.each(['recovered', 'unfinished'])('one that isn’t whole is never told of as ready: %s', async (state) => {
    const tabs = [{ session_id: 's2', url: 'https://paylane.example/docs', title: 'Docs' }]
    const ui = { toast: () => true }
    const { host, fake } = await opened({ tabs, env: { windowClass: 'wide' }, ui })
    await record(host)
    breaksOff(fake, { state })
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await openTab(host, 's2')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(host.toasts).toMatchObject([{ text: `The recording isn't whole: ${FULL}`, action: 'See it', kind: 'error' }])
    expect(props(host, 'recording-note').detail).toBe(FULL)
    expect(exists(host, 'recording-video')).toBe(state === 'recovered')
  })

  it('nor where a notice has no button, nor when it ended by itself', async () => {
    const { host, fake } = await opened({ catalog: 2, ui: choose('Record') })
    await host.press('tab-menu')
    Object.assign(fake.recordings[0], {
      state: 'unfinished',
      note: '[out#0/mp4 @ 0x1951e7c0] No space left on device.\nExiting',
    })
    await fake.tell('rec-1', 'finished')
    expect(host.toasts).toMatchObject([
      {
        text: `The recording of Desk lamp, brass isn't whole: No space left on device. Exiting. It is in Recordings`,
        kind: 'error',
      },
    ])
  })

  it('in its own page the page says it, and a notice once the person left', async () => {
    const of = running({ started_by: { kind: 'person' } })
    const { host, fake } = await seen({ of })
    breaksOff(fake, { state: 'unfinished' })
    await host.press('recording-stop')
    expect(props(host, 'recording-note')).toMatchObject({ headline: "It isn't whole", detail: FULL })
    expect(words(host, 'recording-not')).toMatch(/^There is no video yet/)
    expect(host.toasts).toEqual([])

    const left = await seen({ of, ui: { toast: () => false } })
    breaksOff(left.fake, { state: 'unfinished' })
    left.fake.hold('browser::recording::stop')
    await left.host.press('recording-stop')
    await left.host.back()
    await left.fake.release('browser::recording::stop')
    await left.host.settle()
    expect(exists(left.host, 'recording')).toBe(false)
    expect(left.host.toasts).toMatchObject([{ text: `The recording isn't whole: ${FULL}`, action: 'See it' }])
  })

  it('one of which nothing is left says why in its own page', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    breaksOff(fake, null)
    await host.press('recording-stop')
    expect(props(host, 'recording-gone')).toMatchObject({
      title: "This recording wasn't saved",
      description: expect.stringMatching(`^${FULL}`),
    })
    expect(host.toasts).toEqual([])
  })

  it('and in a notice where the person is elsewhere by then', async () => {
    const tabs = [{ session_id: 's2', url: 'https://paylane.example/docs', title: 'Docs' }]
    const { host, fake } = await opened({ tabs, env: { windowClass: 'wide' } })
    await record(host)
    breaksOff(fake, null)
    fake.hold('browser::recording::stop')
    await host.press('recorder-stop')
    await openTab(host, 's2')
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(host.toasts).toHaveLength(1)
    expect(host.toasts[0]).toMatchObject({ kind: 'error' })
    expect(host.toasts[0].text).toMatch(`The recording of Desk lamp, brass wasn't saved: ${FULL}`)
  })
})

describe('the recordings', () => {
  const FILMS = [
    { recording_id: 'r4', session_id: 's1', state: 'recording', started_by: { kind: 'agent', conversation: TALK } },
    { recording_id: 'r3', session_id: 's9', title: 'Orders', size_bytes: 2_600_000, started_by: { kind: 'person' } },
    { recording_id: 'r2', session_id: 's1', missing: true, has_poster: false },
    { recording_id: 'r1', session_id: 's1', state: 'unfinished', incognito: true, title: undefined, url: undefined },
  ]
  const list = (host: TestHost) =>
    ((host.find('recordings-list').items ?? []) as Record<string, unknown>[]).map((r) => [r.key, r.title, r.subtitle])

  it('of a tab are in its three dots, and of all are one press further', async () => {
    const { host } = await opened({ recordings: FILMS })
    await host.press('recorder-who')
    await host.press('tab-menu')
    expect(words(host, 'more-recordings-count')).toBe('3')
    await host.press('more-recordings')
    expect(list(host)).toEqual([
      ['r4', 'Desk lamp, brass', 'Recording now · by Checkout redesign'],
      ['r2', 'Desk lamp, brass', 'Its video is gone'],
      ['r1', 'An incognito tab', 'Not a video yet'],
    ])
    await host.select('recordings-which', 1)
    expect(list(host)).toContainEqual(['r3', 'Orders', '0:12 · 2.6 MB · by you'])
    expect(props(host, 'recordings-page').subtitle).toBe('4 recordings, 5.4 MB')
    // Its still, where it has one; a dot for the one being made.
    const all = host.find('recordings-list').items as { kind?: number; still?: unknown }[]
    expect(all.map((r) => r.kind ?? 0)).toEqual([2, 0, 1, 0])
    expect(all[1].still).toEqual({ fn: 'browser::recording::read', payload: { recording_id: 'r3', poster: true } })
  })

  it('shows a closed profile beside its tab without asking for profiles', async () => {
    const profile = { id: 'work', name: 'Work', agents: false }
    const fake = new FakeBrowser([{ ...LAMP, profile }])
    fake.profiles = [profile]
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1', profile: profile.id })]
    const { host } = await start({ fake })
    await host.press('recordings')
    expect(list(host)).toEqual([['r1', 'Desk lamp, brass · Work', '0:12 · 1.4 MB']])
    expect(callsOf(host, 'browser::profiles::list')).toEqual([])
  })

  it('one that this app can’t read is left out, the others stay', async () => {
    const bad = [{ recording_id: 'r2', session_id: 's1', state: 'melted' }, { recording_id: 7 }]
    const { host } = await opened({ recordings: [...bad, { recording_id: 'r1' }] })
    await host.press('tab-menu')
    expect(words(host, 'more-recordings-count')).toBe('1')
  })

  it.each([
    [300, '1 KB'],
    [999_600, '1.0 MB'],
    [9_960_000, '10 MB'],
    [999_600_000, '1.0 GB'],
  ])('say how large they are in few digits: %i', async (size_bytes, says) => {
    const { host } = await opened({ recordings: [{ recording_id: 'r1', size_bytes }] })
    await host.press('tab-menu')
    await host.press('more-recordings')
    expect(props(host, 'recordings-page').subtitle).toBe(`1 recording, ${says}`)
  })

  it('a tab without any has no row for them', async () => {
    const { host } = await opened({ recordings: [{ recording_id: 'r1', session_id: 's9' }] })
    await host.press('tab-menu')
    expect(exists(host, 'more-recordings')).toBe(false)
  })

  it.each([
    ['held in the hands', {}],
    ['a computer', MAC],
  ])('are one press from the tabs: %s', async (_, env) => {
    const fake = new FakeBrowser([LAMP])
    const { host } = await start({ fake, env })
    await host.press('recordings')
    expect(exists(host, 'recordings-which')).toBe(false)
    expect(props(host, 'recordings-empty').title).toBe('No recordings yet')
    expect(props(host, 'recordings-page').subtitle ?? null).toBe(null)
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1' })]
    await fake.tell('r1', 'started')
    expect(list(host)).toHaveLength(1)
  })

  it('are read again after a failure', async () => {
    const fake = new FakeBrowser([LAMP])
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    const { host } = await start({ fake })
    await host.press('recordings')
    expect(props(host, 'recordings-error').detail).toBe('No disk')
    delete fake.overrides['browser::recording::list']
    await host.press('recordings-retry')
    expect(exists(host, 'recordings-error')).toBe(false)
  })

  it('a reading that something overtook is followed by another', async () => {
    const { host, fake } = await opened()
    fake.hold('browser::recording::list')
    await fake.tell('x', 'deleted')
    fake.recordings = [film({ session_id: 's1', ...running() })]
    await fake.tell('r1', 'started')
    await fake.release('browser::recording::list', { recordings: [] })
    await host.settle()
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('also where the first reading fails', async () => {
    const { host, fake } = await opened()
    fake.hold('browser::recording::list')
    await fake.tell('r1', 'deleted')
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1', state: 'recording' })]
    await fake.tell('r1', 'started')
    const before = calls(host, 'list').length
    const [first] = fake.waiting('browser::recording::list')
    fake.release('browser::recording::list', Promise.reject(new HostError('invocation_failed', 'No disk')))
    await host.settle()
    expect(first).toBeDefined()
    expect(calls(host, 'list')).toHaveLength(before + 1)
    expect(exists(host, 'recorder-stop')).toBe(true)
  })

  it('a reading that fails is not tried again for nothing', async () => {
    const { host, fake } = await opened()
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    const before = calls(host, 'list').length
    await fake.tell('r1', 'deleted')
    await host.settle()
    expect(calls(host, 'list')).toHaveLength(before + 1)
  })

  it('nobody hears of them while the app is away, and they are read on the way back', async () => {
    const { host, fake } = await opened()
    expect(subsOf(host, 'browser::on-recording-changed')).toHaveLength(1)
    await host.env({ visible: false })
    expect(subsOf(host, 'browser::on-recording-changed')).toEqual([])
    fake.recordings = [film({ session_id: 's1', ...running() })]
    await host.env({ visible: true })
    expect(exists(host, 'recorder-stop')).toBe(true)
    fake.recordings = []
    await host.env({ online: false })
    await host.env({ online: true })
    expect(exists(host, 'recorder')).toBe(false)
  })

  it('their page is read again once there is a connection', async () => {
    const { host, fake } = await opened({ recordings: [running()] })
    await host.press('recorder-who')
    await host.press('tab-menu')
    await host.press('more-recordings')
    await host.env({ online: false })
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1' })]
    await host.env({ online: true })
    expect(list(host).map(([, , says]) => says)).toEqual(['0:12 · 1.4 MB'])
  })
})

describe('a recording', () => {
  it('is played from the worker', async () => {
    const { host } = await seen({ of: { duration_ms: 12_900 } })
    expect(String(props(host, 'recording').subtitle)).toContain('0:12 ·')
    expect(props(host, 'recording-video')).toMatchObject({
      label: 'Desk lamp, brass',
      src: { fn: 'browser::recording::read', payload: { recording_id: 'r1' } },
      poster: 'data:image/jpeg;base64,AAAA',
      seconds: 12,
    })
    // What a person sees signed in stays off the device.
    expect((props(host, 'recording-video').src as { key?: string }).key).toBeUndefined()
    expect(calls(host, 'read')).toEqual([])
    expect(subsOf(host, 'browser::on-recording-changed')).toContainEqual({
      args: {},
      filters: { 'input.recording_id': { $eq: 'r1' } },
    })
  })

  it.each([
    ['a phone’s on a phone', 'compact', [780, 1688], 176],
    ['a computer’s on a phone fills it', 'compact', [1280, 800], -1],
    ['a phone’s on a computer', 'wide', [780, 1688], 176],
    ['a computer’s on a computer', 'wide', [1280, 800], 608],
    ['a very wide one', 'wide', [2000, 800], 640],
  ] as const)('is no taller than leaves the rest in sight: %s', async (_, windowClass, [width, height], wide) => {
    // An iii app tells a script of catalogue 1 nothing of its width.
    const { host } = await seen({ env: { windowClass, width: 0, height: 0 }, of: { width, height } })
    expect(props(host, 'recording-video').width).toBe(wide)
  })

  it('has marks where something was done in it, as the worker says', async () => {
    const moments = [
      { at_ms: 2500, kind: 'tap', text: 'Pressed' },
      { at_ms: 7000, kind: 'write', text: 'Wrote in “Email”' },
    ]
    const { host, fake } = await seen({ of: { moments }, tab: { conversation: TALK } })
    // Beside the recording, not in it.
    const answer = fake.answer('browser::recording::get', { recording_id: 'r1' }) as Record<string, object>
    expect(answer.moments).toEqual(moments)
    expect(answer.recording).not.toHaveProperty('moments')
    expect(props(host, 'recording-video').marks).toEqual([
      { at: 2.5, label: 'Pressed' },
      { at: 7, label: 'Wrote in “Email”' },
    ])
    expect(callsOf(host, 'browser::steps::read')).toEqual([])
    await host.press('recording-show')
    const { session, text } = host.chats.at(-1) as unknown as { session: string; text: string }
    expect(session).toBe('c1')
    expect(text).toContain('`Desk lamp, brass` (`https://shop.acme.example/lamp`): 0:12, 780 × 1688.')
    expect(text).toContain('- 0:07 `Wrote in “Email”`')
    expect(text).toContain('`r1`: `browser::recording::get`')
    expect(text).not.toContain('iii://')
  })

  it('with more done in it than there is room for has the first of it, and says so in the Chat', async () => {
    const moments = Array.from({ length: 70 }, (_, i) => ({ at_ms: i * 100, kind: 'tap', text: `Press ${i}` }))
    const { host } = await seen({ of: { moments } })
    expect(props(host, 'recording-video').marks).toHaveLength(64)
    await host.press('recording-show')
    const { text } = host.chats.at(-1) as unknown as { text: string }
    expect(text).toContain('`Press 39`\n- and 30 more')
    expect(text).not.toContain('Press 40')
  })

  it('of a worker that keeps no moments has the agent’s steps, while its tab is there', async () => {
    const step = (id: number, began: number) => ({ id, rev: 1, text: `Step ${id}`, began, ended: began, ok: true })
    const of = { started_ms: 1000, ended_ms: 9000 }
    const fake = new FakeBrowser([LAMP])
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1', ...of })]
    fake.steps.s1 = [step(4, 9500), step(3, 6000), step(2, 2000), step(1, 500)]
    const { host } = await start({ fake })
    await host.press('recordings')
    await host.itemPress('recordings-list', 'r1')
    expect(props(host, 'recording-video').marks).toEqual([
      { at: 1, label: 'Step 2' },
      { at: 5, label: 'Step 3' },
    ])
    await host.back()
    fake.tabs = []
    await host.emitObserved('browser::on-session-stopped', { session_id: 's1', reason: 'closed', timestamp: 1 })
    const read = callsOf(host, 'browser::steps::read').length
    await host.itemPress('recordings-list', 'r1')
    expect(callsOf(host, 'browser::steps::read')).toHaveLength(read)
    expect(props(host, 'recording-video').marks ?? []).toEqual([])
  })

  it('of two readings of those steps the later one is so', async () => {
    const fake = new FakeBrowser([LAMP])
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1', started_ms: 1000, ended_ms: 9000 })]
    const { host } = await start({ fake })
    await host.press('recordings')
    fake.hold('browser::steps::read')
    await host.itemPress('recordings-list', 'r1')
    await fake.tell('r1', 'saved')
    const [first, last] = fake.waiting('browser::steps::read')
    last.resolve({ steps: [{ id: 2, rev: 1, text: 'Step 2', began: 2000, ended: 2000, ok: true }] })
    await host.settle()
    first.resolve({ steps: [] })
    await host.settle()
    expect(props(host, 'recording-video').marks).toEqual([{ at: 1, label: 'Step 2' }])
  })

  it('is shown to whose agent made it, though its tab is gone', async () => {
    const { host } = await seen({ of: { started_by: { kind: 'agent', conversation: TALK } } })
    expect(words(host, 'recording-who')).toBe('Recorded by Checkout redesign')
    expect(words(host, 'recording-show')).toBe('Show it to Checkout redesign')
    const other = await seen()
    expect(words(other.host, 'recording-show')).toBe('Show it to an agent')
  })

  it('keeps a closed profile’s recording out of chat and the clipboard, but lets the person watch, save and share', async () => {
    const { host, fake } = await seen({ of: { session_id: 'gone', profile: 'work', size_bytes: 3 } })
    fake.profiles = [{ id: 'work', name: 'Work', agents: false }]
    expect(exists(host, 'recording-video')).toBe(true)
    await host.press('recording-show')
    expect([host.chats, host.clipboard]).toEqual([[], []])
    expect(host.toasts.at(-1)?.text).toContain("Can't ask")
    await host.press('recording-save')
    expect(calls(host, 'keep')).toEqual([{ recording_id: 'r1' }])
    fake.video = 'AAAA'
    await host.press('recording-share')
    expect(host.shared).toHaveLength(1)
  })

  it('checks the recording’s profile again before copying when its chat fails to open', async () => {
    let answer: (opened: boolean) => void = () => {}
    const ui = { chat: () => new Promise<boolean>((resolve) => (answer = resolve)) }
    const of = { session_id: 'gone', profile: 'work', started_by: { kind: 'agent', conversation: TALK } }
    const { host, fake } = await seen({ of, ui })
    const profile = { id: 'work', name: 'Work', agents: true }
    fake.profiles = [profile]
    await host.press('recording-show')
    expect(host.chats).toHaveLength(1)
    profile.agents = false
    answer(false)
    await host.settle()
    expect(host.clipboard).toEqual([])
    expect(host.toasts.at(-1)?.text).toContain("Can't ask")
  })

  it('checks the recording’s profile for Copy for the chat on an older app', async () => {
    const { host, fake } = await seen({ of: { profile: 'work' }, catalog: 5 })
    fake.profiles = [{ id: 'work', name: 'Work', agents: false }]
    expect(words(host, 'recording-show')).toBe('Copy for the chat')
    await host.press('recording-show')
    expect([host.chats, host.clipboard]).toEqual([[], []])
    expect(host.toasts.at(-1)?.text).toContain("Can't ask")
  })

  it('says until when it is kept, and what Save does', async () => {
    const { host } = await seen({ of: { expires_ms: new Date(2027, 0, 6, 13, 40).getTime() } })
    expect(words(host, 'recording-until')).toBe(
      'Kept here until Jan 6, 13:40, or less if space runs out. Save puts a copy in Storage.',
    )
    await host.press('recording-save')
    expect(calls(host, 'keep')).toEqual([{ recording_id: 'r1' }])
    const copy = host.requests.find((r) => r.args.fn === 'browser::recording::keep')
    expect(copy?.args.timeoutMs).toBe(120_000)
    expect(words(host, 'recording-save')).toBe('In Storage')
    expect(words(host, 'recording-until')).toBe(
      'A copy is in Storage, in studio. This one is kept here until Jan 6, 13:40, or less if space runs out.',
    )
    await host.press('recording-save')
    expect(calls(host, 'keep')).toHaveLength(1)
    expect(host.clipboard).toEqual(['iii://storage/studio/recordings/r1.mp4'])
    await host.press('recording-show')
    expect(JSON.stringify(host.chats.at(-1))).toContain('iii://storage/studio/recordings/r1.mp4')
  })

  it('without an age limit is kept until somebody deletes it', async () => {
    const { host } = await seen()
    expect(words(host, 'recording-until')).toBe(
      'Kept here until somebody deletes it, or space runs out. Save puts a copy in Storage.',
    )
  })

  it('goes in the bucket the person names, where there are several', async () => {
    const asked: unknown[] = []
    const prompt = (args: unknown) => {
      asked.push(args)
      return ' client '
    }
    const { host, fake } = await seen({ ui: { prompt } })
    const refuse = `handler error: ${SEVERAL}`
    fake.overrides['browser::recording::keep'] = (p) => {
      if (!p.bucket) return Promise.reject(new HostError('invocation_failed', refuse))
      delete fake.overrides['browser::recording::keep']
      return fake.answer('browser::recording::keep', p)
    }
    await host.press('recording-save')
    expect(asked).toMatchObject([{ message: 'Storage has several buckets (studio, client).' }])
    expect(calls(host, 'keep').at(-1)).toEqual({ recording_id: 'r1', bucket: 'client' })
    expect(words(host, 'recording-until')).toContain('in client')
  })

  it('in which bucket isn’t asked over another screen: that it isn’t saved is said there', async () => {
    const asked: unknown[] = []
    const { host, fake } = await seen({ ui: { prompt: (args: unknown) => asked.push(args) && 'client' } as never })
    let refuse: (err: Error) => void = () => {}
    fake.overrides['browser::recording::keep'] = () => new Promise((_, reject) => (refuse = reject))
    await host.press('recording-save')
    await host.back()
    refuse(new HostError('invocation_failed', SEVERAL))
    await host.settle()
    expect(asked).toEqual([])
    expect(calls(host, 'keep')).toHaveLength(1)
    expect(host.toasts.at(-1)?.text).toBe("The recording isn't saved: Storage has several buckets (studio, client)")
  })

  it('goes nowhere when the person names no bucket', async () => {
    const { host, fake } = await seen({ ui: { prompt: () => null } as never })
    fake.overrides['browser::recording::keep'] = () => Promise.reject(new HostError('invocation_failed', SEVERAL))
    await host.press('recording-save')
    expect(calls(host, 'keep')).toHaveLength(1)
    expect(host.toasts).toEqual([])
    expect(words(host, 'recording-save')).toBe('Save')
  })

  it('is in Storage once the worker says so to whoever asked, heard of or not', async () => {
    const { host, fake } = await seen()
    fake.overrides['browser::recording::keep'] = () => {
      fake.recordings[0].kept = { bucket: 'studio', key: 'a.mp4' }
      return {}
    }
    await host.press('recording-save')
    expect(words(host, 'recording-save')).toBe('In Storage')
  })

  it('says in the worker’s words why it isn’t in Storage, or that it is on its way', async () => {
    const { host, fake } = await seen()
    const fails = (code: string, says: string) => {
      fake.overrides['browser::recording::keep'] = () => Promise.reject(new HostError(code, says))
    }
    fails('invocation_failed', 'There is no storage worker')
    await host.press('recording-save')
    expect(host.toasts.at(-1)?.text).toBe('There is no storage worker')
    fails('timeout', 'late')
    await host.press('recording-save')
    expect(host.toasts.at(-1)?.text).toContain('still being copied')
    delete fake.overrides['browser::recording::keep']
    fake.answer('browser::recording::keep', { recording_id: 'r1' })
    await host.settle()
    expect(words(host, 'recording-save')).toBe('In Storage')
  })

  it('is shared whole, put together from its parts', async () => {
    const { host, fake } = await seen({ of: { size_bytes: 14 } })
    fake.video = 'AAAABBBBCCCCDDDDEEE='
    fake.chunk = 8
    await host.press('recording-share')
    expect(calls(host, 'read').map((p) => p.offset)).toEqual([0, 6, 12])
    expect(host.shared).toEqual([
      {
        data: fake.video,
        mime: 'video/mp4',
        filename: expect.stringMatching(/^recording-shop\.acme\.example-\d{8}-\d{6}\.mp4$/),
      },
    ])
  })

  it('is shared at its largest too: the script has the room and the time for it', async () => {
    const bytes = 6_000_000
    const { host, fake } = await seen({ of: { size_bytes: bytes } })
    fake.video = 'A'.repeat((bytes / 3) * 4)
    await host.press('recording-share')
    expect(calls(host, 'read')).toHaveLength(8)
    expect((host.shared[0] as { data: string }).data.length).toBe(8_000_000)
    expect(host.failed).toBeFalsy()
  })

  it('isn’t shared when a part of it is cut, nor once the person left', async () => {
    const { host, fake } = await seen({ of: { size_bytes: 14 } })
    fake.overrides['browser::recording::read'] = () => ({ data: 'AAAABBB=', size: 14, mime: 'video/mp4' })
    await host.press('recording-share')
    expect(host.shared).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe("The video couldn't be read whole")
    expect(calls(host, 'read')).toHaveLength(1)
    delete fake.overrides['browser::recording::read']
    fake.video = 'AAAABBBBCCCCDDDDEEE='
    fake.hold('browser::recording::read')
    await host.press('recording-share')
    await host.back()
    await fake.release('browser::recording::read')
    await host.settle()
    expect(host.shared).toEqual([])
  })

  it.each([
    ['nothing came', { size_bytes: 14 }, ''],
    ['it is empty', { size_bytes: 0 }, ''],
    ['the file is longer than was listed', { size_bytes: 12 }, 'AAAABBBBCCCCDDDDEEEE'],
    ['the file is shorter', { size_bytes: 15 }, 'AAAABBBBCCCCDDDD'],
    ['it was listed as empty', { size_bytes: 0 }, 'AAAA'],
  ])('isn’t shared when it can’t be had whole: %s', async (_, of, video) => {
    const { host, fake } = await seen({ of })
    fake.video = video
    fake.chunk = 8
    await host.press('recording-share')
    expect(host.shared).toEqual([])
    expect(host.toasts.map((t) => t.text)).toEqual(["The video couldn't be read whole"])
    // It is known with the first part: the rest isn't read for nothing.
    expect(calls(host, 'read')).toHaveLength(1)
  })

  it.each([
    ['cancelled', []],
    ['failed', ['The disk is full']],
  ])('a download that the person gives up is nothing that happened, a failed one is told: %s', async (code, says) => {
    const { host } = await seen({ env: MAC, of: { size_bytes: 3 } })
    // The iii app asks where to; it answers with this in place of a path.
    host.saved.push = () => {
      void host.fail(host.requests.at(-1)?.reqId as number, code, 'The disk is full')
      return 0
    }
    await host.press('recording-share')
    expect(host.requests.at(-1)?.method).toBe(code === 'cancelled' ? 'saveFile' : 'toast')
    expect(host.toasts.map((t) => t.text)).toEqual(says)
    expect(props(host, 'recording-share').loading ?? false).toBe(false)
  })

  it('on a computer is downloaded, and says to where', async () => {
    const { host } = await seen({ env: MAC, of: { size_bytes: 3 } })
    expect(words(host, 'recording-share')).toBe('Download')
    await host.press('recording-share')
    expect(host.saved).toHaveLength(1)
    expect(host.shared).toEqual([])
  })

  // One of catalogue 7 on takes it out of the worker by itself, an older one in a message.
  it.each([
    [6, 6_000_000],
    [7, 104_857_600],
  ])('too large to share says so before anybody tries: an iii app of catalogue %i', async (catalog, most) => {
    const { host } = await seen({ catalog, of: { size_bytes: most + 1 } })
    expect(props(host, 'recording-share').enabled).toBe(false)
    expect(words(host, 'recording-large')).toBe('Too large to share from here. Save it to Storage.')
    const small = await seen({ catalog, of: { size_bytes: most } })
    expect(props(small.host, 'recording-share').enabled).not.toBe(false)
    expect(exists(small.host, 'recording-large')).toBe(false)
  })

  describe('of more than a message holds', () => {
    const LARGE = 6_000_003
    const sent = {
      file: { fn: 'browser::recording::read', payload: { recording_id: 'r1' } },
      mime: 'video/mp4',
      filename: expect.stringMatching(/^recording-shop\.acme\.example-\d{8}-\d{6}\.mp4$/),
    }

    it.each([
      ['shared', 'share', undefined, []],
      ['downloaded, on a computer', 'saveFile', MAC, [expect.stringMatching(/^Saved to /)]],
    ])('is %s by the iii app, which reads it where the worker has it', async (_, method, env, says) => {
      const { host, fake } = await seen({ env, of: { size_bytes: LARGE } })
      fake.video = 'A'.repeat((LARGE / 3) * 4)
      await host.press('recording-share')
      expect(host.requests.filter((r) => r.method === method).map((r) => r.args)).toEqual([sent])
      expect([...host.shared, ...host.saved]).toEqual([{ ...sent, size: LARGE }])
      expect(calls(host, 'read')).toEqual([])
      expect(host.toasts.map((t) => t.text)).toEqual(says)
      expect(props(host, 'recording-share').loading ?? false).toBe(false)
    })

    const KEPT = { kept: { bucket: 'studio', key: 'a.mp4', uri: 'iii://storage/studio/a.mp4' } }
    it.each([
      ['refused by one that takes none from this screen', 'unsupported', {}, [`${OLD}, or save the video to Storage`]],
      ['refused, and in Storage already', 'unsupported', KEPT, [OLD]],
      ['stopped by the person on its way', 'cancelled', {}, []],
      ['gone from the worker', 'not_found', {}, ['There is no such recording']],
    ])('and says what there is to do where it doesn’t go out: %s', async (_, code, more, says) => {
      const { host, fake } = await seen({ of: { size_bytes: LARGE, ...more } })
      fake.hold('browser::recording::read')
      await host.press('recording-share')
      expect(props(host, 'recording-share').loading).toBe(true)
      const asked = host.requests.find((r) => r.method === 'share')
      await host.fail(asked?.reqId as number, code, 'There is no such recording')
      expect(host.toasts.map((t) => t.text)).toEqual(says)
      expect(props(host, 'recording-share').loading ?? false).toBe(false)
    })
  })

  it.each([
    ['gone', { missing: true }, 'This video is gone', false],
    ['not finished', { state: 'unfinished' }, 'There is no video yet', false],
    ['too large to play', { size_bytes: 104_857_601 }, 'Too large to play here', true],
  ])('that can’t be played says why: %s', async (_, of, says, passed) => {
    const { host } = await seen({ of })
    expect(exists(host, 'recording-video')).toBe(false)
    expect(words(host, 'recording-not')).toContain(says)
    expect(exists(host, 'recording-show')).toBe(passed)
    expect(exists(host, 'recording-delete')).toBe(true)
  })

  it('in an iii app without videos has its still, and all the rest', async () => {
    const { host } = await seen({ catalog: 5 })
    expect(exists(host, 'recording-video')).toBe(false)
    expect(props(host, 'recording-still').src).toBe('data:image/jpeg;base64,AAAA')
    expect(words(host, 'recording-not')).toBe("This iii app doesn't play videos.")
    expect(exists(host, 'recording-save')).toBe(true)
  })

  it('still being made has its time and Stop, then the video in the same place', async () => {
    const { host } = await seen({ of: running({ started_by: { kind: 'person' }, size_bytes: 500_000 }) })
    expect(props(host, 'recording').subtitle).toBe('Recording now · 780 × 1688 · MP4')
    expect(exists(host, 'recording-delete')).toBe(false)
    expect(exists(host, 'recording-until')).toBe(false)
    const deck = host.deck.length
    await host.press('recording-stop')
    expect(exists(host, 'recording-making')).toBe(false)
    expect(exists(host, 'recording-video')).toBe(true)
    expect(host.deck.length).toBe(deck)
  })

  it('that ends while there is no connection is there once there is one', async () => {
    const { host, fake } = await seen({ of: running() })
    expect(calls(host, 'get')).toHaveLength(1)
    await host.env({ online: false })
    Object.assign(fake.recordings[0], { state: 'ready', duration_ms: 12_400, size_bytes: 1_400_000 })
    expect(calls(host, 'get')).toHaveLength(1)
    await host.env({ online: true })
    expect(calls(host, 'get')).toHaveLength(2)
    expect(exists(host, 'recording-making')).toBe(false)
    expect(exists(host, 'recording-video')).toBe(true)
    // Nobody looks: it is read when somebody does.
    await host.env({ visible: false })
    await host.env({ online: false })
    await host.env({ online: true })
    expect(calls(host, 'get')).toHaveLength(2)
  })

  it('that is being deleted as the connection comes back isn’t said to be gone', async () => {
    const { host, fake } = await seen({ ui: { confirm: () => true } })
    fake.hold('browser::recording::delete')
    await host.press('recording-delete')
    const kept = fake.recordings
    fake.recordings = []
    await host.env({ online: false })
    await host.env({ online: true })
    expect(exists(host, 'recording-gone')).toBe(false)
    fake.recordings = kept
    await fake.release('browser::recording::delete')
    await host.settle()
    expect(exists(host, 'recording')).toBe(false)
  })

  it('that is there after all is shown again', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    breaksOff(fake, null)
    await host.press('recording-stop')
    expect(props(host, 'recording-gone').title).toBe("This recording wasn't saved")
    fake.recordings = [film({ recording_id: 'r1', session_id: 's1' })]
    await fake.tell('r1', 'finished')
    expect(exists(host, 'recording-gone')).toBe(false)
    expect(exists(host, 'recording-video')).toBe(true)
    fake.recordings = []
    await fake.tell('r1', 'deleted')
    expect(props(host, 'recording-gone').title).toBe('This recording is gone')
  })

  it('of which nothing is left stays so, though an older reading of it comes late', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    fake.hold('browser::recording::get')
    await fake.tell('r1', 'started')
    fake.tell = () => Promise.resolve(0)
    breaksOff(fake, null)
    await host.press('recording-stop')
    expect(exists(host, 'recording-gone')).toBe(true)
    fake.release('browser::recording::get', { recording: film({ session_id: 's1', ...running() }) })
    await host.settle()
    expect(exists(host, 'recording-gone')).toBe(true)
    expect(exists(host, 'recording-making')).toBe(false)
  })

  it('that can’t be found among those being made isn’t stopped, and the page says why', async () => {
    const { host, fake } = await seen({ of: { started_by: { kind: 'person' } } })
    Object.assign(fake.recordings[0], { state: 'recording' })
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'No disk'))
    await fake.tell('r1', 'started')
    await host.press('recording-stop')
    expect(calls(host, 'stop')).toEqual([])
    expect(host.toasts.map((t) => t.text)).toEqual(['No disk'])
    expect(exists(host, 'recording-making')).toBe(true)
    delete fake.overrides['browser::recording::list']
    await host.press('recording-stop')
    expect(calls(host, 'stop')).toHaveLength(1)
  })

  it('stopped from its page is read again, whether or not its end is heard of', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    fake.tell = () => Promise.resolve(0)
    await host.press('recording-stop')
    expect(exists(host, 'recording-making')).toBe(false)
    expect(exists(host, 'recording-video')).toBe(true)
  })

  it('Stop on its page is for no other of that tab: then the page is read again', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    // It ended, which this page couldn't read, and another began.
    fake.overrides['browser::recording::get'] = () => Promise.reject(new HostError('invocation_failed', 'Not now'))
    Object.assign(fake.recordings[0], { state: 'ready' })
    fake.recordings.unshift(film({ session_id: 's1', ...running({ recording_id: 'r2' }), duration_ms: 90_000 }))
    await fake.tell('r2', 'started')
    expect(exists(host, 'recording-making')).toBe(true)
    expect(exists(host, 'film-clock')).toBe(false)
    delete fake.overrides['browser::recording::get']
    await host.press('recording-stop')
    expect(calls(host, 'stop')).toEqual([])
    expect(host.dialogs).toEqual([])
    expect(host.toasts.filter((t) => t.kind === 'error')).toEqual([])
    expect(exists(host, 'recording-video')).toBe(true)
  })

  it('stopped from its page, and left before it is whole, brings nobody back', async () => {
    const { host, fake } = await seen({ of: running({ started_by: { kind: 'person' } }) })
    fake.hold('browser::recording::stop')
    await host.press('recording-stop')
    await host.back()
    await fake.release('browser::recording::stop')
    await host.settle()
    expect(exists(host, 'recording')).toBe(false)
    expect(host.toasts).toEqual([])
  })

  it.each([
    ['yours', { started_by: { kind: 'person' } }, "It can't be brought back."],
    [
      'an agent’s, with a copy',
      { started_by: { kind: 'agent', conversation: TALK }, kept: { bucket: 'studio', key: 'a.mp4' } },
      "It was recorded by Checkout redesign. It can't be brought back. Its copy in Storage stays.",
    ],
    ['of nobody knows whom', {}, "It was not begun on this device. It can't be brought back."],
  ])('is deleted after a question that says whose it is: %s', async (_, of, says) => {
    let yes = false
    const { host, fake } = await seen({ of, ui: { confirm: () => yes } })
    await host.press('recording-delete')
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Delete this recording?', message: says })
    expect(calls(host, 'delete')).toEqual([])
    yes = true
    const read = calls(host, 'get').length
    await host.press('recording-delete')
    expect(fake.recordings).toEqual([])
    expect(calls(host, 'get')).toHaveLength(read)
    expect(exists(host, 'recording')).toBe(false)
    expect(exists(host, 'recordings-page')).toBe(true)
  })

  it('is as it is now after a no, though it changed while that was asked', async () => {
    let meanwhile = async () => {}
    const confirm = async () => {
      await meanwhile()
      return false
    }
    const { host, fake } = await seen({ ui: { confirm } })
    meanwhile = async () => {
      fake.recordings[0].kept = { bucket: 'studio', key: 'a.mp4' }
      await fake.tell('r1', 'kept')
    }
    await host.press('recording-delete')
    await host.settle()
    expect(words(host, 'recording-save')).toBe('In Storage')
    meanwhile = async () => {
      fake.recordings = []
      await fake.tell('r1', 'deleted')
    }
    await host.press('recording-delete')
    await host.settle()
    expect(exists(host, 'recording-gone')).toBe(true)
  })

  it('that couldn’t be deleted is read again too', async () => {
    const { host, fake } = await seen({ ui: { confirm: () => true } })
    fake.overrides['browser::recording::delete'] = () => {
      fake.recordings = []
      return Promise.reject(new HostError('invocation_failed', 'It is gone already'))
    }
    await host.press('recording-delete')
    expect(host.toasts.at(-1)?.text).toBe('It is gone already')
    expect(exists(host, 'recording-gone')).toBe(true)
  })

  it('at a place of its maker’s choosing only leaves the list', async () => {
    const { host } = await seen({ of: { in_worker: false, path: '/work/lamp.mp4' }, ui: { confirm: () => true } })
    expect(words(host, 'recording-until')).toContain('stays there: /work/lamp.mp4.')
    await host.press('recording-delete')
    expect(host.dialogs.at(-1)).toMatchObject({
      title: 'Take it off the list?',
      confirm: 'Take it off',
      message: expect.stringContaining('Its file stays where it is'),
    })
  })

  it('in a state that this screen doesn’t know says so, and can be read again', async () => {
    const { host, fake } = await seen()
    await host.back()
    fake.overrides['browser::recording::get'] = () => ({ recording: { ...fake.recordings[0], state: 'melted' } })
    await host.itemPress('recordings-list', 'r1')
    expect(exists(host, 'recording-loading')).toBe(false)
    expect(props(host, 'recording-error').detail).toBe("The worker answered with something this screen doesn't know")
    delete fake.overrides['browser::recording::get']
    await host.press('recording-retry')
    expect(exists(host, 'recording-error')).toBe(false)
    expect(exists(host, 'recording-video')).toBe(true)
  })

  it('that is read twice is as the later reading says', async () => {
    const { host, fake } = await seen({ of: running() })
    const answers: ((r: unknown) => void)[] = []
    fake.overrides['browser::recording::get'] = () => new Promise((resolve) => answers.push(resolve))
    await fake.tell('r1', 'finished')
    await fake.tell('r1', 'kept')
    const at = (r: Record<string, unknown>) => ({ recording: film({ session_id: 's1', recording_id: 'r1', ...r }) })
    answers[1](at({ kept: { bucket: 'studio', key: 'a.mp4' } }))
    await host.settle()
    answers[0](at({}))
    await host.settle()
    expect(words(host, 'recording-save')).toBe('In Storage')
  })

  it('that somebody deletes meanwhile is gone; one that can’t be read is not', async () => {
    const { host, fake } = await seen()
    fake.overrides['browser::recording::get'] = () => Promise.reject(new HostError('invocation_failed', 'Not now'))
    await fake.tell('r1', 'kept')
    expect(exists(host, 'recording-gone')).toBe(false)
    expect(props(host, 'recording-error').detail).toBe('Not now')
    fake.overrides['browser::recording::list'] = () => Promise.reject(new HostError('invocation_failed', 'Nor now'))
    await host.press('recording-retry')
    expect(exists(host, 'recording-gone')).toBe(false)
    delete fake.overrides['browser::recording::list']
    delete fake.overrides['browser::recording::get']
    await host.press('recording-retry')
    expect(exists(host, 'recording-error')).toBe(false)
    fake.recordings = []
    await fake.tell('r1', 'deleted')
    expect(exists(host, 'recording-gone')).toBe(true)
    expect(exists(host, 'recording-delete')).toBe(false)
  })
})
