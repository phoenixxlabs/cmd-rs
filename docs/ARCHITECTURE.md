# How cmd-rs runs a command

## Source map

| Area | Files | Responsibility |
| --- | --- | --- |
| Startup | [main.rs](../src/main.rs), [session.rs](../src/session.rs) | Command-line switches, startup commands and private sessions |
| Language | [parse.rs](../src/parse.rs), [expand.rs](../src/expand.rs) | Command groups, operators, substitutions and argument modifiers |
| Execution | [shell.rs](../src/shell.rs) | Batch state, environment scopes, pipes, redirection and child processes |
| Windows commands | [builtin](../src/builtin) | File operations, DIR, START, SET, prompts and help |
| Interactive editing | [edit.rs](../src/edit.rs), [complete.rs](../src/complete.rs), [dress.rs](../src/dress.rs) | Key handling, completion, history and prompt rendering |
| Extra commands | [bridge.rs](../src/bridge.rs), [unix](../src/unix) | Path translation and Unix-style commands |
| Ember desktop | [ember.rs](../src/ember.rs) | Which names and documents go to the desktop's own applications |
| Updates | [maintenance.rs](../src/unix/maintenance.rs), [update.ps1](../src/unix/update.ps1) | Provider checks and explicit release installation |
| Platform | [win.rs](../src/win.rs), [io.rs](../src/io.rs) | Windows API declarations, handles, consoles and byte streams |

## Following a failure

Start with the smallest failing command. If quoted arguments change, compare
the command line received by the child before changing parsing. For a batch
failure, check when expansion occurs and whether a command changes ERRORLEVEL
as well as its immediate status. For a pipeline, check which stages started,
which pipe ends stayed open and what the final process returned.

The [batch harness](../tests/diff.rs) compares two executions in temporary
directories. The [survey](../tests/compat_survey.py) also captures file bytes.
Neither can guarantee which interpreter an application selects for a nested
absolute path. The [MSBuild checks](../tests/compat_msbuild.py) record the
parent process path and executable hash to answer that question.
