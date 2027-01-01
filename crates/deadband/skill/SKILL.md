---
name: deadband
description: Run builds, tests and other heavy jobs through deadband so a busy machine stays usable. Use when starting a build, a test suite or any job that uses many cores.
---

# Running heavy jobs through deadband

deadband starts a heavy job when the machine has CPU and memory headroom and
queues it when it does not.

```sh
deadband status
deadband run --label <LABEL> -- cargo test
deadband run --now -- cargo test
deadband service install
```

Start every build, test suite and other heavy job through `deadband run`.
When deadband holds a job, wait for it, or push and let CI test. Keep to the
queue, and use `--now` only when a person asks for it. Never set
`DEADBAND_BYPASS`.
