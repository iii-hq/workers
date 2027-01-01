// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { pastedParts } from './paste'

const picture = new File(['p'], 'image.png', { type: 'image/png' })
const report = new File(['r'], 'report 1.pdf', { type: 'application/pdf' })
const clipboard = (files: File[], plain = '', html = '') =>
  ({
    files,
    getData: (type: string) =>
      type === 'text/plain' ? plain : type === 'text/html' ? html : '',
  }) as unknown as DataTransfer
const parts = (...args: Parameters<typeof clipboard>) => {
  const { files, text } = pastedParts(clipboard(...args))
  return [files.map((file) => file.name), text]
}

describe('pastedParts', () => {
  // Prevents: the reported loss, cells that arrive as a picture of themselves.
  it('takes cells and formatted text as text, without their picture', () => {
    const cells =
      '<html><head><style>td{color:red}</style></head><body><table><tr><td>Pears</td><td>3</td></tr></table></body></html>'
    expect(parts([picture], 'Pears\t3\r\n', cells)).toEqual([[], true])
    const word = '<p class="MsoNormal">A <b>bold</b> word</p>'
    expect(parts([picture], 'A bold word', word)).toEqual([[], true])
  })

  it('attaches a picture on its own', () => {
    expect(parts([picture])).toEqual([['image.png'], false])
    // Copy Image puts the address beside it.
    const image = '<meta charset="utf-8"><img src="https://a.example/x.png">'
    expect(parts([picture], 'https://a.example/x.png', image)).toEqual([
      ['image.png'],
      false,
    ])
  })

  it('keeps both of a message copied with its photo', () => {
    const message = '<div>Look at this<img src="file:///tmp/x.png"></div>'
    expect(parts([picture], 'Look at this', message)).toEqual([
      ['image.png'],
      true,
    ])
  })

  it('keeps both when nothing says what the picture is', () => {
    expect(parts([picture], 'Look at this')).toEqual([['image.png'], true])
  })

  it('attaches copied files without writing their names or paths', () => {
    for (const names of [
      'report 1.pdf\nimage.png',
      '/home/a/report 1.pdf\n/home/a/image.png\n',
      'C:\\a\\report 1.pdf\r\nC:\\a\\image.png',
      'file:///home/a/report%201.pdf\r\nfile:///home/a/image.png',
      'report 1.pdf\rimage.png',
      'x-special/nautilus-clipboard\ncopy\nfile:///home/a/report%201.pdf\nfile:///home/a/image.png\n',
    ]) {
      expect(parts([report, picture], names)).toEqual([
        ['report 1.pdf', 'image.png'],
        false,
      ])
    }
  })

  it('knows a name whose accents are spelled another way', () => {
    const file = new File(['u'], 'U\u0308bersicht.pdf')
    expect(parts([file], '\u00dcbersicht.pdf')).toEqual([[file.name], false])
  })

  it('leaves out only a lone picture, never another file', () => {
    const html = '<p>Notes</p>'
    expect(parts([report], 'Notes', html)).toEqual([['report 1.pdf'], true])
    expect(parts([picture, picture], 'Notes', html)).toEqual([
      ['image.png', 'image.png'],
      true,
    ])
  })

  it('leaves a paste without files alone', () => {
    expect(parts([], 'words', '<p>words</p>')).toEqual([[], true])
    expect(pastedParts(null)).toEqual({ files: [], text: true })
  })
})
