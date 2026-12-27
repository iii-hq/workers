---
name: chat-commands
description: Give a worker a command of its own in the chat's `/` menu, such as /standup or /ticket, that puts text into the composer or shows a line in the chat.
---

# Chat commands

A worker adds a command to the chat's `/` menu by describing it on a function
it registers. There is no list to register with: the menu shows the command
while the worker runs, in every harness, and drops it when the worker stops.

Use one when a person wants to start something from the chat by name. For a
record they want to point at, make a mention instead (`ade/mentions`); for
instructions an agent follows, write a skill.

## The function

It is called when the person sends the command, with what they wrote after it:

```json
{ "text": "Friday", "session_id": "s_…" }
```

`text` is `""` when nothing was written after the command. `session_id` is the
chat's, also of a new one: until its first message is sent, no worker knows a
session of that id.

It answers within 60 seconds with either field, both, or neither:

```json
{ "insert": "Summarise what changed since Monday …", "notice": "3 tickets found" }
```

- `insert` goes into the composer: a prompt for the agent, or a finished text,
  whichever the person asked the command for. The person reads it, changes it
  and sends it; a command never sends a message by itself. At most 20,000
  characters; a longer one is refused and the person is told, as is an answer
  of another shape. Blank is the same as left out.
- `notice` is one line in the chat. It is shown as text, never as Markdown or
  HTML, cut at 1,000 characters, and the agent doesn't see it.
- An error gives the person their words back, with the error's message. Throw
  one for what they can put right, such as a day you don't know. That there is
  nothing to show is no error but a `notice`.

The call carries the person's rights, like a click on your worker's page. Check
what `text` asks for as you would there, and never take it as an order to run.

## The descriptor

Register it as `metadata.command`. The function's id is yours to choose;
`<worker>::command::<name>` is a good one:

```json
{
  "internal": true,
  "command": {
    "name": "standup",
    "description": "Write a standup from this week's tickets",
    "hint": "a day"
  }
}
```

- `name`: lowercase letters, digits and `-`, starting with a letter, at most 40
  characters. Another worker, iii or the chat's agent can have the same name:
  then yours is written `/<worker>:<name>`. So it is while the agent's own
  commands are unknown. `goal` is always the agent's, and so is a full name
  that the agent has as well.
- `<worker>` is the name your worker registers with. If that can't be typed, as
  the SDK's default of computer and process number, it is the function id's first
  part.
- `description`: one line of at most 200 characters that says what happens.
- `hint`: what to write after the command, if anything.

A command whose `name` breaks the rule isn't offered, nor is one whose worker
can't be typed or is called `skill`, nor two of the same worker with one name. The browser's console says which function
and why, in a line that starts with `[commands]`. A `description` that is too
long is cut, and so is a `hint` of more than 60 characters.

`internal: true` keeps the function out of agents' lists. Leave it out when
agents should be able to call it too.

The schemas are the same for every command, so the engine can tell anybody what
it takes and answers. It doesn't check them. (`as const` is for TypeScript.)

```ts
const COMMAND_REQUEST = {
  type: 'object' as const,
  properties: {
    text: { type: 'string', description: 'What was written after the command' },
    session_id: { type: 'string', description: 'The chat it was sent in' },
  },
  required: ['text', 'session_id'],
}
const COMMAND_RESPONSE = {
  type: 'object' as const,
  properties: {
    insert: { type: 'string', maxLength: 20000, description: 'Goes into the composer' },
    notice: { type: 'string', description: 'One line in the chat' },
  },
}

async function standup({ text }: { text: string }) {
  const day = text.trim() || 'this week'
  const tickets = await ticketsOf(day) // throws for a day it doesn't know
  if (tickets.length === 0) return { notice: `No tickets for ${day}.` }
  return { insert: `Write my standup from these tickets:\n${tickets.join('\n')}` }
}

iii.registerFunction('kanban::command::standup', standup, {
  description: "Write a standup from this week's tickets for the chat's /standup command.",
  request_format: COMMAND_REQUEST,
  response_format: COMMAND_RESPONSE,
  metadata: {
    internal: true,
    command: {
      name: 'standup',
      description: "Write a standup from this week's tickets",
      hint: 'a day',
    },
  },
})
```

## Definition of done

- `engine::functions::list { include_internal: true }` lists the function with
  `metadata.command`.
- `engine::functions::info { function_id: "<worker>::command::<name>" }` shows
  both schemas.
- `/` in a chat shows the command with your worker's name, and picking it leaves
  `/standup ` in the composer for the person to go on.
- `iii call --engine <url> <worker>::command::<name> --json '{"text":"","session_id":"s_test"}'`
  answers `insert` or `notice`, and the same call with words it can't use is an
  error that says what to write.
- Sending it alone and with words both answer, and an empty result says so in
  `notice` instead of doing nothing.
