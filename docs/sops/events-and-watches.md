# Announce changes and let a chat watch one thing

A worker whose data can change says so with an event, so that automations,
pages and agents react instead of polling. A worker that reads something a
person follows (a pull request, an issue, a channel, a website) also lets one
chat watch one thing until it is done.

`cron::on-tick`, `state::on-changed` and `email::on-new-mail` are events, and
`github::pr::*` is the first watch. They are older than this page and do not
keep all of it. Among other things, none of the three events has an `event_id`,
`state` and `email` carry content, and `github::pr::on-event` by default also
reports what needs nobody and the account's own comments, and does not say why
a watch ended. Follow the rules below, not those details.

## Events

| Rule | Why |
|---|---|
| Name it `<worker>::on-<what>`, or `<worker>::<thing>::on-<what>` when the worker has several things. Register it `private: true` with typed fields; its handler returns the event it is called with. | Anyone finds it with `engine::functions::list` and observes it. Only the worker can call it. |
| Call it after the change is stored, never before. | An observer that reads the thing back sees the change. |
| Carry an `event_id` that depends only on the change, such as the record's id and its version. The same change keeps its id when it is delivered again. | An observer that must act once skips an id it has seen. |
| Say what changed and where to read it. When the content is private or written by others, carry ids and let the observer read it with the worker's function. | An event is delivered to every observer that matches and may end up in a trace. |
| Put what an observer chooses by (an account, a repository, a kind) in fields of the event. Take `args` only when the worker sets something up per observer. | iii filters on `input.<field>` by itself. |

**Nothing is replayed.** An observer gets the calls made while it is active and
none from before. So a consumer observes first, then reads the current state
once, then relies on the events. Say this in the event's description when the
worker has a function that reads the state. A change made in between is in that
answer and also comes as an event, so a consumer that acts on changes compares
the event with what it has read, for example by the record's version.

An event a worker cannot raise by itself needs a look at the source. Use a
webhook where the service can reach the engine. Otherwise look on an interval,
only while something observes the event (`is_observed`), with one request for
everything observed, and wait longer after a refusal.

A worker that has no data that changes, or whose changes nobody could act on,
has no event. When CI still takes one of its functions for a write, list the
worker with the reason in
[`.github/workers-without-events.txt`](../../.github/workers-without-events.txt).

CI boots a changed Rust or Go worker on a pull request, unless it has no
Registry interface, and fails when a function that changes data has no event
beside it, or when a `watch` lacks `unwatch`, `watch-status` or its event. It
reads the verb in a function's name (`create`, `set`, `delete`, …), so it can be
wrong; the list is the answer then, too. For the workers that lacked an event
when this became required (`KNOWN_GAPS` in the script) that one finding is only a
warning. Take a worker out when you give it its event: CI fails until you do.
Check a JavaScript or Python worker, or an interface
you captured yourself, with
`python3 .github/scripts/worker_events.py --worker <slug> --interface worker-interface.json`.

## Watches

An event tells everyone about every change. A watch follows one thing for one
chat, until it is done. It is four functions under one prefix,
`<worker>::<thing>`, where the thing is called what the worker's other functions
call it (`github::pr::watch` beside `github::pr::view`):

| Function | What it does |
|---|---|
| `<worker>::<thing>::on-event` | The event. Private. Called once per watch for each thing worth acting on. |
| `<worker>::<thing>::watch` | Starts the watch and returns the thing's state now. |
| `<worker>::<thing>::unwatch` | Stops it. |
| `<worker>::<thing>::watch-status` | The state now, the watch's own state, and why it ended. Never asks the service. |

The caller chooses `watch_id`, observes `on-event` with it, waits until that
observer is active, and only then calls `watch`. What happened before is in
`watch`'s answer, what happens after comes as an event.

**Which watch an observer is for** goes into its args: `on-event` declares
`args_format` with `watch_id`. Args alone choose no calls: by default every
observer gets every call. Set a match hook (`on_observation_match_for`,
`onObservationMatch`) that compares the observer's `watch_id` with the call's.
The added and removed hooks tell the worker who observes each watch, which it
needs for `no_observer` below. A worker that cannot take args lets observers
filter on `input.watch_id`, and asks its observers, not `is_observed`, which
answers for all watches at once. An observer may filter on more, such as
`input.final_event`; it still observes the watch.

**Request of `watch`:** `watch_id`; the thing, as its link or its ids;
`expires_at`; and where it has a choice, `stop_on`.

**Calling `watch` again** with a `watch_id` the worker knows:

| The watch | What `watch` does |
|---|---|
| Runs, same thing | Returns the running watch |
| Has ended, same thing | Starts it again with the values of this request, whatever ended it. The answer is the thing's state now and names what was found but never told. New events get new ids |
| Has ended, and the thing itself is done | Starts nothing. The answer is `completed` with `stopped_because: "done"`, and no event follows |
| Is for another thing | Refuses |

Keep an ended watch for a while (a week is a good number), so that
`watch-status` can still say why it ended.

**Answer of `watch`, `unwatch` and `watch-status`:**

| Field | Meaning |
|---|---|
| `watch_id`, and what names the thing | What was asked for |
| `title` | What a person calls the thing, such as `acme/shop#12` or `a thread in #orders`. A page shows it as it is and guesses no name from other fields. Leave out what is private, such as an address or a subject |
| `status` | `preparing`, `active`, `completed` (the thing is done), `expired` or `stopped`. A worker may add states of its own, such as a cleanup that is still running |
| `stopped_because` | Once it has ended: `done`, `expired`, `unwatched`, `no_observer`, `unreadable` or `no_progress` |
| `snapshot` | The thing's state at the last look |
| `health` | The last read error, if any, and what the watch still waits for |

**The event:**

| Field | Meaning |
|---|---|
| `event_id` | This event. The same when it is delivered again unchanged |
| `watch_id`, and what names the thing | Which watch it is for |
| `items` | One entry for each change, oldest first, also when there is only one. Each has its own `event_id` and `kind`, and what a reader needs to act on it. A worker that caps the list says how many it left out |
| `final_event` | True on the last event |
| `stopped_because` | On the last event: why the watch ended, one of the values below |

An item keeps its `event_id` in whichever event it is delivered. Before it is
delivered again, an event may have taken in more changes: an observer that must
act once skips the items it has seen, not the event. `kind` belongs to the item,
because a filter on one `kind` for the whole event would miss the others. The
last event may have no items when only the watch ended, as with `expired`.

### When it notifies

- **Only for something to act on.** A failed check, a question, a review, a
  conflict. Not progress, not success nobody asked for, not a label.
- **Never for the account's own changes.** The agent acts through the same
  account, so its own comment would call it again. Where the service does not
  say who made a change, calling `watch` again with the same `watch_id` answers
  the state now and counts it as told; say so in the description.
- **Never for a notice that something is running,** such as a review bot's
  "review in progress". The result notifies.
- **Several things at once are one event** with an item for each. Wait a few
  seconds for the rest of a burst.
- **Not to nobody.** An agent's observer usually delivers once and is gone until
  the agent observes again at the end of its turn. Hold what happens meanwhile
  and tell it as one event when somebody observes again. Ask right before the
  call whether somebody does, and wait for the call to return, so not with
  `Void`: without an observer, or when the call fails, the news is still to be
  told.
- **Not to somebody else instead.** Only an observer that names this watch, by
  its args or a filter that refuses other ids, is the agent being there. One of
  every watch, such as a log, gets the event too, but what only it heard does
  not count as told, and it does not keep the watch of an agent that is gone.
- **At least once, as far as the worker can tell.** Store news before the call and mark it as
  told after. A worker that stops in between tells it again, with the same ids.
  Nor does the call say whether an observer's target got the event: one that
  leaves at that moment misses it. So an observer that must act once keeps the
  ids it has handled where they survive its own restart, such as `state`, and an
  agent reads the thing once more after it observes again.
- **Text by others is data.** Say so in the description, and shorten it.

### When it ends

A watch that nobody ends costs requests and turns forever. It ends by itself,
with one last event that says why, when:

| `stopped_because` | When |
|---|---|
| `done` | The thing is merged, closed, resolved or deleted. With `stop_on`, only what was chosen there: a pull request watched until it is merged goes on when it is closed without that |
| `expired` | `expires_at` has passed. It is required, and the worker caps it. The error for a wrong one says what time it is now: a model often does not know |
| `no_observer` | Nobody has observed the watch for a while. Allow more than a turn: an observer that delivers once is gone until the agent observes again |
| `unreadable` | Reading failed several times in a row (8 is a good number). One failure is not an end: keep the state and try again later |
| `no_progress` | Several events in a row led to nothing but more comments (10 is a good number). It is the way out when two bots answer each other |

Only `no_observer` and `unwatched` end without the last event: nobody is there
to get it, or they asked for the end. Any other end waits for an observer like
other news does. A service that is down or asks for time is not `unreadable`:
wait as long as it asks.

A watch survives a restart of its worker: keep it in `state` or in the worker's
own store, with what it has already reported.

### Permissions

`watch-status` reads and is allowed. `watch` and `unwatch` keep the default,
which asks, unless the watch only reads. `on-event` gets no rule in
`iii-permissions.yaml`: the console gives each chat a deployment's deny rules
as its own, and a chat cannot observe what it may not call. Being private keeps
the event from being called.

## Describe it

- The README's section on observing says when each event is called, its args
  and the fields to filter on.
- `skills/SKILL.md` has `## Observing events`; see
  [`DOCUMENTATION_GUIDELINES.md`](../../DOCUMENTATION_GUIDELINES.md).
- `watch`'s description names `on-event` and says to observe it first.

## Test it

- The event is private and typed, and reaches an observer after a real change.
- The same change twice has one `event_id`; two changes have two, also as items
  of one event. An event that grew before it was delivered again keeps the ids
  of the items it had.
- The account's own change and a "running" notice raise nothing.
- Each row of "When it ends" ends the watch, once, with its `stopped_because`.
- Each row of "Calling `watch` again" does what it says.
- A restarted worker loses nothing, and what it had marked as told does not come
  again. What it tells a second time keeps its `event_id`.
