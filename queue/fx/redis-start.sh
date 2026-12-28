#!/bin/sh
# Redis for the run `redis`, and another program that uses the same server.
# The worker can use the channels fx.t, fx.relay and fx.fail only.
redis-server --save "" --protected-mode no \
  --user default on nopass '~*' resetchannels '&fx.t' '&fx.relay' '&fx.fail' '+@all' &
until redis-cli ping; do sleep 0.1; done

# What the worker does not write itself: no JSON, no UTF-8, no envelope, a trace.
texts() {
  redis-cli publish fx.t 'not JSON'
  printf '\377' | redis-cli -x publish fx.t
  redis-cli publish fx.t '{"n":2}'
  redis-cli publish fx.t '{"__trace":{"traceparent":"00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01","baggage":"fx=1"},"data":{"n":3}}'
}
# A message on fx.relay says what to do.
while :; do
  redis-cli subscribe fx.relay | while read -r line; do
    case $line in
      *'"data":"texts"'*) texts ;;
      *'"data":"close"'*) redis-cli client kill type pubsub ;;
    esac
  done
done
