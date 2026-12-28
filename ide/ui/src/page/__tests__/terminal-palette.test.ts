import { describe, expect, it } from 'vitest'
import { isLightColor, terminalAnsiPalette } from '../terminal-palette'

describe('the 16 colours of a terminal', () => {
  it('go by the page, however its colour is written', () => {
    for (const light of ['#fff', '#fafafa', 'rgb(255, 255, 255)', 'oklch(1 0 0)', 'oklch(97% 0.01 157.1)']) {
      expect(isLightColor(light), light).toBe(true)
    }
    for (const dark of ['#111111', 'rgb(20 20 20)', 'oklch(0.145 0 0)', 'oklch(0.2609 0.0215 162.75)', 'oklch(26% 0 0)', '']) {
      expect(isLightColor(dark), dark).toBe(false)
    }
    expect(terminalAnsiPalette('oklch(0.9724 0.0055 157.15)').yellow).toBe('#7d4e00')
    expect(terminalAnsiPalette('oklch(0.2609 0.0215 162.75)').yellow).toBe('#d29922')
  })
})
