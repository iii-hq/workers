/** What the bundle that ships is built with: build.mjs writes it, and test/shipped.test.ts opens the same one. */
export const SHIPS = {
  ns: 'iii-cloud',
  // 644 KiB: every project, its deploys, its logs and the inside of each environment are one app, twice the usual
  // limit. The iii app takes 1 MiB; at 303 KiB a new version compiles once and then evaluates in 3 to 4 ms.
  failBytes: 659_456,
  // The other tests look for these: they build a bundle of their own, with every tag (test/global-setup.ts). Of ours,
  // those whose tag goes to a Text, a Row, a Column or an EmptyState and nowhere else; one that is pressed keeps it.
  dropTestTags: [
    ...['Big', 'Centered', 'Dated', 'DayRow', 'Deeds', 'Figure', 'Footed', 'Ink', 'Line'],
    ...['NoneOr', 'Part', 'Refused', 'Small', 'Strip', 'Unread', 'Until'],
  ],
  shortChildren: true,
  dropUnusedTypes: true,
  shareStrings: true,
  // `files` are those of a deploy here, and `pick` is a choice in a list: nobody is asked for a file.
  dropFiles: true,
}
