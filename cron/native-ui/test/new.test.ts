/** A schedule as a sentence (C5), new and saved. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { at } from './data'
import { app, type Cron, called, cron, read } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(params: object = {}, world: Cron = cron(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  await host.mount('new', params as never)
  await host.tick(250)
}
/** The worker is asked once the last change rested. */
const rest = () => host.tick(250)
const visible = (tag: string) => host.findAll(tag).length > 0 && host.find(tag).props?.visible !== false
const sentence = () =>
  (host.prop('sentence', 'parts') as (string | { text: string })[])
    .map((p) => (typeof p === 'string' ? p : p.text))
    .join(' ')
const asked = () => called(host, 'cron::schedules::preview').at(-1)
const created = () => called(host, 'cron::schedules::create')

describe('the typed line', () => {
  it('fills the gaps, and what is left says what to do', async () => {
    await page()
    await host.type('line', 'mon and wed at 18:30, summarise open PRs')
    await rest()
    expect(sentence()).toBe('Every Mon and Wed at 18:30 in São Paulo')
    expect(asked()).toMatchObject({ expression: '0 30 18 * * Mon,Wed', timezone: 'America/Sao_Paulo', count: 5 })
    expect(host.prop('prompt', 'value')).toBe('Summarise open PRs')
    expect(host.prop('save', 'enabled')).toBe(true)
    await host.press('save')
    expect(created()).toEqual([
      {
        id: expect.stringMatching(/^[0-9a-f]{32}$/),
        created_by: 'iii app',
        name: 'Summarise open PRs',
        expression: '0 30 18 * * Mon,Wed',
        timezone: 'America/Sao_Paulo',
        target: { agent: { prompt: 'Summarise open PRs', profile: 'ops' } },
      },
    ])
  })

  it('a wait is from now, whatever time zone the form was on', async () => {
    await page({ line: 'weekdays at 9 in UTC' })
    expect(asked()).toMatchObject({ timezone: 'UTC' })
    await host.type('line', 'in 30 minutes, check the deploy')
    await rest()
    expect(asked()).toMatchObject({ expression: '0 57 14 18 12 * 2026', timezone: 'America/Sao_Paulo' })
  })

  it('a function’s id calls it instead', async () => {
    await page({ line: 'every 15 minutes, billing::run' })
    expect(host.prop('does', 'selected')).toBe(1)
    expect(host.prop('function', 'value')).toBe('billing::run')
    expect(asked()).toMatchObject({ expression: '0 */15 * * * *' })
  })

  it('what it does not understand it says, and leaves the gaps as they were', async () => {
    await page()
    await host.type('line', 'fridays at 17:00')
    const before = sentence()
    await host.type('line', 'when the moon is full')
    await rest()
    expect(sentence()).toBe(before)
    expect(String(host.prop('line', 'hint'))).not.toBe('')
    expect(asked()).toMatchObject({ expression: '0 0 17 * * Fri' })
  })
})

describe('the gaps', () => {
  it('a tap opens one: days, times, an interval, a date, a timezone', async () => {
    await page()
    expect(visible('weekdays')).toBe(true)
    await host.press('day:5')
    await host.select('sentence', 'time')
    await host.press('add-time')
    await host.pick('time-picker', '18:00')
    await rest()
    expect(asked()).toMatchObject({ expression: '0 0 9,18 * * Mon-Sat' })
    await host.press('drop-time')
    await host.select('sentence', 'zone')
    await host.press('zone:UTC')
    await rest()
    expect(asked()).toMatchObject({ expression: '0 0 9 * * Mon-Sat', timezone: 'UTC' })
    expect(read(host, 'on-my-clock')).toEqual(['Shown in São Paulo time.'])
    await host.press('kind:every')
    await rest()
    expect(asked()?.expression).toMatch(/^0 /)
    await host.press('kind:once')
    await rest()
    expect(asked()?.expression).toMatch(/ 2026$/)
  })

  it('an hour of the week opens with its day and time', async () => {
    await page({ days: [0], time: '05:00' })
    expect(asked()).toMatchObject({ expression: '0 0 5 * * Mon' })
  })

  it('a wheel that turns asks once, when it rests', async () => {
    await page()
    const before = called(host, 'cron::schedules::preview').length
    await host.select('sentence', 'time')
    for (const time of ['10:00', '10:05', '10:10']) await host.pick('time-picker', time)
    await rest()
    expect(called(host, 'cron::schedules::preview')).toHaveLength(before + 1)
  })
})

describe('before it is saved', () => {
  it('says what is missing, one thing at a time', async () => {
    await page()
    expect(read(host, 'missing')).toEqual(['Say what the agent should do'])
    await host.select('does', 1)
    expect(read(host, 'missing')).toEqual(['Give the function’s id, like billing::run'])
    await host.type('function', 'billing::run')
    await host.type('input', '{ "full": ')
    expect(read(host, 'missing')).toEqual(['The input is not JSON'])
    await host.type('input', '{ "full": true }')
    expect(host.prop('save', 'enabled')).toBe(true)
    await host.select('missed', 1)
    await host.select('overlap', 1)
    await host.press('save')
    expect(created()[0]).toMatchObject({
      name: 'billing::run',
      target: { function_id: 'billing::run', input: { full: true } },
      missed: 'run_once',
      overlap: 'queue',
    })
  })

  it('what starts with it, and five minutes later only when nothing does then', async () => {
    const clash = [{ id: 'backup', origin: 'saved', name: 'Back up Postgres', at: at(3, 9) }]
    const world = cron({ clashes: (e) => (e.startsWith('0 0 9') ? clash : []) })
    await page({ line: 'weekdays at 9, summarise open PRs' }, world)
    expect(read(host, 'clashes')).toEqual([
      'Starts together with Back up Postgres. Five minutes later nothing else starts.',
    ])
    await host.press('five-later')
    await rest()
    expect(asked()).toMatchObject({ expression: '0 5 9 * * Mon-Fri' })
    expect(visible('no-clash')).toBe(true)
    world.clashes = () => clash
    await host.select('sentence', 'time')
    await host.pick('time-picker', '09:00')
    await rest()
    expect(read(host, 'clashes')).toEqual(['Starts together with Back up Postgres.'])
    expect(visible('five-later')).toBe(false)
  })

  it('the expression beside its next runs is in the code face; Create is as wide as the page', async () => {
    await page({ line: 'weekdays at 9, summarise open PRs' })
    const aside = host.find('next-runs-aside')
    expect(aside.props?.role).toBe('codeSmall')
    expect(read(host, 'next-runs-aside')).toEqual(['0 0 9 * * Mon-Fri · America/Sao_Paulo'])
    // The heading stays whole; the expression gives way.
    expect(aside.props?.weight).toBe(1)
    expect(host.find('next-runs-title').props?.weight ?? 0).toBe(0)
    // A Button keeps its own width in a stretching Column: the save one asks to go edge to edge, as the board draws it.
    expect(host.prop('save', 'alignSelf')).toBe('stretch')
  })

  it('in a compact window, as many next runs as fit the width, side by side', async () => {
    const cards = () =>
      host.findAll({ type: 'Card' }).filter((n) => String(n.props?.testTag ?? '').startsWith('next-day'))
    const line = { line: 'weekdays at 9, summarise open PRs' }
    // The desktop's narrowest page: four, sharing the row.
    await page(line, cron(), { env: { width: 306 } })
    expect(cards()).toHaveLength(4)
    expect(cards().every((n) => n.props?.weight === 1)).toBe(true)
    expect(host.prop('next-days', 'wrap') ?? false).toBe(false)
    host.dispose()
    await page(line, cron(), { env: { width: 412 } })
    expect(cards()).toHaveLength(5)
    host.dispose()
    // A host that doesn't say its width: their own width, and a second line when they don't fit.
    await page(line, cron(), { env: { width: 0 } })
    expect(host.prop('next-days', 'wrap')).toBe(true)
    expect(cards()).toHaveLength(5)
    expect(cards().every((n) => !n.props?.weight)).toBe(true)
  })

  it('after a sentence the card of what it set stays open: the days can still go back to weekdays', async () => {
    await page({ line: 'every day at 7:30, back up the invoices' })
    expect(read(host, 'next-runs-aside')).toEqual(['0 30 7 * * * · America/Sao_Paulo'])
    expect(host.findAll('editor')).toHaveLength(1)
    expect(host.prop('every-day', 'selected')).toBe(true)
    await host.press('weekdays')
    expect(read(host, 'next-runs-aside')).toEqual(['0 30 7 * * Mon-Fri · America/Sao_Paulo'])
    // Every so often opens its own.
    await host.type('line', 'every 15 minutes')
    expect(host.findAll('editor')).toHaveLength(1)
    expect(host.prop('every:900000', 'selected')).toBe(true)
  })

  it('one that starts with it past the next runs shown says when', async () => {
    const clash = [{ id: 'certs', origin: 'saved', name: 'Check the certificates', at: at(14, 9) }]
    const world = cron({ clashes: (e) => (e.startsWith('0 0 9') ? clash : []) })
    await page({ line: 'every day at 9, billing::run' }, world)
    expect(read(host, 'clashes')).toEqual([
      'Starts together with certs::check, first on 1 Jan 2027 at 09:00. Five minutes later nothing else starts.',
    ])
  })

  it('the worker’s refusal is under the sentence, and nothing can be saved', async () => {
    const refusal = new HostError('INVALID_CRON_EXPRESSION', 'bad day')
    await page({ line: 'weekdays at 9, summarise open PRs' }, cron({ broken: { 'cron::schedules::preview': refusal } }))
    expect(visible('refused')).toBe(true)
    expect(host.prop('save', 'enabled')).toBe(false)
  })

  it('without a store it says why, and a store in memory is said before and after', async () => {
    await page({ line: 'weekdays at 9, tell me' }, cron({ store: 'none' }))
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(read(host, 'missing')[0]).toContain('state worker')
    host.dispose()
    await page({ line: 'weekdays at 9, tell me' }, cron({ durable: false }))
    expect(visible('volatile')).toBe(true)
    await host.press('save')
    expect(host.toasts.at(-1)?.text).toContain('in memory only')
  })

  it('a save that fails keeps what was written', async () => {
    const broken = { 'cron::schedules::create': new HostError('STORE_UNAVAILABLE', 'the state worker did not answer') }
    await page({ line: 'weekdays at 9, summarise open PRs' }, cron({ broken }))
    await host.press('save')
    expect(host.toasts.at(-1)?.text).toMatch(/^Couldn’t save it: /)
    expect(host.deck.map((c) => c.name)).toEqual(['new'])
    expect(host.prop('prompt', 'value')).toBe('Summarise open PRs')
    expect(host.prop('save', 'enabled')).toBe(true)
  })
})

describe('changing a saved one', () => {
  const saved = () => called(host, 'cron::schedules::update')

  it('sends only what changed, with the revision it read', async () => {
    await page({ id: 'cleanup' })
    expect(host.find('new').props).toMatchObject({ title: 'Edit schedule', subtitle: 'Nightly cleanup' })
    expect(visible('line')).toBe(false)
    expect(host.prop('input', 'value')).toBe('{\n  "full": true\n}')
    await host.type('name', 'Clean up')
    await host.press('save')
    expect(saved()).toEqual([{ id: 'cleanup', revision: 3, name: 'Clean up' }])
  })

  it('another time, and its target is not sent: an agent’s check stays', async () => {
    await page({ id: 'cleanup' })
    await host.select('sentence', 'time')
    await host.pick('time-picker', '04:20')
    await rest()
    await host.press('save')
    expect(saved()).toEqual([{ id: 'cleanup', revision: 3, expression: '0 20 4 * * *', timezone: 'America/Sao_Paulo' }])
  })

  it('changed by someone else meanwhile: it says so', async () => {
    const world = cron()
    await page({ id: 'cleanup' }, world)
    world.over.cleanup = { revision: 9 }
    await host.type('name', 'Clean up')
    await host.press('save')
    expect(host.toasts.at(-1)?.kind).toBe('error')
    expect(host.deck.map((c) => c.name)).toEqual(['new'])
  })

  it('one that a worker sets cannot be opened', async () => {
    await page({ id: 'certs' })
    expect(read(host, 'edit-error')).toEqual(['Only a schedule saved here can be changed from here.'])
  })
})

describe('a schedule begun and left', () => {
  const draft = () => host.storage.get('draft') as { id: string; prompt: string; line: string } | undefined

  it('is kept as it is typed, offered when New schedule opens again, and dropped once saved', async () => {
    host = await app(cron())
    const first = await host.mount('new', {} as never)
    await rest()
    expect(host.findAll('draft')).toHaveLength(0)
    await host.type('line', 'every day at 7:30, back up the invoices')
    await rest()
    expect(draft()).toMatchObject({ line: 'every day at 7:30, back up the invoices', prompt: 'Back up the invoices' })
    const id = draft()?.id
    // The host closes the page without asking: the draft stays.
    await host.unmount(first)
    await host.mount('new', {} as never)
    await rest()
    expect(read(host, 'draft')).toEqual([
      'Continue the schedule you began?',
      'Back up the invoices',
      'Continue',
      'Start over',
    ])
    await host.press('draft-continue')
    await rest()
    expect(host.findAll('draft')).toHaveLength(0)
    expect(read(host, 'next-runs-aside')).toEqual(['0 30 7 * * * · America/Sao_Paulo'])
    expect(host.prop('prompt', 'value')).toBe('Back up the invoices')
    await host.press('save')
    await rest()
    // Under the draft's id: a save whose answer was lost, made again from the draft, makes no second schedule.
    expect(created().at(-1)).toMatchObject({ id, expression: '0 30 7 * * *' })
    expect(host.storage.has('draft')).toBe(false)
  })

  it('start over drops it, and what is typed next is the new draft', async () => {
    host = await app(cron())
    const first = await host.mount('new', {} as never)
    await rest()
    await host.type('line', 'weekdays at 9, tell me')
    await rest()
    await host.unmount(first)
    await host.mount('new', {} as never)
    await rest()
    await host.press('draft-drop')
    await rest()
    expect(host.findAll('draft')).toHaveLength(0)
    expect(host.storage.has('draft')).toBe(false)
    expect(host.prop('line', 'value') ?? '').toBe('')
    await host.type('prompt', 'Water the plants')
    await rest()
    expect(draft()).toMatchObject({ prompt: 'Water the plants', line: '' })
  })

  it('is not offered when a schedule is edited, nor kept from it', async () => {
    host = await app(cron(), {
      storage: { draft: { id: 'a'.repeat(32), line: 'x', form: { kind: 'every', every: 60000 }, timezone: 'UTC' } },
    } as never)
    await host.mount('new', { id: 'backup' } as never)
    await rest()
    expect(host.findAll('draft')).toHaveLength(0)
    await host.type('name', 'Back up the database')
    await rest()
    expect(draft()?.line).toBe('x')
  })
})
