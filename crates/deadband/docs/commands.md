# Commands of `deadband`

This reference is generated from the help of `deadband`. Edit the help in the tool's code, and not this file.

## `deadband`

Keep a busy machine usable while many heavy jobs compete for it

### Commands

- [`deadband status`](#deadband-status): Print the machine's load, free disk space, memory pressure and swap, and the daemon's jobs
- [`deadband run`](#deadband-run): Wait until the daemon admits a job, then run it
- [`deadband daemon`](#deadband-daemon): Run the daemon that admits jobs, in the foreground
- [`deadband service`](#deadband-service): Install or uninstall the launchd agent that runs the daemon at login
- [`deadband top`](#deadband-top): Show the last ten minutes of jobs, load and holds in the terminal
- [`deadband commands`](#deadband-commands): Explore deadband's commands
- [`deadband schemas`](#deadband-schemas): Explore the JSON documents that deadband prints and the files it reads
- [`deadband self`](#deadband-self): Review deadband's own use from its usage log
- [`deadband skills`](#deadband-skills): Give coding agents deadband's skill
- [`deadband completion`](#deadband-completion): Set up deadband's completion in a shell

### Arguments

- `--json`: Print the result as a JSON document. The default prints text. Works after every subcommand.
- `--fields <FIELD>`: Print only these comma-separated fields, in this order. The default prints the compact columns. Takes more than one value. Works after every subcommand.
- `--long`: Add the long columns after the compact ones. The default prints only the compact columns. Works after every subcommand.
- `--full`: With --json, print every field of every row. The default prints only the fields of the columns. Works after every subcommand.
- `--no-input`: Fail instead of asking a question. Works after every subcommand.

## `deadband status`

Print the machine's load, free disk space, memory pressure and swap, and the daemon's jobs

### Examples

Print the machine's load, free disk space, memory pressure and swap.

```sh
deadband status
```

Print the same sample as a JSON document.

```sh
deadband status --json
```

Effects: read-only, closed-world.

### Exit codes

- `1`: `status` lists a stuck job (`deadband::job::stuck`), or the daemon could not read the jobs' processes (`deadband::job::unreadable`).
- `3`: deadband could not read the machine.

## `deadband run`

Wait until the daemon admits a job, then run it.

`run` exits with the job's exit status, or with 128 plus the signal's number when a signal ended the job. It exits with 127 when the program is not found and with 126 when it is found but cannot start, as `env` and `timeout` do.

### Arguments

- `--label <LABEL>`: The label that `deadband status` shows for the job. The default is the program's name
- `--lane <LANE>`: The lane the job waits in. Waiting fast jobs start first and get one more thread, and normal jobs run at nice 5. The default is the fast lane when the priority file matches the job, and the normal lane otherwise. One of `fast`, `normal`.
- `--now`: Start the job at once, without waiting for the load, the queue or the free disk. The daemon still counts the job as running
- `<COMMAND>`: The command to run, after `--`. Required. Takes more than one value.

### Examples

Run cargo test once the daemon admits it.

```sh
deadband run --label tests -- cargo test
```

Run cargo test at once, without the wait.

```sh
deadband run --now -- cargo test
```

Effects: additive, not idempotent, open-world.

Writes: applies all items or none.

### Exit codes

- `126`: the program given to `run` was found but could not start.
- `127`: the program given to `run` was not found.

## `deadband daemon`

Run the daemon that admits jobs, in the foreground.

`daemon` exits with 0 when another daemon already serves the socket, so launchd does not start it again.

### Arguments

- `--max-jobs <N>`: The most jobs that run at once. The default is a quarter of the logical cores, rounded up, and at least 1

### Examples

Admit jobs while at most 2 run at once.

```sh
deadband daemon --max-jobs 2
```

Effects: additive, not idempotent, closed-world.

### Exit codes

- `4`: the daemon could not listen on its socket. When another daemon already serves the socket, `deadband daemon` exits 0 with `deadband::daemon::running`.

## `deadband service`

Install or uninstall the launchd agent that runs the daemon at login

### Commands

- [`deadband service install`](#deadband-service-install): Install the launchd agent that runs the daemon at login and restarts it when it stops
- [`deadband service uninstall`](#deadband-service-uninstall): Unload the launchd agent and delete its plist. Running jobs keep running

## `deadband service install`

Install the launchd agent that runs the daemon at login and restarts it when it stops

### Arguments

- `--max-jobs <N>`: The most jobs that the daemon runs at once, passed to `deadband daemon`. The default is the daemon's own
- `--restart`: Reload a changed agent even while the daemon has running or waiting jobs. The jobs keep running
- `--dry-run`: Report what the command would change, and change nothing

### Examples

Install the launchd agent that runs the daemon at login.

```sh
deadband service install
```

Print the plist and the launchctl steps.

```sh
deadband service install --dry-run
```

Effects: additive, idempotent, closed-world.

### Exit codes

- `6`: deadband could not install or uninstall its launchd agent.

## `deadband service uninstall`

Unload the launchd agent and delete its plist. Running jobs keep running

### Arguments

- `--yes`: Proceed without asking for confirmation
- `--dry-run`: Report what the command would change, and change nothing

### Examples

Unload the launchd agent and delete its plist without asking.

```sh
deadband service uninstall --yes
```

Effects: destructive, idempotent, closed-world.

### Exit codes

- `6`: deadband could not install or uninstall its launchd agent.

## `deadband top`

Show the last ten minutes of jobs, load and holds in the terminal

### Examples

Show the last ten minutes of jobs in the terminal.

```sh
deadband top
```

Effects: read-only, closed-world.

### Exit codes

- `5`: `top` has no terminal to draw on, or lost it.
- `130`: the person pressed Ctrl-C in `top`.

## `deadband commands`

Explore deadband's commands

### Commands

- [`deadband commands list`](#deadband-commands-list): List deadband's commands with their arguments, examples and columns

## `deadband commands list`

List deadband's commands with their arguments, examples and columns

### Arguments

- `<PATH>`: The names of the commands below the root that lead to the branch, such as `books list`. Takes more than one value.
- `--limit <N>`: Print at most this many rows; without it, text prints at most 20. Default: `25`.
- `--all`: Print every row

### Examples

List every command with its arguments.

```sh
deadband commands list
```

List only `deadband run` and its arguments.

```sh
deadband commands list run
```

### Columns

- `path`: The command line that runs the command, such as `shelf books list`.
- `about`: The command's one-line description, or its full description when it has no one-line description.

Effects: read-only, closed-world.

## `deadband schemas`

Explore the JSON documents that deadband prints and the files it reads

### Commands

- [`deadband schemas list`](#deadband-schemas-list): List the JSON documents that deadband prints and the files it reads
- [`deadband schemas show`](#deadband-schemas-show): Print the JSON Schema of each document or file format

## `deadband schemas list`

List the JSON documents that deadband prints and the files it reads

### Arguments

- `--limit <N>`: Print at most this many rows; without it, text prints at most 20. Default: `25`.
- `--all`: Print every row

### Examples

List the documents deadband prints and its config file format.

```sh
deadband schemas list
```

### Columns

- `id`: The document's id, such as `shelf/books-list/v1`, which `schemas show` takes.
- `kind`: output when a command prints the document with its schema id, unwrapped when a command prints it without the envelope that holds its schema id, and file when it is a file format that users write and no command prints.
- `form`: stream when a command prints the document as a stream, one document on each line as each row arrives, and document when a command prints it once or it is a file format.
- `description`: What the document holds, in one line.

### Columns that `--long` adds

- `commands`: The command lines that print the document. It is empty for the failure document, which every command prints when it fails with --json, and for a file format.

Effects: read-only, closed-world.

Text: one line per row, `<ID>`; --fields and --long print a table.

## `deadband schemas show`

Print the JSON Schema of each document or file format

### Arguments

- `<ID>`: The ids of the documents that `schemas list` lists, separated by spaces. Required. Takes more than one value.

### Examples

Print the JSON Schema of the daemon's config file.

```sh
deadband schemas show deadband/config/v1
```

### Columns

- `id`: The document's id, such as `shelf/books-list/v1`.
- `schema`: The document's 2020-12 JSON Schema.

Effects: read-only, closed-world.

## `deadband self`

Review deadband's own use from its usage log

### Commands

- [`deadband self usage`](#deadband-self-usage): Report the patterns in deadband's usage log where callers waste effort
- [`deadband self figures`](#deadband-self-figures): Work with the figures of each command in deadband's usage log
- [`deadband self runs`](#deadband-self-runs): Work with each run in deadband's usage log

## `deadband self usage`

Report the patterns in deadband's usage log where callers waste effort

### Arguments

- `--since <DURATION>`: How far back to read the usage log, such as 12h, 7d or 2w. Default: `7d`.
- `--log <FILE>`: Read this usage log instead of the tool's own
- `--exclude-program <NAME>`: Leave out the runs that a program with this name marked, such as a test runner. Takes more than one value.
- `--limit <N>`: Print at most this many rows; without it, text prints at most 20. Default: `25`.
- `--all`: Print every row

### Examples

Report the findings of the last 7 days.

```sh
deadband self usage
```

Report the findings of the last day.

```sh
deadband self usage --since 1d
```

### Columns

- `finding`: What the pattern is.
- `runs`: The runs that show the pattern.
- `command`: The command path below the tool's name, such as `books show`, or the tool's name for its root command.
- `suggestion`: What the pattern suggests, or the figure that raised it.

Effects: read-only, closed-world.

## `deadband self figures`

Work with the figures of each command in deadband's usage log

### Commands

- [`deadband self figures list`](#deadband-self-figures-list): List the figures of each command in deadband's usage log

## `deadband self figures list`

List the figures of each command in deadband's usage log

### Arguments

- `--since <DURATION>`: How far back to read the usage log, such as 12h, 7d or 2w. Default: `7d`.
- `--log <FILE>`: Read this usage log instead of the tool's own
- `--exclude-program <NAME>`: Leave out the runs that a program with this name marked, such as a test runner. Takes more than one value.
- `--context <LABEL>`: Keep only the runs that reported this context, such as project. Takes more than one value.
- `--limit <N>`: Print at most this many rows; without it, text prints at most 20. Default: `25`.
- `--all`: Print every row

### Examples

Print the figures of each command over the last 7 days.

```sh
deadband self figures list
```

Print the figures of the commands in a copy of the usage log.

```sh
deadband self figures list --log usage.jsonl
```

### Columns

- `command`: The command path below the tool's name, such as `books show`, or the tool's name for its root command.
- `runs`: The runs that did not print a help page.
- `help_pages`: The runs that printed the command's help page.
- `help_before`: The help pages that each run's session read since its last run that printed no help page, summed over the runs.
- `failed`: The runs that failed.
- `p50_out_bytes`: The median of the bytes that the runs wrote to standard output, by the nearest-rank method, or null when no run printed a result.
- `p95_out_bytes`: The 95th percentile of the bytes that the runs wrote to standard output, or null when no run printed a result.

### Columns that `--long` adds

- `refused`: The runs whose command line was refused.
- `p50_ms`: The median of the runs' wall time in milliseconds, by the nearest-rank method, or null when every run printed help.
- `p95_ms`: The 95th percentile of the runs' wall time in milliseconds, or null when every run printed help.
- `cut_short`: The runs whose output a listing or stream cut short, because it showed fewer rows than its total or the output budget stopped it.
- `typed_full`: The runs that typed `--full`.
- `typed_all`: The runs that typed `--all`.
- `typed_long`: The runs that typed `--long`.

Effects: read-only, closed-world.

## `deadband self runs`

Work with each run in deadband's usage log

### Commands

- [`deadband self runs list`](#deadband-self-runs-list): List each run in deadband's usage log, grouped by session
- [`deadband self runs export`](#deadband-self-runs-export): Print the records of deadband's usage log after a run, oldest first

## `deadband self runs list`

List each run in deadband's usage log, grouped by session

### Arguments

- `--since <DURATION>`: How far back to read the usage log, such as 12h, 7d or 2w. Default: `7d`.
- `--log <FILE>`: Read this usage log instead of the tool's own
- `--exclude-program <NAME>`: Leave out the runs that a program with this name marked, such as a test runner. Takes more than one value.
- `--context <LABEL>`: Keep only the runs that reported this context, such as project. Takes more than one value.
- `--limit <N>`: Print at most this many rows; without it, text prints at most 20. Default: `25`.
- `--all`: Print every row

### Examples

Print each run of the last 7 days, grouped by session.

```sh
deadband self runs list
```

Print every run of the last day.

```sh
deadband self runs list --since 1d --all
```

### Columns

- `session`: The run's session, numbered from 1 in the order of each session's first run in the listing's window.
- `step`: The run's place in its session, from 1.
- `command`: The command path below the tool's name, such as `books show`, or the tool's name for its root command.
- `exit`: The run's exit code, or null when the run ended before it exited.
- `code`: The code of the run's failure or refusal, such as `shelf::books::not_found`, or null when the run recorded none.
- `ms`: The run's wall time in milliseconds.
- `out_bytes`: The bytes that the run wrote to standard output, or null when the run did not reach `finish`.

### Columns that `--long` adds

- `at`: When the run ended, in RFC 3339 to the second in UTC, such as `2026-10-11T11:56:40Z`.
- `caller`: The coding agent's id, such as claude-code, person or unknown.
- `flags`: The names of the flags that the caller typed, never their values.
- `help`: Whether the run printed a help page.
- `truncated`: Whether a listing or stream cut the run's output short.
- `trace`: The id of the W3C trace that the run belongs to, as 32 lowercase hex digits.
- `run`: The run's own span id, as 16 lowercase hex digits, which its child runs name as their parent.
- `parent`: The span id of the run's caller, as 16 lowercase hex digits, or null when the run started a new trace.
- `lock_ms`: The milliseconds that the run spent waiting to take locks, or 0 when the tool reported none.
- `context`: The label of the place where the run took place, or null when the tool reported none.

Effects: read-only, closed-world.

## `deadband self runs export`

Print the records of deadband's usage log after a run, oldest first

### Arguments

- `--after <RUN>`: Print only the records after the run with this span id, the `run` of the last record an earlier export printed
- `--log <FILE>`: Read this usage log instead of the tool's own

### Examples

Print every line of the usage log as JSON.

```sh
deadband self runs export --json
```

Print the records after the last run that an earlier export printed.

```sh
deadband self runs export --json --after 00f067aa0ba902b7
```

### Columns

- `gap`: Whether records may be missing before this one, because the run that `--after` named is no longer in the log, so the export printed every record the log holds. Only the first line of an export can be true.
- `record`: The record with every field and value that the usage log stores, including the run's span id under `run`, which `--after` takes, and the keyed hashes of the run's session and command line.

Effects: read-only, closed-world.

Output: one row per line as each arrives, and --json prints one JSON document per line.

Text: one line per row, `<RUN>  <COMMAND>  <EXIT>  [after a gap]`; --fields prints a table.

## `deadband skills`

Give coding agents deadband's skill

### Commands

- [`deadband skills install`](#deadband-skills-install): Install deadband's skills into each agent skills directory that exists
- [`deadband skills check`](#deadband-skills-check): Check that each installed copy of deadband's skills matches this deadband
- [`deadband skills print`](#deadband-skills-print): Print deadband's skill

## `deadband skills install`

Install deadband's skills into each agent skills directory that exists

### Arguments

- `--dir <DIR>`: Install into this skills directory in place of the agent skills directories
- `--force`: Replace a file or a link that install did not write with the skill's own folder

### Examples

Install deadband's skills into each agent skills directory that exists.

```sh
deadband skills install
```

Install deadband's skills, replacing a file or a link that install did not write.

```sh
deadband skills install --force
```

### Columns

- `state`: What install did: failed, skipped, written or unchanged.
- `skill`: The skill's name, which names its folder in each skills directory, such as `shelf`.
- `dirs`: The skills directories that share this copy, as named. Directories that resolve to one place through a symbolic link share one copy.
- `reason`: Why install skipped or failed, or what it replaced under --force, such as `linked to /src/shelf/skill`, or null.

### Columns that `--long` adds

- `path`: The SKILL.md file that install wrote or left, or the skill's other file whose write failed, at its real path.

Effects: additive, idempotent, closed-world.

## `deadband skills check`

Check that each installed copy of deadband's skills matches this deadband

### Arguments

- `--dir <DIR>`: Check this skills directory in place of the agent skills directories

### Examples

Report each agent skills directory where deadband's skills are missing or differ.

```sh
deadband skills check
```

### Columns

- `state`: Whether the copy is the binary's: missing, differs, unreadable, linked or current.
- `skill`: The skill's name, which names its folder in each skills directory, such as `shelf`.
- `dirs`: The skills directories that share this copy, as named. Directories that resolve to one place through a symbolic link share one copy.
- `reason`: Why the copy is missing a file, differs, cannot be read or is linked, such as `written by shelf 0.2.0`, `REFERENCE.md is missing` or `linked to /src/shelf/skill`, or null.

### Columns that `--long` adds

- `path`: The SKILL.md file that was checked, at its real path.

Effects: read-only, closed-world.

## `deadband skills print`

Print deadband's skill

### Examples

Print deadband's skill.

```sh
deadband skills print
```

Effects: read-only, closed-world.

## `deadband completion`

Set up deadband's completion in a shell

### Commands

- [`deadband completion install`](#deadband-completion-install): Install deadband's completion where the shell loads it
- [`deadband completion check`](#deadband-completion-check): Check that deadband's installed completion file matches this deadband
- [`deadband completion print`](#deadband-completion-print): Print deadband's completion registration script for a shell

## `deadband completion install`

Install deadband's completion where the shell loads it

### Arguments

- `--shell <SHELL>`: Install for this shell in place of the one that SHELL names. One of `bash`, `elvish`, `fish`, `powershell`, `zsh`.
- `--force`: Replace a file or a link that install did not write; a link's target stays as it is

### Examples

Install deadband's completion for fish.

```sh
deadband completion install --shell fish
```

Install it for zsh, replacing a file or a link that install did not write.

```sh
deadband completion install --shell zsh --force
```

### Columns

- `state`: What install did: failed, skipped, written or unchanged.
- `shell`: The shell: bash, elvish, fish, powershell or zsh.
- `path`: The completion file that install wrote or left. When the file is a link to a file that install wrote, the path of that file.
- `reason`: Why install skipped or failed, or what it replaced under --force, such as `linked to /path/to/target.fish`, or null.

Effects: additive, idempotent, closed-world.

## `deadband completion check`

Check that deadband's installed completion file matches this deadband

### Arguments

- `--shell <SHELL>`: Check the file of this shell in place of the one that SHELL names. One of `bash`, `elvish`, `fish`, `powershell`, `zsh`.

### Examples

Report zsh's completion file when it is missing or differs.

```sh
deadband completion check --shell zsh
```

### Columns

- `state`: Whether the file holds the script that install writes: missing, differs, unreadable, linked or current.
- `shell`: The shell: bash, elvish, fish, powershell or zsh.
- `path`: The completion file that was checked. When the file is a link to a file that install wrote, the path of that file.
- `reason`: Why the file differs, cannot be read or is linked, such as `linked to /path/to/target.fish`, or null.

Effects: read-only, closed-world.

## `deadband completion print`

Print deadband's completion registration script for a shell

### Arguments

- `--shell <SHELL>`: Print the script of this shell in place of the one that SHELL names. One of `bash`, `elvish`, `fish`, `powershell`, `zsh`.

### Examples

Print the registration script for fish.

```sh
deadband completion print --shell fish
```

Effects: read-only, closed-world.
