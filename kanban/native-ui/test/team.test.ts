/**
 * The team's board next to one's own: going from one to the other, whose
 * agent wrote, texts two people edit, the inbox, joining, inviting and
 * removing.
 */
import { describe, expect, it } from 'vitest'
import {
  activityOf,
  callsOf,
  cards,
  type FakeKanban,
  keysOf,
  onTeam,
  onTop,
  remoteInfo,
  sample,
  shown,
  start,
  topCard,
} from './fake'

/** A machine on a team, with the team's board on screen. */
async function onTeamBoard() {
  const started = await start({ fake: onTeam() })
  const { host, answers } = started
  answers.menus.push('Go to the team board')
  await host.press('board-menu')
  await host.settle()
  return { ...started, team: started.fake.team as FakeKanban }
}

async function openLogin() {
  const started = await onTeamBoard()
  await started.host.itemPress('lane:in_progress', 'team-t1')
  await started.host.settle()
  return started
}

describe('the two boards', () => {
  it('without a team there is one, and nothing says otherwise', async () => {
    const { host, answers } = await start()
    expect(host.prop('board', 'subtitle')).toBe('5 tickets')
    answers.menus.push('Go to the team board')
    await host.press('board-menu')
    await host.settle()
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(callsOf(host, 'board::get').every((p) => !('board' in p))).toBe(true)
  })

  it('goes to the team’s and back, each with its own cards, filters and lane', async () => {
    const { host, answers } = await onTeamBoard()
    expect(host.prop('board', 'subtitle')).toBe('Team · 2 tickets')
    expect(keysOf(host, 'in_progress')).toEqual(['TEAM-1'])
    expect(keysOf(host, 'in_review')).toEqual([])
    expect(callsOf(host, 'board::get').at(-1)).toMatchObject({ board: 'team' })
    await host.select('lanes', 1)
    expect(host.storage.get('lane:team')).toBe('todo')
    expect(host.storage.get('board')).toBe('team')
    answers.menus.push('Go to the board of this machine')
    await host.press('board-menu')
    await host.settle()
    expect(host.prop('board', 'subtitle')).toBe('This machine · 5 tickets')
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(host.lanes('lanes').selected).toBe(0)
  })

  it('opens on the board it was left on; one that is gone gives way to this machine’s', async () => {
    const { host } = await start({ fake: onTeam(), storage: { board: 'team' } })
    expect(keysOf(host, 'todo')).toEqual(['TEAM-2'])
    const gone = await start({ storage: { board: 'team' } })
    await gone.host.settle()
    expect(keysOf(gone.host, 'todo')).toEqual(['KAN-2'])
    expect(gone.host.storage.get('board')).toBe('local')
  })

  it('a change of one board leaves the other’s cards alone', async () => {
    const { host, fake, team } = await onTeamBoard()
    await fake.elsewhere('ticket::create', { title: 'Mine', status: 'todo' })
    expect(keysOf(host, 'todo')).toEqual(['TEAM-2'])
    await team.elsewhere('ticket::update', { id: 'TEAM-2', title: 'Sign-up, in two steps' })
    expect(cards(host, 'todo')[0]).toMatchObject({ title: 'Sign-up, in two steps' })
  })

  it('a move goes to the board its card was on, also when the person left it meanwhile', async () => {
    const { host, answers, fake, team } = await onTeamBoard()
    fake.hold('ticket::move')
    await host.drop('lane:in_review', 'team-t1', 0, 'lane:in_progress')
    answers.menus.push('Go to the board of this machine')
    await host.press('board-menu')
    fake.release('ticket::move')
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([
      { id: 'team-t1', status: 'in_review', index: 0, actor: 'user', board: 'team' },
    ])
    expect(team.get('TEAM-1')?.status).toBe('in_review')
    // The late answer is not a card of this board.
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
  })

  it('says why the team’s board is not there, and what to do about it', async () => {
    const fake = onTeam()
    const { host } = await start({ fake, storage: { board: 'team' } })
    expect(host.findAll('board-error')).toHaveLength(0)
    fake.remote = remoteInfo({ connected: false, error: 'You are not on the team any more', code: 'NOT_A_MEMBER' })
    await host.emitObserved('kanban::on-change', { event: 'config.updated', at: fake.stamp() } as never)
    await host.settle()
    expect(host.find('board-error').props).toMatchObject({
      headline: 'The team board is not available',
      detail: 'You are not on the team any more',
    })
    await host.press('board-team')
    await host.settle()
    expect(topCard(host)?.name).toBe('team')
    expect(shown(host, 'invite')).toBe(true)
  })
})

describe('whose it is', () => {
  it('a ticket says whose agent holds it, who works on it, and who did what', async () => {
    const { host } = await openLogin()
    expect(host.find('assignee').props).toMatchObject({ text: 'Tech Lead · Clara', icon: 'bot' })
    expect(host.prop('claim', 'text')).toBe('Tech Lead · Clara took this 3h ago and is working on it')
    expect(activityOf(host).map((i) => i.text)).toEqual([
      'Clara created this in In progress',
      'Tech Lead · Clara started working on this',
    ])
    expect(cards(host, 'todo')[0]).toMatchObject({ assigneeIcon: 'user' })
  })

  it('a ticket goes to a person or to an agent of one’s own, and to nobody who left', async () => {
    const { host, team } = await openLogin()
    await host.press('assignee')
    await host.settle()
    const rows = host.items('pick-list') as { title: string; key: string }[]
    expect(rows.map((r) => r.title)).toEqual([
      'Unassigned',
      'People',
      'You',
      'Clara',
      'Duda',
      'Your agents',
      'Tech Lead',
      'Backend Engineer',
      'Frontend Engineer',
    ])
    await host.itemPress('pick-list', 'duda')
    await host.settle()
    expect(team.get('TEAM-1')?.assignee).toBe('duda')
  })
})

describe('a text two people edit', () => {
  async function clash(answer: string[]) {
    const started = await openLogin()
    const { host, answers, team } = started
    await host.press('edit-description')
    await host.settle()
    await host.type(onTop(host, 'text-field'), 'Mine')
    await team.elsewhere('ticket::update', { id: 'TEAM-1', description: 'Theirs', actor: 'duda' })
    answers.menus.push(...answer)
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    return started
  }

  it('is not written over unseen: the person says that theirs stays', async () => {
    const { host, team } = await clash(['Drop mine, keep theirs'])
    expect(team.get('TEAM-1')?.description).toBe('Theirs')
    expect(topCard(host)?.name).toBe('root')
  })

  it('or that their own does', async () => {
    const { team } = await clash(['Save mine over theirs'])
    expect(team.get('TEAM-1')?.description).toBe('Mine')
  })

  it('and a tap beside the menu loses nothing: the editor is back with what was written', async () => {
    const { host, team } = await clash([])
    expect(topCard(host)?.name).toBe('text')
    expect(host.prop(onTop(host, 'text-field'), 'value')).toBe('Mine')
    expect(team.get('TEAM-1')?.description).toBe('Theirs')
  })
})

describe('the inbox', () => {
  const notice = (over = {}) => ({
    id: 'n1',
    kind: 'mention',
    ticket_id: 'team-t1',
    ticket_key: 'TEAM-1',
    ticket_title: 'Login page',
    text: 'Can you take this one, @ana?',
    by: 'duda',
    at: '2026-12-27T10:00:00Z',
    read: false,
    board: 'team',
    ...over,
  })

  it('counts what waits, and a notice opens its ticket on its board and is read then', async () => {
    const fake = onTeam()
    fake.notices = [notice()]
    const { host } = await start({ fake })
    expect(shown(host, 'inbox-unread')).toBe(true)
    await host.press('inbox-unread')
    await host.settle()
    expect(host.items('inbox-list')).toMatchObject([{ unread: true, ticket: 'TEAM-1' }])
    await host.itemPress('inbox-list', 'n1')
    await host.settle()
    expect(callsOf(host, 'inbox::read')).toEqual([{ ids: ['n1'] }])
    expect(topCard(host)?.name).toBe('root')
    expect(host.prop('ticket', 'title')).toBe('TEAM-1')
    expect(shown(host, 'inbox-unread')).toBe(false)
  })

  it('hears a new one, on whichever board the person is', async () => {
    const { host, fake } = await start({ fake: onTeam() })
    expect(shown(host, 'inbox-unread')).toBe(false)
    fake.notices = [notice()]
    await host.emitObserved('kanban::on-notice', notice() as never)
    await host.settle()
    expect(shown(host, 'inbox-unread')).toBe(true)
  })
})

describe('the team page', () => {
  async function teamPage(fake: FakeKanban, ui?: Parameters<typeof start>[0]) {
    const started = await start({ fake, ...ui })
    started.answers.menus.push('Team')
    await started.host.press('board-menu')
    await started.host.settle()
    return started
  }

  it('joins with a pasted invite and shows the team’s board; a bad one says so and stays', async () => {
    const fake = sample()
    const { host } = await teamPage(fake)
    await host.type('invite', 'hello')
    await host.press('join')
    await host.settle()
    expect(topCard(host)?.name).toBe('team')
    expect(host.toasts.at(-1)?.text).toBe("Couldn't join: This is not an invite")
    fake.team = onTeam().team
    await host.type('invite', ' wss://team.example.com#ana ')
    await host.press('join')
    await host.settle()
    expect(callsOf(host, 'team::join').at(-1)).toEqual({ invite: 'wss://team.example.com#ana' })
    expect(topCard(host)?.name).toBe('root')
    expect(keysOf(host, 'todo')).toEqual(['TEAM-2'])
  })

  it('lists who is on it, and removes somebody after asking', async () => {
    const fake = onTeam()
    const { host, answers } = await teamPage(fake)
    expect(host.find('person:ana').props).toMatchObject({ title: 'Ana (you)', subtitle: 'Here now' })
    expect(host.find('person:clara').props).toMatchObject({ title: 'Clara', subtitle: 'Has the board' })
    expect(host.find('person:duda').props).toMatchObject({ subtitle: 'away' })
    expect(host.find('person:bruno').props).toMatchObject({ subtitle: 'Left the team' })
    expect(['ana', 'clara', 'bruno'].some((who) => shown(host, `remove:${who}`))).toBe(false)
    await host.press('remove:duda')
    await host.settle()
    expect(callsOf(host, 'member::remove')).toEqual([])
    answers.confirms.push(true)
    await host.press('remove:duda')
    await host.settle()
    expect(callsOf(host, 'member::remove')).toEqual([{ who: 'duda', board: 'team' }])
    expect(host.find('person:duda').props).toMatchObject({ subtitle: 'Left the team' })
  })

  it('invites: the text goes to the clipboard even when the menu is dismissed, for it is not shown again', async () => {
    const fake = onTeam()
    const { host } = await teamPage(fake, { ui: { actionMenu: menuOnce('Team'), prompt: () => ' eva ' } })
    await host.press('invite-somebody')
    await host.settle()
    expect(callsOf(host, 'member::invite')).toEqual([{ name: 'eva', board: 'team' }])
    expect(host.clipboard).toEqual(['wss://team.example.com#eva'])
    expect(host.find('invited:eva').props).toMatchObject({ subtitle: 'Invited, until Jan 3' })
  })

  it('asks before an invite with the name of somebody on the team: who uses it would be them', async () => {
    const fake = onTeam()
    const asked: string[] = []
    let yes = false
    const confirm = (args: any) => {
      asked.push(args.title)
      return yes
    }
    const { host } = await teamPage(fake, { ui: { actionMenu: menuOnce('Team'), prompt: () => 'Duda', confirm } })
    await host.press('invite-somebody')
    await host.settle()
    expect(asked).toEqual(['Invite one more machine of Duda?'])
    expect(callsOf(host, 'member::invite')).toEqual([])
    yes = true
    await host.press('invite-somebody')
    await host.settle()
    expect(callsOf(host, 'member::invite')).toEqual([{ name: 'Duda', board: 'team' }])
  })
})

/** Picks `label` in the first menu and dismisses the others. */
function menuOnce(label: string) {
  let left = 1
  return (args: any) => (left-- > 0 ? (args.actions as { label: string }[]).findIndex((a) => a.label === label) : -1)
}
