import { describe, expect, it } from 'vitest'
import { cloudKnows, readyReply, sinceText, upWord } from './cloud-answer'
import { cloudView } from './cloud-line'
import type { CloudEnvironment, MessageContext, MessageLive, ProjectCloud } from './types'

const now = new Date(2026, 11, 22, 12, 0).getTime()
const at = new Date(2026, 11, 22, 9, 0).toISOString()

function env(over: Partial<CloudEnvironment> = {}): CloudEnvironment {
  return { id: 'e1', name: 'production', branch: 'main', url: 'https://shop.example/', status: 'active', health: 'healthy', needs: [], live: { number: 41, at }, latest: null, not_live: { count: 0, on_github: 0 }, ...over }
}
const project = (over: Partial<CloudEnvironment> | null = {}, name = 'shop') => ({ id: name, name, team_slug: 'team', slug: name, how: 'repository', environment: over && env(over) })
const cloud = (projects: ReturnType<typeof project>[], over: Partial<ProjectCloud> = {}): ProjectCloud => ({ account: 'connected', read_at: at, projects, ...over })
const view = (c: ProjectCloud) => cloudView({ cloud: c }, false)
const context = (over: Partial<MessageContext> = {}): MessageContext => ({ cloud: [{ project: 'shop', environment: 'production', live: { deployment: 41, at, changes: ['Fix login', 'Older one'] } }], ...over })
const change = { sha: 'a'.repeat(40), title: 'Add free shipping note' }
const ask = (over: Partial<MessageLive> = {}): MessageLive => ({ about: 'the free shipping note', answer: 'live', commit: change, project: 'shop', environment: 'production', deployment: 41, at, url: 'https://shop.example/', stage: null, read_at: new Date(2026, 11, 22, 11, 58).toISOString(), ...over })
const answer = (over: Partial<CloudEnvironment> | null, live?: MessageLive) => cloudKnows(view(cloud([project(over)])), { live }, now)?.answers[0]

describe('what iii cloud knows', () => {
  it("has no card when the message doesn't ask whether something is live", () => {
    // Everything of the project is live, and three commits aren't: neither says a thing of this message.
    expect(answer({})).toBeUndefined()
    expect(answer({ not_live: { count: 3, on_github: 0 } })).toBeUndefined()
    expect(cloudKnows(view(cloud([project()])), { live: null }, now)).toBeNull()
  })
  it('never says yes nor not yet when nobody can tell which change it is', () => {
    const unknown = ask({ answer: 'unknown', commit: null, project: null, environment: null, deployment: null, at: null, url: null })
    for (const e of [{}, { not_live: { count: 3, on_github: 0 } }, { not_live: null }, { latest: { number: 42, status: 'in_progress', stage: 'build' } }])
      expect(answer(e, unknown)).toMatchObject({ shape: 'unsure', title: "Can't tell which change", change: null, fact: 'Live now: #41, since 09:00', steps: [], visit: null })
    expect(answer({ live: null }, unknown)).toMatchObject({ serving: false, fact: 'Live now: nothing' })
    // A word this Console doesn't know, and a project the message's one isn't linked to.
    expect(answer({}, ask({ answer: 'rolled_back' }))).toMatchObject({ shape: 'unsure' })
    expect(answer({}, ask({ project: 'docs' }))).toMatchObject({ shape: 'unsure' })
  })
  it('says what production runs when nobody can tell the change, and never that it is that one (D-347)', () => {
    const runs = { project: 'shop', environment: 'production', deployment: 41, not_live: ['Add coupons'], count: 1 }
    const says = (over: object | null, e: Partial<CloudEnvironment> = {}, more: Partial<MessageLive> = {}) =>
      cloudKnows(view(cloud([project(e)])), { live: ask({ answer: 'unknown', commit: null, now: over && { ...runs, ...over }, ...more }) }, now, 'Bob')?.answers[0]
    expect(says({})).toMatchObject({ shape: 'unsure', sign: '?', change: null, title: 'Which change does Bob mean?', fact: "Production runs #41 · Add coupons isn't live yet" })
    expect(says({ not_live: ['a', 'b', 'c'], count: 5 })?.fact).toBe("Production runs #41 · 5 changes aren't live yet")
    for (const none of [{ not_live: [], count: 0 }, { not_live: undefined, count: undefined }]) expect(says(none)?.fact).toBe('Production runs #41')
    // An older machine, one that read before another went live, and a change that it found.
    for (const said of [says(null), says({}, { live: { number: 42, at } }), says({}, {}, { commit: change })]) expect(said?.title).toBe("Can't tell which change")
    expect(cloudKnows(view(cloud([project()])), { live: ask({ answer: 'unknown', commit: null, now: runs }) }, now)?.answers[0].title).toBe('Which change is it?')
  })
  it('the change is live, whatever else waits: which one, in what, and where', () => {
    for (const e of [{}, { not_live: { count: 3, on_github: 1 } }])
      expect(answer(e, ask())).toMatchObject({ shape: 'live', tone: 'ok', title: 'Live now', change: 'Add free shipping note', fact: 'In #41, since 09:00', visit: 'https://shop.example/' })
  })
  it('the change is on its way: the step, and what is building', () => {
    const moving = ask({ answer: 'moving', deployment: 42, at: null, url: null, stage: 'build' })
    const a = answer({ latest: { number: 42, status: 'in_progress', stage: 'build' } }, moving)
    expect(a).toMatchObject({ shape: 'way', title: 'On its way', change: 'Add free shipping note', fact: '#42 at Build', serving: true, visit: null })
    expect(a?.steps).toEqual(['ok', 'run', 'none', 'none', 'none', 'none'])
    expect(answer({ latest: { number: 42, status: 'queued', stage: null } }, { ...moving, stage: null })).toMatchObject({ fact: '#42 queued', steps: [] })
  })
  it("the change isn't live, though everything else is", () => {
    const not = ask({ answer: 'not_live', deployment: null, at: null, url: null })
    expect(answer({}, not)).toMatchObject({ shape: 'here', title: 'Not live yet', change: 'Add free shipping note', fact: 'Live now: #41, since 09:00', visit: null })
    expect(answer({ live: null }, not)).toMatchObject({ serving: false, fact: 'Nothing is live yet' })
  })
  it('waits for the next reading when something went live after the change was checked', () => {
    const later = { live: { number: 42, at: new Date(2026, 11, 22, 11, 59).toISOString() } }
    for (const a of ['live', 'moving', 'not_live']) expect(answer(later, ask({ answer: a }))).toMatchObject({ shape: 'unsure' })
  })
  it('names the trouble of what is up, and from when the answer is once iii cloud stopped answering', () => {
    expect(answer({ needs: [{ kind: 'crash_loop', count: 1 }] }, ask())).toMatchObject({ sign: '!', title: 'A worker is in a crash loop', fact: 'It is in #41, since 09:00' })
    const old = cloudKnows(view(cloud([project()], { account: 'unreachable' })), { live: ask() }, now)
    expect(old?.asOf).toBe(Date.parse(at))
  })
  it('answers for the project of the change when it is linked to several', () => {
    const two = view(cloud([project(), project({ live: { number: 7, at } }, 'docs')]))
    expect(cloudKnows(two, { live: ask({ project: 'docs', deployment: 7 }) }, now)?.answers.map((a) => [a.name, a.fact])).toEqual([['docs', 'In #7, since 09:00']])
    expect(cloudKnows(two, { live: ask({ answer: 'unknown' }) }, now)?.answers.map((a) => a.name)).toEqual(['shop', 'docs'])
  })
  it('says nothing where nothing is known', () => {
    expect(cloudKnows(cloudView({ cloud: undefined }, false), { live: ask() }, now)).toBeNull()
    expect(cloudKnows(cloudView({ cloud: null, cloud_why: 'no_github' }, false), { live: ask() }, now)).toBeNull()
    expect(cloudKnows(view(cloud([project(null)])), { live: ask() }, now)).toBeNull()
  })
  it('only opens an address of the web', () => {
    expect(answer({}, ask({ url: 'javascript:alert(1)' }))).toMatchObject({ visit: null })
  })
  it('tells the time as a person would', () => {
    expect(sinceText(new Date(2026, 11, 21, 23, 50).getTime(), now)).toBe('yesterday at 23:50')
    expect(sinceText(new Date(2026, 11, 2, 8, 5).getTime(), now)).toBe('Dec 2 at 08:05')
  })
})

describe('the sentence ready to use', () => {
  const reply = 'Sim, já está no ar: shop.example'
  const ready = (over: Partial<CloudEnvironment>, live: MessageLive | null = ask(), c: Partial<ProjectCloud> = {}) => readyReply({ reply, live }, cloudKnows(view(cloud([project(over)], c)), { live }, now))
  it("is the machine's, in the language of the message, whatever the answer is", () => {
    const moving = ask({ answer: 'moving', deployment: 42, at: null, url: null, stage: 'build' })
    for (const live of [ask(), moving, ask({ answer: 'not_live', deployment: null, at: null, url: null }), null]) expect(ready({}, live)).toBe(reply)
    expect(readyReply({ reply: '' }, null)).toBeNull()
    expect(readyReply(null, null)).toBeNull()
  })
  it('is nowhere when what is up is in trouble, the answer is old, or nobody can tell', () => {
    expect(ready({ needs: [{ kind: 'crash_loop', count: 1 }] })).toBeNull()
    expect(ready({}, ask(), { account: 'unreachable' })).toBeNull()
    expect(ready({ live: { number: 42, at: new Date(2026, 11, 22, 11, 59).toISOString() } })).toBeNull()
    expect(ready({}, ask({ answer: 'unknown' }))).toBeNull()
    expect(readyReply({ reply, live: ask() }, null)).toBeNull()
  })
})

describe('whether a change is live', () => {
  const one = view(cloud([project()]))
  it('names the deployment, and the project when there are several', () => {
    expect(upWord({ project: 'shop', deployment: 40 }, one, context())).toBe('Live in #40')
    expect(upWord({ project: 'shop', deployment: 40 }, view(cloud([project(), project({}, 'docs')])), context())).toBe('Live in shop #40')
  })
  it('says nothing when nobody knows, or when it was rolled back since', () => {
    expect(upWord(undefined, one, context())).toBeNull()
    expect(upWord({ project: 'shop', deployment: 41 }, view(cloud([project({ live: { number: 39, at } })])), context())).toBeNull()
    expect(upWord({ project: 'shop', deployment: 41 }, null, context())).toBeNull()
  })
  it('says "Not live yet" only while the same deployment still serves', () => {
    expect(upWord(false, one, context())).toBe('Not live yet')
    expect(upWord(false, view(cloud([project({ live: { number: 42, at } })])), context())).toBeNull()
    expect(upWord(false, one, { cloud: [] })).toBeNull()
  })
})
