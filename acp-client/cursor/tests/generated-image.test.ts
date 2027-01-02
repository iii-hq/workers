import { linkSync, symlinkSync, truncateSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { Place } from './support.ts'

function chat() {
  const place = new Place(`
    export async function turn({ tell, message }) {
      for (const [index, toolCall] of JSON.parse(message).entries()) {
        await tell({ type: 'tool-call-completed', callId: String(index), toolCall })
      }
    }`)
  const assets = place.folder('home/.cursor/projects/example/assets')
  const running = place.start()
  const show = async (calls: unknown[]) => {
    const answer = await running.prompt(await running.ready(), JSON.stringify(calls))
    expect(answer.result).toEqual({ stopReason: 'end_turn' })
    const updates = running.updates()
    expect(updates).toHaveLength(calls.length)
    return updates.map((update) => update.content[0].content)
  }
  return { place, assets, show }
}

function generated(filePath: unknown, requested?: string) {
  return { type: 'generateImage', args: { filePath: requested }, result: { status: 'success', value: { filePath } } }
}

test('the saved picture goes on the card by its bytes, regardless of the requested path and extension', async () => {
  const { assets, show } = chat()
  const files = [
    ['image/png', '89504e470d0a1a0a'],
    ['image/jpeg', 'ffd8ffe0'],
    ['image/webp', '524946460400000057454250'],
    ['image/gif', '474946383761'],
    ['image/gif', '474946383961'],
  ] as const
  const calls = files.map(([, hex], index) => {
    const path = join(assets, `saved-${index}.txt`)
    writeFileSync(path, Buffer.from(hex, 'hex'))
    return generated(path, join(assets, 'saved-0.txt'))
  })
  expect(await show(calls)).toEqual(
    files.map(([mimeType, hex]) => ({
      type: 'image',
      mimeType,
      data: Buffer.from(hex, 'hex').toString('base64'),
    })),
  )
})

test('only a successful generateImage result can supply the path', async () => {
  const { assets, show } = chat()
  const path = join(assets, 'saved.gif')
  writeFileSync(path, 'GIF89a')
  const call = generated(path)
  const cards = await show([
    generated(undefined, path),
    generated('', path),
    generated(42, path),
    { ...call, type: 'read' },
    { ...call, result: { value: { filePath: path } } },
    { ...call, result: { ...call.result, status: 'error' } },
    { ...call, result: { ...call.result, error: 'failed' } },
    { ...call, result: { status: 'success', filePath: path } },
  ])
  for (const card of cards) expect(card).toMatchObject({ type: 'text', text: expect.any(String) })
})

test('files outside Cursor assets, links, large files and other formats stay text', async () => {
  const { place, assets, show } = chat()
  const outside = join(place.project, 'outside.png')
  const sibling = join(place.folder('home/.cursor/projects/example/assets-extra'), 'sibling.gif')
  const linked = join(assets, 'linked.gif')
  const hard = join(assets, 'hard.gif')
  const large = join(assets, 'large.gif')
  const other = join(assets, 'other.png')
  const project = place.folder('home/.cursor/projects/second')
  const redirect = join(project, 'assets')
  for (const path of [outside, sibling, large]) writeFileSync(path, 'GIF89a')
  writeFileSync(other, '<svg/>')
  symlinkSync(outside, linked)
  const original = join(place.project, 'original.gif')
  writeFileSync(original, 'GIF89a')
  linkSync(original, hard)
  symlinkSync(place.project, redirect, 'dir')
  truncateSync(large, 11 * 1024 * 1024 + 1)
  const paths = [
    outside,
    sibling,
    linked,
    hard,
    large,
    other,
    join(redirect, 'outside.png'),
    assets,
    join(assets, 'gone.png'),
    'outside.png',
    `${assets}/../assets-extra/sibling.gif`,
  ]
  const cards = await show(paths.map((path) => generated(path)))
  for (const card of cards) expect(card).toMatchObject({ type: 'text', text: expect.stringContaining('filePath') })
})
