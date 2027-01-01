# deadband

deadband keeps a busy machine usable while many heavy jobs, such as builds
and test runs, compete for it. Each heavy job asks deadband before it
starts. deadband admits the job in FIFO order when the machine has CPU,
memory and disk headroom (on both macOS and Linux) and holds it in a queue
when it does not, stepping down concurrent jobs smoothly as free disk space
drops. Each job runs at nice 5 with a bounded share of the cores; `--try`
exits 75 without waiting when busy, and `--now` starts a job without waiting
while the daemon still counts it.

On macOS, install and start the daemon at login with Homebrew:

```sh
brew install crumbkit/tap/deadband
brew services start deadband
```

If you previously ran `deadband service install`, unload and remove its
launchd plist before starting the Homebrew service:

```sh
launchctl bootout gui/$(id -u)/io.github.crumbkit.deadband
rm ~/Library/LaunchAgents/io.github.crumbkit.deadband.plist
```

[docs/running.md](docs/running.md) says how to install and run it (including
a launchd plist for non-Homebrew setups), and
[docs/architecture.md](docs/architecture.md) describes its modules.

## Usage log

deadband appends one line to a usage log each time it runs. The log is
`usage.jsonl` in deadband's folder of the state directory:
`$XDG_STATE_HOME/deadband/usage.jsonl`, which is
`~/.local/state/deadband/usage.jsonl` on most machines. deadband creates
the folder and the log so that only your account can read them, and nothing
uploads them.

A line records the shape of one run: the command, such as `run`, the names
of the flags typed, the exit code and failure code, how long the run took,
how many bytes it printed, deadband's version, the coding agent that ran it,
if any, trace ids, and keyed hashes of the session and of the whole
argument list. A line never holds an argument's value, a path, a URL or an
error's text, so neither a `--label` nor the command after `deadband run
--` appears in it. The key of the hashes is a file beside the log.

Every `deadband run` adds a line, so the log grows fastest on a machine that
builds a lot. Once the log is larger than 10 MB, the next run keeps its
newest 5 MB and drops the rest.

Set `DEADBAND_USAGE_LOG=off` to turn the usage log off. deadband then
writes no line and creates no folder. Any non-empty value other than `1`,
`on`, `true` or `yes`, in any letter case, turns it off too. An empty value
leaves the log on.

## Licence

deadband is dual-licensed under the Apache License 2.0 and the MIT licence,
at your option.
