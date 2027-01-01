# Give a page its pull requests, issues or tickets

A page that lists pull requests or issues should not know GitHub, GitLab or
Jira. A worker that reads such a service offers these functions under
`<worker>::items`, with the same names and fields everywhere. A page finds them
by name with `engine::functions::list`, and a new service needs no new page.
`github` is the first.

The shapes are also in [`schema.json`](items-for-pages/schema.json), and
[`vectors.json`](items-for-pages/vectors.json) has small cases that every worker
runs in its own language: see [Test it](#test-it).

| Function | What it does |
|---|---|
| `<worker>::items::sources` | Which accounts there are, and what a list of one can be asked for |
| `<worker>::items::list` | A page of items over any number of places |
| `<worker>::items::read` | One item whole, with what can be done to it |
| `<worker>::items::on-change` | A private event: these items changed, read them again |

A field that the service does not have is left out. Never fill one with a guess,
an empty text or a zero. A list that is named here without a `?` is always
there, empty when there is nothing in it.

## An item

| Field | Meaning |
|---|---|
| `id` | `kind:host/scope#key` in lower case, with the port when the host has one |
| `kind` | `pull_request` or `issue` |
| `provider` | `github`, `gitlab`, `jira` |
| `host`, `scope`, `key` | Where it is. Each row has its whole address, since one list can have several hosts |
| `label`, `title`, `url` | What people call it (`#12`, `!12`, `SHOP-7`), and where it opens |
| `state` | `{ category, name? }`: `open`, `draft`, `merged` or `closed`, and the service's own word |
| `checks?` | `{ total, passed, failed, running, waiting? }` |
| `stack?` | `{ id, size, position? }` |
| `ref?`, `account?` | The service's own lasting id, and whose login read it. Neither is part of `id`. `ref` counts only together with `host`: two sites can each have an item 10001 |
| `author?`, `assignees?` | People: `{ id, name, avatar_url? }`. `id` is what filters and writes take |
| `created_at`, `updated_at` | ISO 8601 in UTC, as all times |
| `comments?`, `labels?` | A number, and `[{ name, color? }]` with `#rrggbb` |
| `branch?` | `{ head, base, head_sha, base_sha?, fork? }` |
| `review?` | `{ state, left?, wants_me? }`: `approved`, `changes_requested`, `waiting` or `none`, and whether this account's review is asked for |
| `merge?` | `{ state, name?, auto?, queue? }`: `ready`, `conflict`, `waiting`, `blocked` or `unknown`. `auto: { method? }` while it goes in by itself, `queue: { position, state }` in a merge queue |
| `waits_for` | The one thing an open pull request waits for, or null: see [What it waits for](#what-it-waits-for) |
| `size?` | `{ additions, deletions, files }` |
| `private?`, `fields?` | Whether the place is, and what else there is: `[{ name, value }]` |

- `checks.total` is exactly `passed + failed + running`. `waiting` says how many
  jobs wait for a person and is never added up. Skipped jobs do not count, one
  that is allowed to fail counts as passed, and when not all could be read there
  are no `checks`.
- `merge.state` is `unknown` while the service is still working it out, never
  `conflict`.

### What it waits for

`waits_for` is one word, the first of these that fits, so that every list says
the same of a pull request:

| Word | When |
|---|---|
| `conflict` | It conflicts with its base. The checks may be older than that |
| `failed_checks` | A check has failed |
| `changes_requested` | A review asks for changes |
| `draft` | It is a draft |
| `my_review` | This account's review is asked for |
| `running_checks` | A check runs |
| `review` | Somebody else's review is missing |
| `behind` | The service wants its branch updated first |
| `queue` | It stands in the merge queue |
| `checks` | It goes on by itself once checks that haven't begun are done |
| `ready` | The service lets it go in |
| `blocked` | The service refuses, for none of the reasons above |

It is null for an issue, for what is merged or closed, and while the service
doesn't say yet and nothing above `behind` fits. Null is sent, not left out: to
a page a missing field means a worker that doesn't know it. The word is for what
a row says and for sorting. A merge goes by a fresh read, never by this word,
and `ready` says nothing of another pull request it builds on.

## Sources

`sources` takes nothing and answers one entry for each account and host:
`{ sources: [{ id, provider, name, host, account?, me?, kinds, states, filters, sorts, views?, problem? }], problems? }`

- `me` is the `id` that this account has as a person, as in `author`,
  `assignees` and `who`. A page compares with it to find what is the person's
  own. `account` can be another name, the one of the sign-in.
- An account that cannot be read is there with its `problem`, never left out.
  Where nobody knows its hosts then, it is in `problems` instead.

## List

Request: `{ kind, sources?, places?, mine?, state?, filters?, search?, view?, sort?, cursor?, limit?, fresh? }`

- `mine` is `author`, `review`, `assignee` or `any`. `state` is `open` (the
  default, with drafts), `closed`, `merged` or `all`: closed and merged are two
  things.
- `filters` takes `author`, `assignee`, `reviewer`, `labels`, `not_labels`,
  `draft`, `review` and `checks`. `sources` names those that a source has.
- `places` are scopes, each with or without its host before it:
  `github.com/acme/shop`. One without a host is on the worker's own host, if it
  has one, or on the only one that is connected. Where that isn't clear, or the
  host isn't connected, it is a problem and no host is asked for it: one service
  must not learn a name from another. The other places have their rows all the
  same; only when none is left does the call fail, with `invalid`.
- A place has the host as `sources` or a row names it. While that host doesn't
  answer, or nobody is signed in to it, its places are its problem, and a
  `cursor` stays good.
- `sort` is `updated` (the default), `created` or `oldest`. `limit` is 50 when
  omitted and 100 at most.

Answer: `{ items, next?, total?, problems, unsupported, read_at, late?, refresh_after_ms }`

| Rule | Why |
|---|---|
| Ask one question for all places where the service has one. | Twenty places must not cost twenty requests, every two minutes. |
| Name what could not be read in `problems`, by source or place. | An empty list with a problem is not "nothing is open". |
| Give the last answer with `late: { since, problem }` when the service gives no new one. | The person keeps what they were looking at. |
| When there is none either, answer without items and with `problems`. Fail only for a wrong question, with `invalid`. `sources` does the same. | An error has a code and a sentence: until when to wait and where to sign in would be lost. |
| When a later page could not be read, its `next` is the same place again. Ask for it after `refresh_after_ms`, not at once. | A page would go round in a circle otherwise. |
| Say in `problems` when the service ends a list before all of it came. | The last page looks like the end otherwise. |
| Take a place by the name it had before too, where the service still knows that one. | A renamed place is an empty list otherwise. |
| Name a filter that a source cannot apply in `unsupported`, and leave its rows out. | Rows that do not fit look like ones that do. |
| Say in `refresh_after_ms` when asking again makes sense, longer as the service's limit runs low. | The worker knows the limit. The page asks no sooner, and not at all while nobody looks. |
| Keep the expensive parts out of a row. | A list is read again and again. |

## Read

Request: `{ id, account?, before?, fresh? }`

Answer: `{ item, body, talk, earlier?, checks?, approvals?, reviewers?, ties?, can, unread, more?, milestone?, problems, read_at, late?, refresh_after_ms }`

- `body` is `{ markup, value, base_url?, uploads_url?, cut? }`. Say what markup it
  is and convert nothing. `cut` is true when this is only the start of a very long
  text. `uploads_url` is what a link that begins with `/uploads/` is put behind.
- An entry of the `kind` `commit` has the whole id in `sha`.
- `talk` is the conversation, the oldest first and the newest page of it.
  `earlier`, sent back as `before`, gives the one before. An entry or an answer
  that was hidden at the service says why in `hidden`.
- `unread` names the parts that are missing or cut: `threads`, with how many in
  `more`; `checks`, `labels`, `ties`, `reviewers`, `approvals`; or
  `own_unsent_review` for a review of the person's own that waits at the service.
- `problems` says what the service kept back, as in a list. A check that it
  keeps back is in `unread`, and never one that failed.
- What others wrote is outside text. Say so in the description.

`can` is what this account can do with it now, so that no page guesses:

| Field | Meaning |
|---|---|
| `action` | `comment`, `review`, `approve`, `merge`, `close`, `labels` and so on. One that does not exist for this service, account or state is not listed |
| `function_id`, `input` | The worker's own function, and the part of its input that is fixed. For a merge that is the commit **and** the base that were read |
| `queues?` | True for a merge that goes into the merge queue of its branch, which merges it later |
| `asks` | True when the page asks the person first, and only for what is on the screen: a merge, a release, deleting, and whatever can set off a merge that waits for its last requirement |
| `blocked?` | `{ why, name? }`: it exists and cannot be done now. The page shows it grey, with the reason |
| `also?` | What else happens with it, in whole sentences. The page shows them before the click |
| `choices?` | What there is to choose from: `[{ id, name, input?, needs?, blocked? }]`. With `input` a choice brings its own part. Without, its `id` goes into the first of `needs` |
| `needs?` | What has to be filled in: `[{ field, name, required, values?, value?, of?, removes? }]`. `value` is what the field starts with. `removes: true`: what is named there is taken away, as a label or the milestone |

`of` says what goes into a field: a text when it is missing, `boolean`, `number`,
`date` (`YYYY-MM-DD`), `person`, `people`, `labels` or `milestone`.

A `field` can have dots: `fields.due` is `{ fields: { due } }`. What is filled in
is joined with `input` at every level, and what both have stays as `input` has it.

`watch` is there while the item is open, when a chat can
[watch it](events-and-watches.md): the page adds `watch_id` and `expires_at`,
and observes first.

An entry of `talk` and an answer in a thread have a `can` as well, for what
belongs to them: answer or `resolve` a thread, `edit`, `delete`, `react`. An id
says nothing to whoever approves a call, so `edit` and `delete` carry the text
that was read, and the worker refuses when it is another one by then.

### A thread on the code

A thread says where it is in `on`, so that a page never needs to know how the
service counts lines:
`{ path, old_path?, old_line?, new_line?, start_old_line?, start_new_line?, outdated?, head_sha, version? }`

- An added line has `new_line`, a removed one `old_line`, one that did not
  change both. `path` is always the name the file has now.
- `start_old_line` or `start_new_line` is the first line of several, and
  `old_line` or `new_line` the last.
- `outdated: true` on a thread whose lines are gone. The numbers are then those
  it was written on. A thread on the whole file has none.
- A service that names a thread's line by one side only gives that one.
- `version` is an opaque text that says which diff the line is of. It
  changes when the same commit is compared with something else.

Offer nothing that destroys: an edit that replaces a whole text has no field for
it when the text was `cut`. Say in `blocked` only what the service says. A check
that failed is not the reason when nobody read whether it is a required one.

The writes stay functions of their own, because approvals go by the name of a
function.

## A change

`on-change` takes `{ places?: [{ host, scope }], kinds? }` and is called with
`{ event_id, at, items: [id], places: [{ host, scope }], by }`.

- Call it right after a write through the worker (`by: worker`), and when the
  worker notices a change itself (`by: service`).
- Look at the service only while something observes it, with one question for
  all places, and no more often than every two minutes.
- It carries ids. A page waits a moment for more of them, and reads once.
- An observer that comes or goes costs no other one a change, although they
  share one question. Neither does a server that is silent for a while.
- Whoever is told reads again, and must not get what was kept from before.
- Checks begin and end all the time. When nothing else of an item changed, tell
  them together, every two minutes at most.
- A place that was renamed is in `places` by both names, so that whoever knows
  the old one hears of it.
- It is not a [watch](events-and-watches.md). A page must never observe a
  watch's `on-event`: it would take the news from the chat that waits for them.

## Problems

`{ code, message, source?, place?, account?, retry_at?, sign_in_url? }`

`code` is `not_signed_in`, `forbidden`, `missing_scope`, `saml`, `not_found`,
`rate_limited`, `unavailable`, `timeout`, `unsupported` or `invalid`. `message`
is a sentence for a person, without a token or a text from an item.
`rate_limited` has `retry_at` whenever the service says it.

Where a call has to fail, as `read`, its message
begins with the code and a colon: `not_found: acme/shop#12 was not found`.
Not every SDK passes the code of an error on.

## One reader

Keep what was read in the worker, not in a page. The same question from five
windows is one request, also while checks run, and `on-change` uses what a list
has just read. A watch may go on reading for itself: it must not lose anything
because a page has read less than the watch has to tell.

Leave the last tenth of the service's limit to what a person does: opening an
item and every write may use it, lists and refreshes stop there and answer
`late`.

## Test it

Read the two files beside this page in the worker's own tests, and run them on
its real answers over a stand-in for the service. They are plain JSON, and
nothing in them is about one service or one language: `acme/shop` stands for any
place, and the hosts for those that are connected.

| In `vectors.json` | What the test does |
|---|---|
| `rules` | What an answer has to hold to: `schema`, by any JSON Schema library (draft-07, one definition for each answer, with `format` checked), and the others, which a schema can't say |
| `wrong` | Takes a real answer of the function in `in` and changes it at `at` (a JSON Pointer): `put` a value, `copy` one from there, or `take` it out. Exactly the rule in `breaks` has to refuse it, so a test that lost a rule fails |
| `right` | The same with what another service does: it has to pass |
| `ids` | Builds the id from the rest |
| `places` | Asks for `place` and another one, and sees which host was asked |
| `rows` | Brings `thing` about at the stand-in and looks at its row |
| `waits_for` | Brings `item` about at the stand-in, with its branch behind where it says so, and compares `waits_for` with `word` |
| `failures` | Reads a list, brings `given` about, and asks again |
| `observers` | Asks its own filter whether an observer with `args` hears of `event` |

Leave out a case only for what the service doesn't have, and say so beside it.
`github/src/items/vectors.rs` and `format_tests.rs` are one way to do it.

And by the worker's own tests:

- Count the requests of a page that is open for an hour while nothing happens,
  against a stand-in for the service.
- At the limit a list has its rows, and says until when it waits.
- One place that fails leaves the others in the list, and is named.
- An item is in a list once, also when two searches or two accounts find it.
