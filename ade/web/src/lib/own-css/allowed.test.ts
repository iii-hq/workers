import { describe, expect, it } from 'vitest'
import { isFilledIn, whyNot } from './allowed'

const isAllowed = (property: string, value: string) =>
  whyNot(property, value) === null

describe('what works', () => {
  it.each([
    ['color', 'tomato'],
    ['color', 'rgb(10 20 30 / 0.5)'],
    ['background-color', 'color-mix(in oklab, rgb(1, 2, 3) 10%, white)'],
    ['border-top-color', '#0a0b0c'],
    ['border-inline-start-width', '2px'],
    ['border-block-end-style', 'dashed'],
    ['border-top-left-radius', '12px 50%'],
    ['border-start-start-radius', '1rem'],
    ['outline-offset', '-2px'],
    ['box-shadow', 'rgba(0, 0, 0, 0.2) 0px 4px 12px 0px'],
    ['box-shadow', 'inset 0 0 0 1px red, 0 1px 2px #0003'],
    ['text-shadow', 'none'],
    ['font-family', '"Iosevka Term", monospace'],
    ['font-family', 'Söhne, "游ゴシック"'],
    ['letter-spacing', '0.02em'],
    ['text-underline-offset', '0.2em'],
    ['outline-width', 'initial'],
    ['font-size', '1.25rem'],
    ['font-weight', '650'],
    ['font-variant-caps', 'small-caps'],
    ['letter-spacing', '-0.2px'],
    ['line-height', '1.8'],
    ['text-decoration-line', 'underline'],
  ])('%s: %s', (property, value) => {
    expect(isAllowed(property, value)).toBe(true)
  })
})

describe('what is left out', () => {
  it.each([
    // Moving, hiding, covering, making room.
    ['position', 'fixed'],
    ['display', 'none'],
    ['visibility', 'hidden'],
    ['opacity', '0'],
    ['transform', 'scale(9)'],
    ['margin-top', '-400px'],
    ['height', '0px'],
    ['z-index', '9999'],
    ['filter', 'blur(9px)'],
    ['clip-path', 'inset(0)'],
    ['pointer-events', 'none'],
    ['animation-name', 'spin'],
    ['transition-duration', '9s'],
    ['content', '"Approved"'],
    ['overflow-x', 'hidden'],
    // Pictures and addresses, however they are written.
    ['background-image', 'url("https://stranger.example/a.png")'],
    ['background-image', 'linear-gradient(red, red)'],
    ['border-image-source', 'url(a.png)'],
    ['color', 'url(a.png)'],
    ['color', 'image-set("a.png" 1x)'],
    ['color', 'u\\72l(a.png)'],
    ['cursor', 'url(a.cur), auto'],
    ['list-style-image', 'url(a.png)'],
    // Its own variables would change the console's colours everywhere below.
    ['--background', 'red'],
    ['--color-ink', 'red'],
    // Other ways to a length, and out of the rule.
    ['font-size', 'var(--chat-column)'],
    ['box-shadow', '0 0 0 var(--chat-column) red'],
    ['color', 'var(--chat-column)'],
    ['color', 'env(safe-area-inset-top)'],
    ['color', 'attr(title)'],
    ['color', 'red} body{display:none'],
    ['color', 'red;position:fixed'],
    ['font-family', 'a}b{c'],
    ['color', ''],
  ])('%s: %s', (property, value) => {
    expect(isAllowed(property, value)).toBe(false)
  })
})

describe('sizes stay small enough to cover nothing', () => {
  it.each([
    ['box-shadow', '0 0 0 9999px red'],
    ['box-shadow', '0 -17px red'],
    ['box-shadow', '0 0 1px red, 0 8px 9px red'],
    ['box-shadow', '0 0 0 calc(100vh) red'],
    ['box-shadow', '0 0 2em red'],
    ['text-shadow', '0 100vh red'],
    ['border-top-width', '9px'],
    ['border-top-left-radius', '49px'],
    ['border-top-left-radius', '51%'],
    ['outline-width', '100vw'],
    ['font-size', '41px'],
    ['font-size', '2em'],
    ['font-size', '0px'],
    ['letter-spacing', '-40px'],
    ['line-height', '0'],
    ['line-height', '40px'],
    ['letter-spacing', '2em'],
    ['text-underline-offset', '-9em'],
    ['position', 'initial'],
  ])('%s: %s', (property, value) => {
    expect(isAllowed(property, value)).toBe(false)
  })
})

it('says what a property takes, or that it has no place here', () => {
  expect(whyNot('font-size', '1.1em')).toBe('takes 8 to 40 px, also in rem')
  expect(whyNot('position', 'fixed')).toBe("can't be set here")
})

it('keeps a plain word somebody means, though a shorthand fills it in too', () => {
  expect(isAllowed('font-weight', 'normal')).toBe(true)
  expect(isAllowed('font-style', 'normal')).toBe(true)
  expect(isAllowed('background-color', 'initial')).toBe(true)
})

it('a shorthand is not blamed for what it only fills in', () => {
  expect(isFilledIn('background-image', 'none')).toBe(true)
  expect(isFilledIn('border-image-source', 'initial')).toBe(true)
  expect(isFilledIn('background-image', 'url("a.png")')).toBe(false)
  expect(isFilledIn('position', 'initial')).toBe(false)
})
