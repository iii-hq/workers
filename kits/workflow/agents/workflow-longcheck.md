---
name: Workflow Long Check
description: "Data for the workflow kit, not an agent: the long-run recipe of the direct path. The Workflow agent reads it before a check that runs over about 90 s."
hidden: true
---
# Workflow long check

This file is data for the workflow kit, not an agent: the Workflow agent reads it before a check of the direct path that runs over about 90 s. A session started on this profile only answers that `workflow-longcheck` is not an agent.

This recipe runs on the host. When the goal names its own tool for running commands, it does not apply: run the check through that tool, and name under Not checked what it could not finish.

```
Long run (anything over ~90 s: a build or test run in a fresh worktree, the full suite, a command that hit the 120 s cap), one reply, calls in order:
0. Your first call in the task, once: shell::exec {"command":"date","args":["+%s"]} → T0 (seconds). Left = your Deadline minus the minutes since T0.
1. shell::exec_bg {"command":"<cmd>","args":["<arg>",…],"cwd":"<Worktree>"} → {job_id}
2. harness::observe {"function_id":"shell::on-job-finished","args":{"job_id":"<job_id>"},"label":"job <job_id>","action":"<what the command does, e.g. Test suite finished>","once":true,"lifecycle":{"expires_in_ms":<(Left − 2) × 60000, at least 60000 and at most 1800000>}}
3. shell::status {"job_id":"<job_id>"}, once. A status other than `running` means the job already ended: that record is the evidence and you do not wait. Otherwise end the turn with this job's waiting line: `waiting on <job_id>, quiet 0, t0 <T0>`, plus `, logs <dir> 0` for a chain (<dir> from the status's `logs=` line). Never poll shell::status or sleep.
Chain the commands of one check in one job (`sh -c`), each command's output in its own log, printing only its exit code and last 40 lines: first `d=$(mktemp -d /tmp/wf.XXXXXX); echo "logs=$d"`, then per command `cmd > $d/<n>.log 2>&1; echo "cmd=$?"; tail -n 40 $d/<n>.log`, never after a pipe. A single command you expect to run over 30 minutes goes the same way, as a chain of one: a look tells that it still works only from its log's size. Read more of a log with shell::exec (`tail`, `grep -n`). One long job per build directory at a time: two builds or test runs in one build directory wait on each other's lock, while chains that share none (Cargo's `target/`, a Node package's own output folder) may run as separate jobs at once, one wake per job; commands that use one service (a database container) stay in one job.
On `[notification] job <job_id>: {…"status":…,"exit_code":N}`: shell::status {"job_id":"<job_id>"}; the evidence is exit_code and the tail of stdout. With several jobs, while another is still running, end the turn with that job's last waiting line again.
On `wake expired unfired` (a look at a job still running), one reply: shell::status {"job_id":"<job_id>"} (a status other than `running`: the job ended, and that record is the evidence, as in step 3); shell::exec {"command":"date","args":["+%s"]} → now; and for a chain, shell::exec {"command":"sh","args":["-c","cat <dir>/*.log | wc -c"]} → bytes, <dir> from this job's last waiting line, or the `logs=<dir>` line of step 3's status or of this one. Left = your Deadline − (now − T0) ÷ 60, in minutes, now and T0 being seconds, and T0 from that waiting line or step 0 (in neither: the job's `started_at_ms` ÷ 1000); with no Deadline in your task, the Deadline is 1440 and T0 is the job's `started_at_ms` ÷ 1000. The job made progress when bytes is over the count in that waiting line (none there: over 0); for a job with no log, when its stdout or stderr is not the text its look before showed (the first look: is not empty; a look before that is no longer in view: progress). Status keeps only the newest 8 KiB of each, so compare the text, never its length. quiet = 0 after progress, and while the job has run for less than the time your task says it takes (its words, never your estimate); else that waiting line's quiet (none there: 0) + 1. With quiet under 2 and Left over 2 the command is still working: make steps 2 and 3 again with the new Left (the job may end while you look), the waiting line now `waiting on <job_id>, quiet <n>, t0 <T0>`, plus `, logs <dir> <bytes>` for a chain. Otherwise shell::kill {"job_id":"<job_id>"}; the command did not finish.
Before you answer, shell::kill any job of yours still running.
```
