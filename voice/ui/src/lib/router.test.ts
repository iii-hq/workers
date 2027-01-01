import { expect, it } from 'vitest'
import { dictationNotice } from './router'

it('says when a service receives audio while the person is speaking', () => {
  const notice = dictationNotice({ model: 'demo::live', live_service: 'Demo' })
  expect(notice).toContain('send audio to Demo while you speak')
  expect(notice).not.toContain('finished sentences')
})

it('names the effective model or router choice for whole sentences', () => {
  const notice = dictationNotice({ model: 'demo::base', dictation_model: 'other::de' })
  expect(notice).toContain('finished sentences to other::de')
  expect(dictationNotice({ model: 'router picks' })).toContain('chooses a provider')
})
