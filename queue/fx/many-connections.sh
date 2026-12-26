#!/bin/sh
# Makes many-connections.generated.json: the store of a queue with 1,001 jobs that wait. Each job
# tells the worker of another connection, because it forgets some when it knows 1,000. One more job
# fails, and waits ten minutes for its next try. In a queue in order such a job still runs, and the
# next one of its group waits behind it.
cd "$(dirname "$0")" && jq -nc '
  def job($id; $output; $tries; $wait): {
    id: $id, attempts: 0, enqueued_at_ms: 0, payload: {
      function_id: "queue::on-engine-change", data: { output: $output },
      message_id: "m", max_retries: $tries, backoff_ms: $wait } };
  { queues: {
      fxc: [range(1001) | tostring | job(.; { event: "worker_metadata_updated", worker_id: . }; 0; 0)],
      fxi: [job("later"; "no change"; 3; 600000)],
      fxo: ["first", "second" | job(.; "no change"; 3; 600000)] },
    dlqs: {}, stats: {} }' > many-connections.generated.json
