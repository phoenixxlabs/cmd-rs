# Files used by cmd-rs

| File | Contents and ownership |
| --- | --- |
| `.cmdrs_history` | UTF-8 command history under the user profile. Set `CMDRS_HISTFILE` to choose a different file. The editor loads up to 2,000 recent lines. |
| `.cmdrs_motd` | Optional text for the interactive welcome message. |
| `%LOCALAPPDATA%\cmd-rs\recovery\` | Windows DPAPI-protected checkpoints for this user. Contents include the local directory, previous directory, pushd stack and history fingerprints. Version 2 adds an optional tool name and conversation UUID. Version 1 remains readable. Names and timestamps are visible. Keep secrets out of save names. |
| `%LOCALAPPDATA%\cmd-rs\sessions\` | Private shell copies and generated MSBuild targets. Treat these as a cache and update the original executable. |
| `*.previous-<version>` | Executable saved during self-update. See [recovery](GUIDE.md#recover-a-previous-version). |
| `tests/cases/*.bat` | Batch fixtures. A matching `.in` file supplies standard input and `.args` supplies the raw argument tail. |

Close all cmd-rs windows before removing the recovery directory to forget
all checkpoints. Uninstall leaves these user files in place. Clearing history
does not delete saved folders, and deleting a checkpoint does not clear the
separate history file.

## Release metadata

The updater reads the latest stable GitHub release. A version tag has the form
`v0.2.0`. The architecture determines the asset name. The updater checks the asset
size, the GitHub SHA-256 digest and the result of `--cmd-rs-version` before
installing. See [packaging](RELEASE.md).

## Test results

The Python comparison suites can write JSON keyed by case name. A null value
means that the observations matched. A difference records the command and the
reference and candidate observations. These can include file contents or local
paths. Review the smallest useful excerpt before sharing it.
