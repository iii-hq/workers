#!/bin/sh
# Start of the broker of an fx check. It listens on the loopback only, until it has the queues, the
# users and the messages that are there before the worker comes: messages of other publishers and
# dead letters of earlier days. Then it opens its port for the worker.
set -e
# As the user of the server: a cookie file of root stops it.
ctl() { HOME=/var/lib/rabbitmq su-exec rabbitmq rabbitmqctl "$@"; }
RABBITMQ_NODE_IP_ADDRESS=127.0.0.1 RABBITMQ_NODE_PORT=5670 docker-entrypoint.sh rabbitmq-server &
broker=$!
# The node is not in epmd at once: `await_startup` fails until it is.
tries=60
until ctl await_startup >/dev/null 2>&1; do
  tries=$((tries - 1))
  [ "$tries" -gt 0 ] || { ctl await_startup; exit 1; }
  sleep 1
done
post() {
  wget -q -O /dev/null --header 'Authorization: Basic Z3Vlc3Q6Z3Vlc3Q=' --header 'Content-Type: application/json' \
    "http://127.0.0.1:15672/api/$1" "$2"
}
[ ! -e /fx/definitions.json ] || post definitions --post-data="$(cat /fx/definitions.json)"
[ ! -e /fx/messages.jsonl ] || while IFS= read -r message; do
  post exchanges/%2F/amq.default/publish --post-data="$message"
done < /fx/messages.jsonl
# Limits of queues that have more already.
[ ! -e /fx/later.json ] || post definitions --post-data="$(cat /fx/later.json)"
# What happens in the broker while the worker runs.
[ ! -e /fx/events.erl ] || ctl eval "$(cat /fx/events.erl)"
ctl eval 'rabbit_networking:start_tcp_listener({"0.0.0.0", 5672}, 10).'
wait "$broker"
