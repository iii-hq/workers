/**
 * What the pages offer already and the worker does not answer yet, because it is made in another part of this round:
 * true turns the entry on. Once all of them are, this file goes.
 */
export const READY = {
  /** `saved::set {message, on}` */
  saved: false,
  /** `reminder::add {message, at}` and `reminder::done {id, remove}` */
  reminders: false,
}
