import type * as React from 'react'

/**
 * Made-up text in the shape of `value` (its length, `@`, dots and dashes),
 * the same for as long as the page lives.
 */
export declare function madeUpText(value: string): string

export interface PrivateTextProps {
  value: string
  /** What it is, for a screen reader: "email", "IP address". */
  what: string
  /**
   * Inside a button or a link, which can't hold another control: it shows
   * while the pointer is on it and leaves the click to its parent.
   */
  nested?: boolean
  /** A control beside it shows it, for one that is `nested`: a finger and a
   *  keyboard have no pointer to put on it. */
  shown?: boolean
  className?: string
}

/**
 * A personal detail (an account's email, an address, a phone number), covered
 * until the pointer is on it. A tap, a click or Enter keeps it shown until the
 * next one. The real text is only in the page while it shows; in broadcast
 * mode (`<html data-broadcast>`) nothing shows it.
 */
export declare function PrivateText(props: PrivateTextProps): React.ReactElement

/** Where `value` stands in `text` by itself, not inside a longer word; else -1. */
export declare function indexOfWord(text: string, value: string, from?: number): number

export interface PrivateSentenceProps {
  text: string
  /** The details to cover wherever they stand in `text`; empty ones are skipped. */
  values: readonly (string | null | undefined)[]
  what: string
  /** As for `PrivateText`; also in a live region, which would read a button. */
  nested?: boolean
  shown?: boolean
}

/** A sentence with personal details in it, each covered by itself. */
export declare function PrivateSentence(props: PrivateSentenceProps): React.ReactNode

/** A text somebody else wrote, cut before and after each email in it. */
export declare function splitEmails(text: string): { text: string; hidden: boolean }[]

export type PrivateEmailsProps = Pick<PrivateSentenceProps, 'text' | 'nested' | 'shown'>

/** A text somebody else wrote (a commit message, a name), its emails covered. */
export declare function PrivateEmails(props: PrivateEmailsProps): React.ReactNode

/** The same for a tooltip or a control's name, which can't cover anything: "email hidden". */
export declare function withoutEmails(text: string): string
