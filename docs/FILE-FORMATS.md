# Files used by cmd-rs

| File | Contents and ownership |
| --- | --- |
| `.cmdrs_history` | UTF-8 command history under the user profile. Set `CMDRS_HISTFILE` to choose a different file. The editor loads up to 2,000 recent lines. |
| `.cmdrsrc` | Optional startup commands under the user profile, one per line. An enhanced interactive window runs them before its first prompt, like AutoRun. Blank lines and lines that start with `#` are skipped. `/d`, `/c`, `/k`, compatibility mode and redirected input leave the file alone. An `exit` in it closes the window. |
| `.cmdrs_motd` | Optional text under the user profile, shown below the welcome message and by `motd`. It is printed as it is, including terminal control sequences, and never run. |
| `.hushlogin` | A file with this name under the user profile hides the welcome. `CMDRS_WELCOME=0` does the same. |
| `%LOCALAPPDATA%\cmd-rs\recovery\` | Windows DPAPI-protected checkpoints for this user. Contents include the local directory, previous directory, pushd stack and history fingerprints. Version 2 adds an optional tool name and conversation UUID. Version 1 remains readable. Names and timestamps are visible. Keep secrets out of save names. |
| `%LOCALAPPDATA%\cmd-rs\sessions\` | Private shell copies and generated MSBuild targets, one folder for each build. Treat these as a cache and update the original executable. Starting a session puts back missing or changed files. It also removes copies that no session has started from for 14 days, unless a session, a program started from one or a running shell still uses them. Every session keeps the empty `in-use` file open. |
| `*.previous-<version>` | Executable saved during self-update. See [recovery](GUIDE.md#recover-a-previous-version). |
| `*.update-lock` | Empty file held open while one executable is being updated. Windows removes it when the updater ends. The next update reuses one left by a power cut. |
| `tests/cases/*.bat` | Batch fixtures. A matching `.in` file supplies standard input and `.args` supplies the raw argument tail. |

Close all cmd-rs windows before removing the recovery directory to forget
all checkpoints. Uninstall leaves these user files in place. Clearing history
does not delete saved folders, and deleting a checkpoint does not clear the
separate history file.

## Release metadata

The updater reads the latest stable GitHub release, or the PhoenixxLabs CDN when
GitHub is out of reach. A version tag has the form `v0.2.0`. The architecture determines the asset name. The updater checks the asset
size, the GitHub SHA-256 digest and the result of `--cmd-rs-version` before
installing. See [packaging](RELEASE.md).

## Test results

The Python comparison suites can write JSON keyed by case name. A null value
means that the observations matched. A difference records the command and the
reference and candidate observations. These can include file contents or local
paths. Review the smallest useful excerpt before sharing it.
