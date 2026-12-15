// Domains in Settings: the address first, each state, the records and Check now, Add (and a refusal), Remove asked first.
import { describe, expect, it } from 'vitest'
import { apiPath, base, ENV } from '../fixtures/base'
import { cloudData, domains } from '../fixtures/cloud-data'
import type { DomainList, Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, mount, text, type, usePage } from './util'

usePage()

const status: Status = {
  ...base,
  project: base.project && {
    ...base.project,
    environment: base.project.environment && { ...base.project.environment, url: 'https://prod.iii.cloud' },
  },
}
const dom = (id: string, hostname: string, st: DomainList['domains'][number]['status']) => ({
  id,
  hostname,
  status: st,
  verification: { type: 'TXT' as const, name: `_iii-cloud.${hostname}`, value: `iii-verify=${id}` },
  created_at: '2026-12-13T09:00:00Z',
})
const open = async (list: DomainList = domains, extra: Parameters<typeof mount>[2] = {}) => {
  const h = await mount(status, ctx({ at: 'settings', env: ENV.id }), {
    ...cloudAnswers({ ...cloudData(), [apiPath('/domains')]: list }),
    ...extra,
  })
  for (let i = 0; i < 4; i++) await flush()
  return h
}
const panel = () => el.querySelector('[aria-label="Domains"]') as HTMLElement
const row = (name: string) => panel().querySelector(`li[aria-label="${name}"]`) as HTMLElement
const writes = (h: Awaited<ReturnType<typeof open>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload)
const refuse = (message: string, status = 409) => ({
  'iii-cloud::api::write': () => {
    throw Object.assign(new Error(message), { code: 'CLOUD_ERROR', status })
  },
})

describe('the list', () => {
  it('starts with the environment address, not removable, then each domain with its state word', async () => {
    await open({
      domains: [
        dom('a', 'a.example.com', 'active'),
        dom('b', 'b.example.com', 'pending_dns'),
        dom('c', 'c.example.com', 'verifying'),
        dom('d', 'd.example.com', 'failed'),
      ],
    })
    const rows = [...panel().querySelectorAll('li.cl-dom-row')]
    expect(rows[0].textContent).toContain('prod.iii.cloud')
    expect(rows[0].textContent).toContain("can't be removed")
    expect(rows[0].querySelector('button')).toBeNull()
    const word = (n: string) => row(n).querySelector('.cl-pill')?.textContent
    expect(word('a.example.com')).toBe('Active')
    expect(word('b.example.com')).toBe('Waiting for DNS')
    expect(word('c.example.com')).toBe('Issuing certificate')
    expect(word('d.example.com')).toBe('Certificate failed')
    expect(row('a.example.com').querySelector('.cl-dom-records')).toBeNull()
    expect(row('a.example.com').textContent).not.toContain('Check now')
  })

  it('says what a custom domain is when there is none', async () => {
    await open({ domains: [] })
    expect(panel().textContent).toContain('A custom domain is a name you own')
    expect(btn('Add a domain')).toBeTruthy()
  })
})

describe('a domain waiting for DNS', () => {
  it('shows the TXT and CNAME records with Copy, and Check now reads again', async () => {
    const h = await open(
      { domains: [dom('b', 'b.example.com', 'pending_dns')] },
      {
        'iii-cloud::api::write': () => ({ status: 200, body: dom('b', 'b.example.com', 'verifying') }),
      },
    )
    const recs = [...row('b.example.com').querySelectorAll('.cl-dom-rec')].map((r) => r.textContent)
    expect(recs[0]).toContain('TXT')
    expect(recs[0]).toContain('_iii-cloud.b.example.com')
    expect(recs[0]).toContain('iii-verify=b')
    expect(recs[1]).toContain('CNAME')
    expect(recs[1]).toContain('prod.iii.cloud')
    expect(row('b.example.com').querySelectorAll('button[aria-label^="Copy the"]')).toHaveLength(4)
    await click(btn('Check now'))
    await flush()
    expect(writes(h)).toMatchObject([{ method: 'POST', path: apiPath('/domains/b/check') }])
    expect(row('b.example.com').textContent).toContain('Issuing certificate')
    expect(row('b.example.com').textContent).toContain('The TXT record is there')
  })

  it('a refused check says why in the API words', async () => {
    await open({ domains: [dom('b', 'b.example.com', 'pending_dns')] }, refuse('The team is suspended.', 409))
    await click(btn('Check now'))
    await flush()
    expect(row('b.example.com').textContent).toContain('The team is suspended.')
  })
})

describe('add a domain', () => {
  it('sends the lowercased hostname and shows the records of the answer', async () => {
    const h = await open(
      { domains: [] },
      {
        'iii-cloud::api::write': () => ({ status: 201, body: dom('n', 'api.acme.com', 'pending_dns') }),
      },
    )
    await click(btn('Add a domain'))
    await type(el.querySelector('input[aria-label="Hostname"]'), ' API.Acme.com ')
    await click(btn('Add'))
    await flush()
    expect(writes(h)).toMatchObject([{ method: 'POST', path: apiPath('/domains'), body: { hostname: 'api.acme.com' } }])
    expect(row('api.acme.com').textContent).toContain('Waiting for DNS')
    expect(row('api.acme.com').textContent).toContain('iii-verify=n')
    expect(el.querySelector('form[aria-label="Add a domain"]')).toBeNull()
  })

  it('asks for a hostname before sending anything', async () => {
    const h = await open({ domains: [] })
    await click(btn('Add a domain'))
    await click(btn('Add'))
    expect(text()).toContain('Enter a hostname.')
    expect(writes(h)).toEqual([])
  })

  it('a refusal stays in the form with the API sentence', async () => {
    await open({ domains: [] }, refuse('Your plan holds 1 domain per environment.', 409))
    await click(btn('Add a domain'))
    await type(el.querySelector('input[aria-label="Hostname"]'), 'x.acme.com')
    await click(btn('Add'))
    await flush()
    expect(el.querySelector('form[aria-label="Add a domain"]')?.textContent).toContain(
      'Your plan holds 1 domain per environment.',
    )
  })
})

describe('remove', () => {
  it('asks first, naming the hostname, and sends nothing until confirmed', async () => {
    const h = await open(
      { domains: [dom('a', 'a.example.com', 'active')] },
      {
        'iii-cloud::api::write': () => ({ status: 204, body: null }),
      },
    )
    await click(btn('Remove a.example.com'))
    const dialog = document.querySelector('[role=dialog]') as HTMLElement
    expect(dialog.textContent).toContain('Remove a.example.com?')
    expect(dialog.textContent).toContain('stops answering now')
    expect(writes(h)).toEqual([])
    await click([...dialog.querySelectorAll('button')].find((b) => b.textContent === 'Remove domain'))
    await flush()
    expect(writes(h)).toMatchObject([{ method: 'DELETE', path: apiPath('/domains/a') }])
    expect(row('a.example.com')).toBeNull()
  })

  it('a refusal stays in the dialog and the domain stays', async () => {
    await open({ domains: [dom('a', 'a.example.com', 'active')] }, refuse("The route couldn't be removed.", 422))
    await click(btn('Remove a.example.com'))
    const dialog = document.querySelector('[role=dialog]') as HTMLElement
    await click([...dialog.querySelectorAll('button')].find((b) => b.textContent === 'Remove domain'))
    await flush()
    expect(document.querySelector('[role=dialog]')?.textContent).toContain("The route couldn't be removed.")
    expect(row('a.example.com')).not.toBeNull()
  })
})

describe('a write answers before a later read', () => {
  it("the later read wins: the write's answer is dropped once a newer read has the domain", async () => {
    const answers = cloudAnswers({ ...cloudData(), [apiPath('/domains')]: { domains: [] } })
    let reads = 0
    const h = await open(
      { domains: [dom('b', 'b.example.com', 'pending_dns')] },
      {
        'iii-cloud::api': (p: Record<string, unknown>) => {
          if (String(p.path) === apiPath('/domains')) {
            reads += 1
            const st = reads === 1 ? 'pending_dns' : 'active'
            return { status: 200, body: { domains: [dom('b', 'b.example.com', st)] } }
          }
          return (answers['iii-cloud::api'] as (p: Record<string, unknown>) => unknown)(p)
        },
        'iii-cloud::api::write': () => ({ status: 200, body: dom('b', 'b.example.com', 'verifying') }),
      },
    )
    await click(btn('Check now'))
    for (let i = 0; i < 4; i++) await flush()
    expect(reads).toBeGreaterThan(1)
    expect(row('b.example.com').querySelector('.cl-pill')?.textContent).toBe('Active')
    expect(writes(h)).toHaveLength(1)
  })
})
