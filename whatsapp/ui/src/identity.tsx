import { PrivateText } from '@iii-dev/console-ui/private-text'

/** A phone number as people write it, as WhatsApp's ID of a person, or in the
 *  ID of an old group, which begins with the number of whoever made it. */
const NUMBER = /^~?\(?\+?\(?(?:\d[\s()./-]*){7,15}(?::\d+)?(?:@s\.whatsapp\.net|@c\.us|-?\d+@g\.us)?$/
const NEW_GROUP = /^\d{16,}@g\.us$/
/** `2026-12-24`, `24.12.2026` and `2024-2025` name a day and a season. */
const DATES = /^(?:(?:19|20)\d\d[-./ ]+(?:\d\d?[-./ ]+\d\d?|(?:19|20)\d\d)|\d\d?[-./ ]+\d\d?[-./ ]+(?:19|20)\d\d)$/
/** WhatsApp wraps a number in marks for its direction, which nobody sees, and
 *  writes it with hyphens that don't break. */
const MARKS = /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g
const DASHES = /[\u2010-\u2015\u2212]/g

export function isPhoneNumber(text: string): boolean {
  const plain = text.replace(MARKS, '').replace(DASHES, '-').trim()
  return NUMBER.test(plain) && !NEW_GROUP.test(plain) && !DATES.test(plain)
}

/** Who a chat or a message is from: a name as it is, a phone number covered
 *  until the pointer is on it. `nested`: inside a row that is a button, or in
 *  a part of the page that is read out as it changes. */
export function Identity({ text, nested }: { text: string; nested?: boolean }) {
  return isPhoneNumber(text) ? <PrivateText value={text} what="phone number" nested={nested} /> : text
}

/** For a tooltip, which can't cover anything: a number has none. */
export const tooltip = (text: string) => (isPhoneNumber(text) ? undefined : text)

/** For the name a screen reader gives a control or a list. */
export const spoken = (text: string) => (isPhoneNumber(text) ? 'a phone number' : text)
