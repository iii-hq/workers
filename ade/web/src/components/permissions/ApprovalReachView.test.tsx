import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ApprovalReachView } from './ApprovalReachView'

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
})
