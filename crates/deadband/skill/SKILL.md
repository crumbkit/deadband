---
name: deadband
description: Run builds, tests and other heavy jobs through deadband so a busy machine stays usable. Use when starting a build, a test suite or any job that uses many cores.
---

# Running heavy jobs through deadband

deadband starts a heavy job when the machine has CPU, memory and disk
headroom and queues it in FIFO order when it does not.

```sh
deadband status
deadband run --label <LABEL> -- cargo test
deadband run --try -- cargo test
deadband run --now -- cargo test
```

On macOS with Homebrew, start the background daemon with
`brew services start deadband`.

Start every build, test suite and other heavy job through `deadband run`.
When deadband holds a job, wait for it, or push and let CI test. Use
`--try` when a caller wants an immediate exit 75 (`EX_TEMPFAIL`) instead of
waiting in the queue. Keep to the queue, and use `--now` only when a person
asks for it. Never set `DEADBAND_BYPASS`.
