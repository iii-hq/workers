import { expect, it } from 'vitest'
import { lastLines } from './shell-job'

it('has a progress line as it ended up, also when the cursor went back', () => {
  expect(lastLines('building\n10%\r50%\r100%\r\n')).toBe('building\n100%')
  expect(lastLines('building\n10%\r100%\r')).toBe('building\n100%')
  expect(lastLines('10%\r100%\r\r\ndone\r')).toBe('100%\ndone')
})
