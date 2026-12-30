import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { directoryRowSummary, WORDS_ONLY_IDS } from './words'
import { isDirectoryFunction } from './parsers'

const ok = (details: unknown) => ({ content: [], details })

function words(id: string, input: unknown, output: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return directoryRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `directory::${id}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })
}
const page = (context: Record<string, string>) => ({ page: 'directory', context })
const running = { running: true, output: undefined }
const waiting = { pendingApproval: true, output: undefined }
const declined = { output: { error: { details: { status: 'denied', denied_by: 'user' } } } }

describe('search_functions', () => {
  const input = { capabilities: ['send an email', 'read a calendar'] }
  const none = { workers: [], guidance: '' }

  it('says what was searched for, and when nothing came back', () => {
    const some = { ...none, skills: [{ id: 'email/index' }] }
    expect(words('search_functions', { capabilities: ['send an email'] }, some)).toEqual({
      title: 'Searched functions for “send an email”',
    })
    expect(words('search_functions', input, some, running)?.title).toBe('Searching functions for “send an email” and 1 more')
    expect(words('search_functions', JSON.stringify(input), none)?.title).toBe(
      'Found no functions for “send an email” and 1 more',
    )
    expect(words('search_functions', {})).toBeNull()
  })
})

describe('skills, agents and system prompts', () => {
  it('names the thing and opens it', () => {
    expect(words('skills::get', { id: 'database' }, { id: 'database/index' })).toEqual({
      title: 'Read the skill database/index',
      link: { text: 'database/index', to: page({ collection: 'skills', key: 'database/index' }) },
    })
    expect(words('agents::update', { id: 'reviewer', content: 'x' }, { id: 'reviewer', name: 'The Reviewer' })).toEqual({
      title: 'Edited the agent The Reviewer',
      link: { text: 'The Reviewer', to: page({ collection: 'agents', key: 'reviewer' }) },
    })
    expect(words('system-prompts::create', { name: 'plain', content: 'x' })).toEqual({
      title: 'Created the system prompt plain',
    })
  })

  it('a long id is cut on the row and whole in the link', () => {
    const id = `notes/${'a'.repeat(120)}`
    const link = words('skills::get', { id })?.link
    expect(link?.text).toMatch(/…$/)
    expect(link?.to).toEqual(page({ collection: 'skills', key: id }))
  })

  it('links nothing that is not there: before the answer, after a deletion, after a no', () => {
    expect(words('agents::create', { id: 'reviewer' }, {}, running)).toEqual({ title: 'Creating the agent reviewer' })
    expect(words('agents::delete', { id: 'reviewer' }, {}, waiting)).toEqual({ title: 'Delete the agent reviewer' })
    expect(words('agents::delete', { id: 'reviewer' }, { id: 'reviewer' })).toEqual({ title: 'Deleted the agent reviewer' })
    expect(words('skills::delete', { id: 'notes' }, {}, declined)).toEqual({ title: 'Declined to delete the skill notes' })
  })

  it('a failure says why, without the advice meant for the agent', () => {
    const message =
      'handler error: D110 not_found: skill "git" does not exist. Did you mean: github/index. Next: call directory::skills::list to browse skill ids.'
    expect(words('skills::get', { id: 'git' }, {}, { output: { error: { message } } })).toEqual({
      title: 'Failed to read the skill git',
      subtitle: 'Skill "git" does not exist.',
    })
  })

  it.each([
    ['skills::list', {}, { skills: [1, 2] }, 'Listed 2 skills'],
    ['skills::list', { search: 'git' }, { skills: [1] }, 'Found 1 skill for “git”'],
    ['skills::list', { search: 'git' }, { skills: [] }, 'Found no skills for “git”'],
    ['skills::list', { type: 'how-to' }, { skills: [] }, 'Found no matching skills'],
    ['skills::list', { prefix: 'database' }, { skills: [1] }, 'Listed the skills under database'],
    ['agents::list', {}, null, 'Listed agents'],
    ['registry::workers::list', { search: 'mail' }, { workers: [1] }, 'Searched the registry for “mail”'],
    ['registry::workers::list', { search: 'mail' }, { workers: [] }, 'Found no workers in the registry for “mail”'],
    ['registry::workers::info', { name: 'email' }, {}, 'Looked up the worker email in the registry'],
    ['engine::functions::info', { function_id: 'web::fetch' }, {}, 'Looked up the function web::fetch'],
  ])('%s %j', (id, input, output, title) => {
    expect(words(id, input, output)).toEqual({ title })
  })

  it('counts the functions an agent really got', () => {
    const functions = ['coder::tree', 'web::fetch']
    const link = { text: 'reviewer', to: page({ collection: 'agents', key: 'reviewer' }) }
    expect(words('agents::functions::add', { id: 'reviewer', functions }, { added: ['web::fetch'] })).toEqual({
      title: 'Added web::fetch to reviewer',
      link,
    })
    expect(words('agents::functions::remove', { id: 'reviewer', functions }, { unchanged: true })).toEqual({
      title: 'Changed nothing on reviewer',
      subtitle: 'These functions are not in its own list',
      link,
    })
  })

  it('names where a skill comes from, without a sign-in', () => {
    const input = { repo: 'https://me:secret@github.com/acme/skills.git?token=x', skill: 'review' }
    expect(words('skills::download_from_repo', input, {}, waiting)).toEqual({
      title: 'Download the skill review from github.com/acme/skills',
    })
    const message = "handler error: could not read 'https://me:secret@github.com/acme/skills.git?token=x'"
    expect(words('skills::download_from_repo', input, {}, { output: { error: { message } } })?.subtitle).toBe(
      "Could not read 'https://github.com/acme/skills.git'",
    )
    const nothing = { skills_written: [], system_prompts_written: [], agents_written: [], agents_skipped: [{ id: 'a' }] }
    const long = { skill: 'review', repo: `https://${'A'.repeat(93)}@github.com/acme/skills` }
    expect(words('skills::download_from_repo', long, {}, waiting)?.title).toBe(
      'Download the skill review from github.com/acme/skills',
    )
    expect(words('skills::download', { worker: 'shell' }, {}, waiting)?.title).toBe(
      'Download the skills, agents and system prompts of shell',
    )
    const agent = { skills_written: [], system_prompts_written: [], agents_written: ['admin'] }
    expect(words('skills::download', { worker: 'shell' }, agent)?.title).toBe('Downloaded the agents of shell')
    expect(words('skills::download', { worker: 'kanban' }, nothing)).toEqual({
      title: 'Found nothing to download in the skills of kanban',
      subtitle: 'Left 1 agent unchanged',
    })
  })
})

describe('kits', () => {
  const kit = 'acme/team'
  const opens = { text: kit, to: page({ collection: 'kits', kit }) }
  const plan = { status: 'planned', kit, plan: { plan_id: 'kp_1', kind: 'remove', blocking: [] } }
  const review = { text: kit, to: page({ collection: 'kits', plan_id: 'kp_1' }) }

  it('a plan is not yet the thing it plans', () => {
    expect(words('kits::remove', { kit }, {}, waiting)).toEqual({ title: 'Plan the removal of acme/team' })
    expect(words('kits::remove', { kit }, plan)).toEqual({ title: 'Planned the removal of acme/team', link: review })
    expect(words('download-kit', { kit, apply: true }, {}, waiting)).toEqual({ title: 'Install the kit acme/team' })
    expect(
      words('download-kit', { kit, apply: true }, { ...plan, plan: { ...plan.plan, kind: 'install' } }),
    ).toEqual({
      title: 'Planned the install of acme/team',
      subtitle: 'Not installed yet: the plan needs a review',
      link: review,
    })
    // The answer is not loaded, so nobody knows whether it was installed.
    expect(words('download-kit', { kit, apply: true }, null)).toEqual({ title: 'Install the kit acme/team' })
  })

  it('says what applying a plan did', () => {
    const input = { plan_id: 'kp_1', remove_workers: ['email'] }
    expect(words('kits::apply', input, {}, waiting)?.title).toBe('Apply a kit plan, removing 1 worker')
    const applied = (report: unknown) => words('kits::apply', input, { status: 'applied', kit, report })
    expect(applied({ kind: 'update', to: '1.3.0', warnings: [{}] })).toEqual({
      title: 'Updated the kit acme/team to 1.3.0',
      subtitle: 'With 1 warning',
      link: opens,
    })
    expect(applied({ kind: 'remove' })).toEqual({ title: 'Removed the kit acme/team' })
    expect(words('kits::apply', input, { ...plan, status: 'replanned' })).toEqual({
      title: 'Failed to apply the plan for acme/team',
      subtitle: 'The project changed since the plan. There is a new one to review.',
      failed: true,
    })
  })

  it('finds updates only where the answer has them', () => {
    const kits = [{ kit, available: '1.3.0' }, { kit: 'acme/other', available: null, ignored: '2.0.0' }]
    const check = (input: unknown) => words('kits::check-updates', input, { kits, available: 1 })
    expect(check({})).toEqual({ title: 'Found updates for 1 kit' })
    expect(check({ kit })).toEqual({ title: 'Found an update for acme/team', subtitle: 'Version 1.3.0', link: opens })
    expect(check({ kit: 'acme/other' })).toMatchObject({
      title: 'Found no update for acme/other',
      subtitle: 'Version 2.0.0 is skipped',
    })
    expect(check({ kit: 'acme/gone' })?.title).toBe('Checked acme/gone for updates')
  })

  it('a plan that was not there was not discarded', () => {
    expect(words('kits::discard', { plan_id: 'kp_1' }, { discarded: false })).toEqual({
      title: 'Found no kit plan to discard',
    })
  })
})

it('leaves the views and the unknown alone', () => {
  expect([...WORDS_ONLY_IDS].filter(isDirectoryFunction)).toEqual([])
  expect(words('on-config-change', {})).toBeNull()
  for (const input of [undefined, null, 'half {', []]) expect(words('skills::get', input)).toBeNull()
})

it('says why the engine refused a call without what wraps it', () => {
  const message =
    'directory::skills::get: remote error (invocation_failed): handler error: D110 not_found: skill "pears" does not exist. Next: call directory::skills::list'
  expect(words('skills::get', { id: 'pears' }, {}, { output: { error: { message } } })).toEqual({
    title: 'Failed to read the skill pears',
    subtitle: 'Skill "pears" does not exist.',
  })
})
