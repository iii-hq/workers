import { describe, expect, it } from 'vitest'
import { isPhoneNumber, spoken, tooltip } from '../src/identity'

describe('a phone number', () => {
  it('is known however WhatsApp writes it', () => {
    for (const text of [
      '+15551234567',
      '15551234567',
      '+1 (555) 123-4567',
      '(555) 123-4567',
      '+1 555.123.4567',
      '+1\u2011555\u2011123\u20114567',
      '+1 555\u2013123\u20134567',
      '+43 664/1234567',
      '(+1) 555 123 4567',
      '~+1 555 123 4567',
      '+1\u00a0555\u00a0123\u00a04567',
      '\u202a+1 555 123 4567\u202c',
      '15551234567@s.whatsapp.net',
      '15551234567:12@s.whatsapp.net',
      '15551234567-1600000000@g.us',
    ])
      expect(isPhoneNumber(text), text).toBe(true)
  })

  it('is not a name, a date or the ID of a new group', () => {
    for (const text of ['Ana Lopez', 'Class of 2026', '2026', '2024-2025', '2024 2025', '2026-12-24', '24.12.2026', '24/12/2026', '120363021234567890@g.us', '98765432101234@lid', ''])
      expect(isPhoneNumber(text), text).toBe(false)
  })

  it('is in no tooltip and no spoken name', () => {
    expect(tooltip('+15551234567')).toBeUndefined()
    expect(spoken('+15551234567')).toBe('a phone number')
    expect(tooltip('Ana Lopez')).toBe('Ana Lopez')
    expect(spoken('Ana Lopez')).toBe('Ana Lopez')
  })
})
