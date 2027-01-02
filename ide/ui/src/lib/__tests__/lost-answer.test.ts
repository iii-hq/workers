import { describe, expect, it, vi } from 'vitest'
import { askTwice } from '../lost-answer'

const lost = Object.assign(new Error('gone'), { code: 'TIMEOUT', connectionLost: true })

describe('askTwice', () => {
  it('asks once more when the answer went to a lost connection', async () => {
    const read = vi.fn().mockRejectedValueOnce(lost).mockResolvedValueOnce('here')
    await expect(askTwice(read)).resolves.toBe('here')
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('passes on any other failure, and the second loss', async () => {
    const slow = Object.assign(new Error('slow'), { code: 'TIMEOUT' })
    const refused = vi.fn().mockRejectedValue(slow)
    await expect(askTwice(refused)).rejects.toBe(slow)
    expect(refused).toHaveBeenCalledOnce()

    const gone = vi.fn().mockRejectedValue(lost)
    await expect(askTwice(gone)).rejects.toBe(lost)
    expect(gone).toHaveBeenCalledTimes(2)
  })
})
