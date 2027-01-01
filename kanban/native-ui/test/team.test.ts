/**
 * The team's board next to one's own: going from one to the other, whose
 * agent wrote, texts two people edit, the inbox, joining, inviting and
 * removing.
 */
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  cards,
  type FakeKanban,
  fromMenu,
  goTo,
  keysOf,
  laneOrder,
  onTeam,
  onTop,
  openCard,
  remoteInfo,
  type Started,
  sample,
  sentenceOf,
  shown,
  start,
  talkOf,
  topCard,
} from './fake'

/** Goes to the other board, by the button at the start of the header. */
async function goToBoard({ host, answers }: Pick<Started, 'host' | 'answers'>, label: string) {
  answers.menus.push(label)
  await host.press('board-switch')
  await host.settle()
}

const TEAM = 'Team board'
const OWN = 'Board of this machine'

/** A machine on a team, with the team's board on screen. */
async function onTeamBoard(fake = onTeam()) {
  const started = await start({ fake })
  await goToBoard(started, TEAM)
  return { ...started, team: fake.team as FakeKanban }
}

async function openLogin() {
  const started = await onTeamBoard()
  await openCard(started.host, 'in_progress', 'team-t1')
  return started
}

const boardOf = (host: Started['host']) => String(host.prop('board-switch', 'label')).split('.')[0]
const laneOf = (host: Started['host']) => laneOrder(host)[host.lanes('lanes').selected]

describe('the two boards', () => {
  it('without a team there is one, and nothing says otherwise', async () => {
    const { host } = await start()
    expect(shown(host, 'board-switch')).toBe(false)
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(callsOf(host, 'board::get').every((p) => !('board' in p))).toBe(true)
  })

  it('goes to the team’s and back, each with its own cards, filters and lane', async () => {
    const started = await start({ fake: onTeam() })
    const { host } = started
    expect(boardOf(host)).toBe(OWN)
    const first = laneOf(host)
    await goToBoard(started, TEAM)
    expect(boardOf(host)).toBe(TEAM)
    expect(keysOf(host, 'in_progress')).toEqual(['TEAM-1'])
    expect(keysOf(host, 'in_review')).toEqual([])
    expect(callsOf(host, 'board::get').at(-1)).toMatchObject({ board: 'team' })
    await goTo(host, 'todo')
    expect(host.storage.get('lane:team')).toBe('todo')
    expect(host.storage.get('board')).toBe('team')
    await goToBoard(started, OWN)
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(laneOf(host)).toBe(first)
    await goToBoard(started, TEAM)
    expect(laneOf(host)).toBe('todo')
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
    const started = await onTeamBoard()
    const { host, fake, team } = started
    fake.hold('ticket::move')
    await host.drop('lane:in_review', 'team-t1', 0, 'lane:in_progress')
    started.answers.menus.push(OWN)
    await host.press('board-switch')
    fake.release('ticket::move')
    await host.settle()
    // By its id, which is on one board alone.
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 'team-t1', status: 'in_review', index: 0, actor: 'user' }])
    expect(team.get('TEAM-1')?.status).toBe('in_review')
    // The late answer is not a card of this board.
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
  })

  it('the number of a ticket finds it on either, and shows the board it is on', async () => {
    const { host } = await start({ fake: onTeam() })
    await host.press('search-toggle')
    await host.type('search', 'team-2')
    await host.submit('search')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'TEAM-2' } })
    expect(callsOf(host, 'ticket::get').at(-1)).toEqual({ id: 'TEAM-2' })
    expect(host.prop(onTop(host, 'title'), 'text')).toBe('Sign-up form')
    await host.back()
    expect(boardOf(host)).toBe(TEAM)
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
    const { host, team } = await openLogin()
    expect(sentenceOf(host, 'state')).toContain('with Tech Lead · Clara,')
    const taken = () => JSON.stringify(host.findAll('claim'))
    expect(taken()).toContain('Taken by Tech Lead · Clara')
    expect(talkOf(host).map((i) => i.text)).toEqual(['2 changes. Tech Lead · Clara started working on this'])
    expect(cards(host, 'todo')[0]).toMatchObject({ who: 'Duda', whoIcon: 'user-round' })
    expect(cards(host, 'in_progress')[0]).toMatchObject({ who: 'Tech Lead · Clara', whoIcon: 'bot' })
    // Over, as soon as it says so.
    const login = team.get('TEAM-1')
    if (login) login.claim = null
    await team.elsewhere('ticket::move', { id: 'TEAM-1', status: 'done', actor: 'clara' })
    await host.settle()
    await host.tick(500)
    expect(host.findAll('claim')).toHaveLength(0)
  })

  it('a ticket goes to a person or to an agent of one’s own, and to nobody who left', async () => {
    const { host, answers, team } = await openLogin()
    answers.menus.length = 0
    await host.select('state', 'who')
    await host.settle()
    const rows = host.items('pick-list') as { title: string; key: string }[]
    expect(rows.map((r) => r.title)).toEqual([
      'Nobody yet',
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

describe('the questions of a team’s agents', () => {
  const question = { question: 'Which one?', options: ['This', 'That'] }

  it('one waits for the person whose agent asked, and for nobody else', async () => {
    const fake = onTeam()
    const team = fake.team as FakeKanban
    team.ask('TEAM-1', question, { author: 'tech-lead', owner: 'clara' })
    const { host } = await onTeamBoard(fake)
    expect(laneOrder(host)).not.toContain('@you')
    expect(cards(host, 'in_progress')[0]).toMatchObject({ waits: false })
    await openCard(host, 'in_progress', 'team-t1')
    // It is there to read, and only Clara's machine can answer it.
    expect(talkOf(host).some((i) => i.who === 'Tech Lead · Clara' && i.text?.includes('Which one?'))).toBe(true)
    expect(host.findAll('question')).toHaveLength(0)
  })

  it('one of the person’s own agent is answered on the team’s board', async () => {
    const fake = onTeam()
    const team = fake.team as FakeKanban
    team.ask('TEAM-2', question, { author: 'tech-lead', owner: 'user' })
    const { host } = await onTeamBoard(fake)
    expect(cards(host, 'todo')[0]).toMatchObject({ waits: true, a0: 'This' })
    await goTo(host, 'todo')
    await host.itemPress('lane:todo', 'team-t2', { type: 'Button', testTag: 'answer-0' })
    await host.settle()
    expect(callsOf(host, 'question::answer')).toMatchObject([{ ticket_id: 'team-t2' }])
    expect(team.get('TEAM-2')?.comments.at(-1)).toMatchObject({ answer: { outcome: 'answered' } })
  })
})

describe('a text two people edit', () => {
  async function clash(answer: string[]) {
    const started = await openLogin()
    const { host, answers, team } = started
    answers.menus.push('Edit description')
    await host.press('ticket-menu')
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
    expect(topCard(host)?.name).toBe('ticket')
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
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'TEAM-1' } })
    expect(callsOf(host, 'ticket::get').at(-1)).toEqual({ id: 'TEAM-1' })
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
    await fromMenu(started, 'Team')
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
    const { host } = await teamPage(fake, { ui: { actionMenu: menus('Team', BY_NAME), prompt: () => ' eva ' } })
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
    const actionMenu = menus('Team', BY_NAME, BY_NAME)
    const { host } = await teamPage(fake, { ui: { actionMenu, prompt: () => 'Duda', confirm } })
    await host.press('invite-somebody')
    await host.settle()
    expect(asked).toEqual(['Invite one more machine of Duda?'])
    expect(callsOf(host, 'member::invite')).toEqual([])
    yes = true
    await host.press('invite-somebody')
    await host.settle()
    expect(callsOf(host, 'member::invite')).toEqual([{ name: 'Duda', board: 'team' }])
  })

  it('makes one link for everybody, and turns it off after asking', async () => {
    const { host, answers } = await teamPage(onTeam())
    answers.menus.push('Link for everybody', 'Copy')
    await host.press('invite-somebody')
    await host.settle()
    expect(callsOf(host, 'member::invite')).toEqual([{ board: 'team' }])
    expect(host.clipboard).toEqual(['https://team.example.com/#idl_1'])
    expect(host.find('invite-link').props).toMatchObject({ title: 'Invite link', subtitle: 'Open until Jan 3' })
    answers.confirms.push(true)
    await host.press('turn-off-link')
    await host.settle()
    expect(callsOf(host, 'member::remove')).toEqual([{ who: 'link', board: 'team' }])
    expect(host.findAll('invite-link')).toHaveLength(0)
  })

  it('hands on the link for accounts, where the team knows them', async () => {
    const without = await teamPage(onTeam())
    expect(shown(without.host, 'team-link')).toBe(false)
    const fake = onTeam()
    const link = 'http://localhost:3113/#/worker/kanban/kanban-board?context=%7B%7D'
    const team = fake.team as FakeKanban
    team.teamLink = link
    const { host, answers } = await teamPage(fake)
    answers.menus.push('Copy')
    await host.press('team-link')
    await host.settle()
    expect(host.clipboard).toEqual([link])
    expect(callsOf(host, 'member::invite')).toEqual([])
  })

  it('joins with that link under the name one types', async () => {
    const fake = sample()
    const { host } = await teamPage(fake)
    expect(shown(host, 'join-name')).toBe(false)
    fake.team = onTeam().team
    await host.type('invite', 'https://team.example.com/#idl_1')
    await host.settle()
    expect(shown(host, 'join-name')).toBe(true)
    await host.type('join-name', ' ana ')
    await host.press('join')
    await host.settle()
    expect(callsOf(host, 'team::join')).toEqual([{ invite: 'https://team.example.com/#idl_1', name: 'ana' }])
    expect(topCard(host)?.name).toBe('root')
  })
})

const BY_NAME = 'One person by name'

/** Picks each label in the menu whose turn it is, and dismisses the menus after. */
function menus(...labels: string[]) {
  return (args: any) => {
    const label = labels.shift()
    return (args.actions as { label: string }[]).findIndex((a) => a.label === label)
  }
}
