import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  assignProject,
  type ChatProject,
  createProject,
  describeProjectError,
  getChatSettings,
  listProjects,
  NO_PROJECT,
  parseProjectAccount,
  parseProjectError,
  projectOf,
  setChatSettings,
  tildePath,
  updateProject,
} from './projects'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

function project(id: string, folders: string[]): ChatProject {
  return {
    id,
    name: id,
    color: 'blue',
    folders,
    created_at_ms: 0,
    updated_at_ms: 0,
  }
}

describe('projectOf (the spec §1.2.2 table)', () => {
  const web = project('web', ['/home/u/work/acme/web'])
  const acme = project('acme', ['/home/u/work/acme'])
  const api = project('api', ['/home/u/work/acme/api', '/srv/api/'])
  const all = [acme, web, api]

  it.each([
    ['equal path', '/home/u/work/acme/web', 'web'],
    ['equal path with a trailing slash', '/home/u/work/acme/web/', 'web'],
    ['prefix followed by /', '/home/u/work/acme/web/src/app', 'web'],
    ['prefix without / is not inside', '/home/u/work/acme/webapp', 'acme'],
    [
      'nested folders: the longest prefix wins',
      '/home/u/work/acme/api/x',
      'api',
    ],
    ['the outer project keeps the rest', '/home/u/work/acme/infra', 'acme'],
    ['a stored trailing slash still matches', '/srv/api/v2', 'api'],
    ['no match', '/home/u/scratch', null],
    ['no match on a sibling prefix', '/home/u/work/acm', null],
  ])('%s', (_, path, expected) => {
    expect(projectOf(path, all)?.id ?? null).toBe(expected)
  })

  it('answers null for an empty path or no projects', () => {
    expect(projectOf(null, all)).toBeNull()
    expect(projectOf('', all)).toBeNull()
    expect(projectOf('/home/u/work/acme', [])).toBeNull()
  })
})

describe('tildePath', () => {
  it('shows the home folder as ~', () => {
    expect(tildePath('/home/u/work/acme/api')).toBe('~/work/acme/api')
    expect(tildePath('/Users/me')).toBe('~')
    expect(tildePath('/srv/data')).toBe('/srv/data')
  })
})

describe('project calls', () => {
  const call = vi.fn()
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('lists with version 2 and parses defensively', async () => {
    call.mockResolvedValue({
      revision: 7,
      projects: [
        {
          id: 'prj_1',
          name: 'acme-web',
          color: 'teal',
          folders: ['/a', 3],
          account: { mode: 'global' },
          skip_permissions: { mode: 'on' },
        },
        { name: 'no id' },
      ],
    })
    const list = await listProjects()
    expect(call).toHaveBeenCalledWith('harness::projects::list', {
      version: 2,
    })
    expect(list.revision).toBe(7)
    expect(list.projects).toHaveLength(1)
    expect(list.projects[0]).toMatchObject({
      id: 'prj_1',
      color: 'teal',
      folders: ['/a'],
      account: { mode: 'global' },
      skip_permissions: { mode: 'on' },
    })
  })

  it('reads what the harness can switch; an older one says nothing', async () => {
    const tools = { skills: { review: false } }
    call.mockResolvedValue({
      projects: [{ id: 'prj_1', tools }],
      tool_switches: ['skills', 'servers', 'later'],
    })
    const list = await listProjects()
    expect(list.toolSwitches).toEqual(['skills', 'servers'])
    expect(list.projects[0].tools).toEqual(tools)
    call.mockResolvedValue({ projects: [] })
    expect((await listProjects()).toolSwitches).toEqual([])
  })

  it('creates with bring_existing and returns the moved count', async () => {
    call.mockResolvedValue({
      project: { id: 'prj_2', name: 'x', color: 'rose', folders: ['/x'] },
      moved: 4,
    })
    const res = await createProject({
      name: 'x',
      color: 'rose',
      folders: ['/x'],
      bring_existing: true,
    })
    expect(call).toHaveBeenCalledWith('harness::projects::create', {
      name: 'x',
      color: 'rose',
      folders: ['/x'],
      bring_existing: true,
    })
    expect(res.moved).toBe(4)
  })

  it('updates as a patch: account and autocompact only when given', async () => {
    call.mockResolvedValue({
      project: { id: 'prj_2', name: 'y', color: 'rose', folders: ['/x'] },
      moved: 0,
    })
    await updateProject({ id: 'prj_2', name: 'y' })
    expect(call).toHaveBeenCalledWith('harness::projects::update', {
      id: 'prj_2',
      name: 'y',
    })
    await updateProject({
      id: 'prj_2',
      account: { mode: 'pinned', account_id: 'personal' },
    })
    expect(call).toHaveBeenLastCalledWith('harness::projects::update', {
      id: 'prj_2',
      account: { mode: 'pinned', account_id: 'personal' },
    })
    // Phase 3 (§3.3.2, D167): the section's value goes with the patch.
    await updateProject({
      id: 'prj_2',
      autocompact: { mode: 'tokens', tokens: 160_000 },
    })
    expect(call).toHaveBeenLastCalledWith('harness::projects::update', {
      id: 'prj_2',
      autocompact: { mode: 'tokens', tokens: 160_000 },
    })
    await updateProject({ id: 'prj_2', autocompact: { mode: 'inherit' } })
    expect(call).toHaveBeenLastCalledWith('harness::projects::update', {
      id: 'prj_2',
      autocompact: { mode: 'inherit' },
    })
    // claude-code-skip-permissions §2: the project's override.
    await updateProject({ id: 'prj_2', skip_permissions: { mode: 'off' } })
    expect(call).toHaveBeenLastCalledWith('harness::projects::update', {
      id: 'prj_2',
      skip_permissions: { mode: 'off' },
    })
    // Only the names that change; null takes one away.
    const tools = { skills: { review: false }, servers: { linear: null } }
    await updateProject({ id: 'prj_2', tools })
    expect(call).toHaveBeenLastCalledWith('harness::projects::update', {
      id: 'prj_2',
      tools,
    })
  })

  it('creates with a skip_permissions value', async () => {
    call.mockResolvedValue({
      project: {
        id: 'prj_4',
        name: 'acme-web',
        color: 'blue',
        folders: ['/home/dev/acme-web'],
        skip_permissions: { mode: 'on' },
      },
      moved: 0,
    })
    const res = await createProject({
      name: 'acme-web',
      color: 'blue',
      folders: ['/home/dev/acme-web'],
      skip_permissions: { mode: 'on' },
    })
    expect(call).toHaveBeenCalledWith('harness::projects::create', {
      name: 'acme-web',
      color: 'blue',
      folders: ['/home/dev/acme-web'],
      skip_permissions: { mode: 'on' },
    })
    expect(res.project.skip_permissions).toEqual({ mode: 'on' })
  })

  it('creates with an auto-compact value', async () => {
    call.mockResolvedValue({
      project: { id: 'prj_3', name: 'z', color: 'blue', folders: ['/z'] },
      moved: 0,
    })
    await createProject({
      name: 'z',
      color: 'blue',
      folders: ['/z'],
      autocompact: { mode: 'off' },
    })
    expect(call).toHaveBeenCalledWith('harness::projects::create', {
      name: 'z',
      color: 'blue',
      folders: ['/z'],
      autocompact: { mode: 'off' },
    })
  })

  it('patches the global auto-compact through the chat settings', async () => {
    call.mockResolvedValueOnce({
      settings: {
        descriptions: { agent_writes: true },
        autocompact: { mode: 'tokens', tokens: 400_000 },
      },
    })
    await expect(
      setChatSettings({ autocompact: { mode: 'tokens', tokens: 400_000 } }),
    ).resolves.toMatchObject({
      autocompact: { mode: 'tokens', tokens: 400_000 },
    })
    expect(call).toHaveBeenLastCalledWith('harness::chat-settings::set', {
      patch: { autocompact: { mode: 'tokens', tokens: 400_000 } },
    })
  })

  it("reads a project's account, anything else following the global", () => {
    expect(
      parseProjectAccount({ mode: 'pinned', account_id: 'personal' }),
    ).toEqual({ mode: 'pinned', account_id: 'personal' })
    expect(parseProjectAccount({ mode: 'pinned' })).toEqual({ mode: 'global' })
    expect(parseProjectAccount(undefined)).toEqual({ mode: 'global' })
    expect(parseProjectAccount('personal')).toEqual({ mode: 'global' })
  })

  it('assigns sessions, with "none" for No project', async () => {
    call.mockResolvedValue({ updated: 2 })
    await expect(assignProject(['s1'], NO_PROJECT)).resolves.toEqual({
      updated: 2,
    })
    expect(call).toHaveBeenCalledWith('harness::projects::assign', {
      session_ids: ['s1'],
      project: 'none',
    })
  })

  it('reads and patches chat settings', async () => {
    call.mockResolvedValueOnce({ descriptions: { agent_writes: false } })
    await expect(getChatSettings()).resolves.toMatchObject({
      descriptions: { agent_writes: false },
    })
    call.mockResolvedValueOnce({
      settings: { descriptions: { agent_writes: true } },
    })
    await expect(
      setChatSettings({ descriptions: { agent_writes: true } }),
    ).resolves.toMatchObject({ descriptions: { agent_writes: true } })
    expect(call).toHaveBeenLastCalledWith('harness::chat-settings::set', {
      patch: { descriptions: { agent_writes: true } },
    })
  })
})

describe('project errors', () => {
  const wire = (body: Record<string, unknown>) => ({
    code: 'invocation_failed',
    message: `handler error: ${JSON.stringify(body)}`,
  })

  it('reads the JSON error out of a handler error', () => {
    expect(
      parseProjectError(
        wire({
          code: 'folder_taken',
          message: 'taken',
          project_id: 'prj_9',
          project_name: 'billing-api',
          folder: '/home/u/work/acme/api',
        }),
      ),
    ).toMatchObject({
      code: 'folder_taken',
      project_id: 'prj_9',
      project_name: 'billing-api',
      folder: '/home/u/work/acme/api',
    })
  })

  it.each([
    ['bad_name', 'name', 'Names have 1 to 40 characters'],
    ['no_folders', 'folders', 'Add at least one folder'],
    ['too_many_folders', 'folders', 'At most 20 folders'],
    ['folder_not_absolute', 'folders', 'x is not an absolute path'],
    ['bad_color', 'form', 'Pick one of blue, purple'],
    ['not_found', 'form', 'No such project'],
    ['bad_request', 'form', 'Bad request'],
  ])(
    'puts the engine code %s under %s with its message (D33)',
    (code, field, message) => {
      expect(
        describeProjectError(wire({ code, message }), {
          name: 'n',
          folders: [],
        }),
      ).toEqual({
        field,
        message: code === 'no_folders' ? 'Add at least one folder' : message,
      })
    },
  )

  it('maps codes to the dialog copy', () => {
    const context = { name: ' acme-web ', folders: ['/home/u/work/acme/api'] }
    expect(
      describeProjectError(
        wire({
          code: 'name_taken',
          message: 'A project named “acme-web” already exists',
          project_id: 'prj_acme',
          project_name: 'acme-web',
        }),
        { ...context, name: 'ACME-WEB' },
      ),
    ).toEqual({
      field: 'name',
      message: 'A project named “acme-web” already exists',
    })
    // Only the code and the project's name survived: the name it has.
    expect(
      describeProjectError(
        { code: 'name_taken', project_name: 'acme-web' },
        { ...context, name: 'ACME-WEB' },
      ),
    ).toEqual({
      field: 'name',
      message: 'A project named “acme-web” already exists',
    })
    expect(
      describeProjectError(
        wire({
          code: 'folder_taken',
          message: 'x',
          project_id: 'p',
          project_name: 'billing-api',
        }),
        context,
      ),
    ).toEqual({
      field: 'folders',
      message: '~/work/acme/api is already in “billing-api”',
    })
    expect(describeProjectError(new Error('engine down'), context)).toEqual({
      field: 'form',
      message: 'engine down',
    })
    expect(describeProjectError({ code: 'invalid_account' }, context)).toEqual({
      field: 'account',
      message: 'Follow the global account, or pin to one of the accounts',
    })
  })

  // Phase 3's typed rejections (D167) go under the Auto-compact section,
  // with the harness's words, or ours when it sent only the code and the
  // field it names.
  it.each([
    ['bad_tokens', 'autocompact.tokens', 'Between 20k and 2M tokens'],
    ['bad_instructions', 'autocompact.instructions', 'Up to 1,000 characters'],
    [
      'bad_setting',
      'autocompact',
      "Use the global setting, a size, or only the model's limit",
    ],
  ])('puts %s under the auto-compact section', (code, field, words) => {
    const context = { name: 'n', folders: [] }
    expect(describeProjectError({ code, field }, context)).toEqual({
      field: 'autocompact',
      message: words,
    })
    expect(
      describeProjectError(
        wire({ code, message: 'Said by the harness', field }),
        context,
      ),
    ).toEqual({ field: 'autocompact', message: 'Said by the harness' })
  })
})

// claude-code-skip-permissions §2: a `bad_setting` goes where its `field`
// says: `skip_permissions` under the Permission prompts section,
// `autocompact` under Auto-compact, anything else (or none) under the form.
describe('a skip_permissions rejection', () => {
  const wire = (body: Record<string, unknown>) => ({
    code: 'invocation_failed',
    message: `handler error: ${JSON.stringify(body)}`,
  })
  const context = { name: 'n', folders: [] }

  it('reads the field the harness names, top level or in details', () => {
    expect(
      parseProjectError(
        wire({ code: 'bad_setting', message: 'm', field: 'skip_permissions' }),
      ),
    ).toMatchObject({ code: 'bad_setting', field: 'skip_permissions' })
    expect(
      parseProjectError(
        wire({
          code: 'bad_setting',
          message: 'm',
          details: { field: 'skip_permissions' },
        }),
      ),
    ).toMatchObject({ code: 'bad_setting', field: 'skip_permissions' })
  })

  it('goes under the section, with the harness words or ours', () => {
    expect(
      describeProjectError(
        wire({
          code: 'bad_setting',
          message: 'Choose inherit, on or off.',
          field: 'skip_permissions',
        }),
        context,
      ),
    ).toEqual({
      field: 'skipPermissions',
      message: 'Choose inherit, on or off.',
    })
    expect(
      describeProjectError(
        wire({ code: 'bad_setting', details: { field: 'skip_permissions' } }),
        context,
      ),
    ).toEqual({
      field: 'skipPermissions',
      message: 'Choose Default, Skip or Ask',
    })
    expect(
      describeProjectError(
        wire({ code: 'bad_setting', message: 'x', field: 'autocompact' }),
        context,
      ),
    ).toEqual({ field: 'autocompact', message: 'x' })
    // Only the code and the field survived.
    expect(
      describeProjectError(
        { code: 'bad_setting', field: 'skip_permissions.mode' },
        context,
      ),
    ).toEqual({
      field: 'skipPermissions',
      message: 'Choose Default, Skip or Ask',
    })
  })

  it('puts one about the switches under theirs', () => {
    expect(
      describeProjectError({ code: 'bad_setting', field: 'tools' }, context),
    ).toEqual({ field: 'tools', message: "These switches can't be saved" })
  })

  it('puts one naming another setting, or none, under the form', () => {
    expect(
      describeProjectError(
        wire({ code: 'bad_setting', message: 'y', field: 'color' }),
        context,
      ),
    ).toEqual({ field: 'form', message: 'y' })
    expect(
      describeProjectError(
        wire({ code: 'bad_setting', message: 'z' }),
        context,
      ),
    ).toEqual({ field: 'form', message: 'z' })
  })
})
