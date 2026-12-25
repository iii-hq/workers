#!/bin/sh
# Redis behind a relay that writes a field of the key right after each WATCH.
# The write goes on the same connection, so Redis always has it before the EXEC:
# each EXEC finds a changed key, at any speed of the machine.
if [ "$1" != relay ]; then
  redis-server --port 0 --unixsocket /run/redis.sock --save '' --daemonize yes
  until redis-cli -s /run/redis.sock ping; do sleep 0.1; done
  exec nc -lk -p 6379 -e sh "$0" relay
fi

# A WATCH of one key is five lines: *2, $5, WATCH, the length of the key, the key.
awk '
  { printf "%s\n", $0 }
  after && !--after { sub(/\r$/, ""); printf "CLIENT REPLY SKIP\r\nHSET %s other-writer 1\r\n", $0 }
  $0 == "WATCH\r" { after = 2 }
  { fflush() }
' | nc local:/run/redis.sock
