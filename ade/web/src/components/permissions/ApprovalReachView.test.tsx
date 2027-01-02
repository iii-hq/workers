import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ApprovalReachView, touchLines } from './ApprovalReachView'

const text = (html: string) => html.replace(/<[^>]+>/g, '|')

describe('ApprovalReachView', () => {
  it('says what a worker that is started may do, and not that the start is unknown', () => {
    const html = text(
      renderToStaticMarkup(
        <ApprovalReachView
          reach={{
            touches: [{ kind: 'unknown', text: 'calls compose::add' }],
            grants: [
              {
                worker: './stock',
                limited: true,
                may: ['read everything of queue'],
              },
            ],
          }}
        />,
      ),
    )
    expect(html).toContain('./stock')
    expect(html).toContain('read everything of queue')
    expect(html).not.toContain('compose::add')
  })

  it('warns of a worker without limits', () => {
    expect(
      renderToStaticMarkup(
        <ApprovalReachView
          reach={{ grants: [{ worker: './a', limited: false, may: [] }] }}
        />,
      ),
    ).toContain('may touch everything')
  })

  it('says what a call touches, that it touches nothing, or nothing at all', () => {
    const of = (reach?: Parameters<typeof ApprovalReachView>[0]['reach']) =>
      renderToStaticMarkup(<ApprovalReachView reach={reach} />)
    expect(
      of({ touches: [{ kind: 'write', text: 'changes Entry of state' }] }),
    ).toContain('changes Entry of state')
    expect(of({ touches: [] })).toContain('touches nothing')
    expect(of({})).toBe('')
    expect(of()).toBe('')
  })

  it('puts what the same happens to on one line, the most far-reaching first', () => {
    expect(
      touchLines([
        { kind: 'read', text: 'reads Heads of session-manager' },
        { kind: 'read', text: 'reads Entry of state, through state::get' },
        { kind: 'write', text: 'changes Heads of session-manager' },
        { kind: 'delete', text: 'deletes Data of session-manager' },
        { kind: 'delete', text: 'deletes Heads of session-manager' },
        { kind: 'unknown', text: 'and 6 more' },
        { kind: 'unknown', text: 'calls a::b, and nobody says what that does' },
      ]),
    ).toEqual([
      { text: 'deletes Data and Heads of session-manager', warn: false },
      { text: 'changes Heads of session-manager', warn: false },
      { text: 'calls a::b, and nobody says what that does', warn: true },
      { text: 'reads Heads of session-manager', warn: false },
      { text: 'reads Entry of state, through state::get', warn: false },
      { text: 'and 6 more', warn: true },
    ])
  })
})
