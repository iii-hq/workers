import type { ExtensionIii } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { toWav, wavOf } from './to-wav'
import { transcribeFile } from './transcribe-file'

vi.mock('./to-wav', async (real) => ({ ...(await real<typeof import('./to-wav')>()), toWav: vi.fn() }))

const file = { sound: new File(['a recording'], 'memo.wma'), base64: 'YSByZWNvcmRpbmc=' }
const said = { text: 'Hello.' }
/** What the browser gets when the handler of the worker refuses. */
const refusal = (code: string) => ({
  code: 'invocation_failed',
  message: `handler error: ${JSON.stringify({ code, message: 'This is no recording of a known kind.' })}`,
})
const worker = (call: ReturnType<typeof vi.fn>) => ({ call }) as unknown as ExtensionIii
const sent = (call: ReturnType<typeof vi.fn>) => call.mock.calls.map(([, request]) => request.audio_base64)

it('sends a recording as it is', async () => {
  const call = vi.fn().mockResolvedValue(said)
  expect(await transcribeFile(worker(call), file, 1000)).toBe(said)
  expect(sent(call)).toEqual([file.base64])
  expect(toWav).not.toHaveBeenCalled()
})

it('has the browser read what the worker does not know, and sends that as WAV', async () => {
  const wav = wavOf(Int16Array.from([1, -1]))
  vi.mocked(toWav).mockResolvedValueOnce(wav)
  const call = vi.fn().mockRejectedValueOnce(refusal('unreadable_sound')).mockResolvedValue(said)
  expect(await transcribeFile(worker(call), file, 1000)).toBe(said)
  expect(toWav).toHaveBeenCalledWith(file.sound, 1000)
  expect(sent(call)).toEqual([file.base64, btoa(String.fromCharCode(...wav))])
})

it('sends nothing twice when the worker refused for another reason', async () => {
  const error = refusal('listening_off')
  const call = vi.fn().mockRejectedValue(error)
  await expect(transcribeFile(worker(call), file, 1000)).rejects.toBe(error)
  expect(call).toHaveBeenCalledTimes(1)
})
