# Using cmd-rs

## Private sessions

Run `cmd-rs.exe /session` to select a private copy of the interpreter for the
current process tree. This adjusts ComSpec and PATH and supplies integration for
.NET SDK MSBuild Exec. Use `/session:basic` to change just ComSpec and PATH.
Some programs, including MSBuild in its default configuration, can choose
Windows CMD by its full path. Close the session to return to your normal environment.

Set `CMDRS_BRIDGE=0` for compatibility mode with Unix fallback disabled.
An executable named `cmd.exe` starts in compatibility mode by default.
Use `CMDRS_BRIDGE=2` if you also want enhanced path handling in batch files.

## Updates

| Command | Effect |
| --- | --- |
| `update self --check` | Show whether a newer stable cmd-rs release is available. |
| `update self` | Show the available version and ask before installing (0.2.1 and later). |
| `update` | Check Windows Update, WinGet, Store matches and local Steam flags. |
| `update windows`, `update apps`, `update store`, `update games` | Check one source without installing updates. |

Use `.\cmd-rs.exe --self-update` from PowerShell for an explicit invocation,
including when another program named update is on PATH. Append `--check` to preview.
For a private session, update the original executable and start a new session.
The updater refuses Windows system paths and temporary session copies.

For version 0.2.0, use `update self --check` first. Its install command does
not ask again. Starting with 0.2.1, only `y` or `yes` at the confirmation
prompt installs the new build. Enter, any other reply and redirected input or
output leave the executable alone.

Private downloads need GitHub CLI installed in its standard Program Files folder
and authenticated with access to this repository. The updater tries GitHub first.
If GitHub is unavailable it checks the public PhoenixxLabs CDN mirror. A fallback
download must match the size and SHA-256 from the selected release. The updater
never asks for a token. A missing digest, download
failure, unexpected version or mismatched architecture stops the update.
The SHA-256 check trusts the selected metadata service and the release publisher.

The updater stages the executable on the same volume, checks that it can start,
then uses Windows file replacement and verifies the installed version. If the
last check fails, it attempts to restore the backup. It leaves other applications,
open shells, history and settings alone. A running shell keeps its original code
until you close it.

## Recover a previous version

Close shells using that copy. In File Explorer, open the installation directory.
Move the current executable aside, then rename the saved file from, for example,
`cmd-rs.exe.previous-0.2.0` to `cmd-rs.exe`. Open it and check the version.
Keep the backup until you have tried your usual scripts.

The separate source installer, `install.cmd`, keeps a failed restore in its
upgrade folder and prints the path. After a successful upgrade it can remove
retired files on the next installation once the old process has closed.

## Reporting a difference

Include your Windows version, shell architecture, command line, exit code and
the smallest sample that shows the difference. Replace real paths, account names
and credentials with examples. The history file defaults to `.cmdrs_history` in
your profile. Keep it private. Never attach a full environment dump.
