# queue: what iii lacks

## 2. An event whose whole input is any JSON

What is published is the whole input of the target. That works with `call("queue::on-message", message) with { through: id }`. Only
the schema of `queue::on-message` still says `{ message }`. Wanted: `export event on_message(all message: Json)`, as functions have it.
`check` refuses `all` at an event.

## 5. A place that follows its setting

`folder(setting ..)` and `tcp(setting ..)` are decided when the worker starts. The original changes its store or its Redis
while it runs. Meanwhile: at the next start.

## 6. RabbitMQ

The original speaks AMQP 0-9-1 with about 5,000 lines of its own on top of a library: quorum queues, delayed retries, dead
letters, priorities, and giving jobs back for another worker. The language has all that it needs for it. It is work, not a gap,
and somebody has to decide whether it is wanted.
