# Using cmd-rs

## Console output

Use `man command` or `command --help` for the built-in Unix-style command
reference. In a console, long help lines wrap to the window width. The
interactive Windows prompt also highlights command syntax in `/?` help.

`df -hT`, `free -ht` and `session list` use aligned tables or labelled
rows in smaller windows. In `df`, amber marks at least 85% usage and red
marks at least 95%. The percentage is also printed as text. Use `ls -lh`
for file sizes and dates, or `stat filename` for the full metadata.

- `set NO_COLOR=1` turns off automatic colours while keeping the layouts.
- `set CMDRS_PLAIN=1` selects plain formatting. Start a new cmd-rs process
  with this setting for the plain prompt too.
- Clear a setting with `set NO_COLOR=` or `set CMDRS_PLAIN=`.
- Pipes and redirects keep plain output by default. An explicit option such
  as `grep --color=always` still requests colour. External programs control
  their own formatting.

## Editing keys

The enhanced prompt reads its own keys. These work besides the usual arrows,
Home, End, Delete and Backspace:

| Keys | Effect |
| --- | --- |
| Ctrl+Left, Ctrl+Right, Alt+B, Alt+F | Move by word. Ctrl+Right at the end takes one word of a suggestion. |
| Alt+D, Ctrl+Backspace | Delete the next or previous word. |
| Ctrl+Home, Ctrl+End | Cut the line before or after the cursor. Ctrl+Y puts the last cut back. |
| Ctrl+Z, Ctrl+_ | Undo. |
| Alt+. | Insert the last word of the previous line. |
| Up, Down, PageUp, PageDown | Previous, next, oldest and newest history line. |
| Ctrl+R | Search history, in any case. |
| F7 | List history. PageUp, PageDown, Home and End scroll it. |
| Ctrl+V | Paste. With several lines, each waits at a prompt for Enter. |

## Find large files

Run `largest help`, `largest -h`, `largest -help`, `largest --help` or `largest /?` for usage.
`largest all`, `largest -all` and `largest --all` scan fixed local drives.
Long options accept one or two dashes. Use `largest -- all` or `largest -- help`
to scan a folder with that name. Only the first unquoted argument can be a bare keyword.

Run `largest` to see the ten largest files below the current folder. Results
are sorted by logical length, largest first, then by path for equal sizes.
Sparse files can occupy less disk space. Each hard link has its own path.
The scan skips reparse points, including junctions and some cloud files.

```bat
largest "C:\My Projects" -n 5
largest C:\ F:\ --min 500M
largest --all --progress
largest --all --allocated -n 20
largest --watch -n 5 "C:\My Projects"
largest --mft C:\ -n 20
largest --raw --all --progress -n 12
largest -b -j 4 . > sizes.tsv
```

- `--all` selects fixed local drives with drive letters. A bare drive
  such as `C:` means its root. Explicit paths can also name individual files.
- `-n` takes 1 to 10000 results. `--min` accepts bytes or binary K, M and G suffixes.
  `-b` prints exact bytes followed by a tab and the full path.
- `--allocated` ranks by Windows-reported storage allocation. This also
  changes which files pass `--min`. Use it when checking disk space, especially
  for sparse virtual disks and compressed files. A hard-linked file may appear
  under several names, so adding the rows can overstate recoverable space.
  Files may change during the scan, and Windows can delay size updates for
  open files.
- `-j` sets 1 to 32 directory workers. The default follows the available
  logical processors, with a minimum of 2 and a maximum of 32. Try `-j 4`
  to reduce CPU and disk activity during other work.
  On x64 systems where one L3 cache is at least twice as large as the
  next and serves at least 16 logical processors, pools of 16 or more
  workers favour that cache during directory scans. This leaves other
  commands alone and respects existing process affinity restrictions.
- The console table shows ranked files, with size bars relative to the largest
  entry on wide screens. Long names and paths may be shortened. Use `--plain`
  for full paths. Set `NO_COLOR=1` to keep the table without colours.
  Redirecting results or using `-b` always produces tab-separated rows.
- The progress line shows elapsed time, counts, average files per second
  and the largest size so far when space permits. The final console summary
  wraps on narrow screens. A dash means there were no files or less than
  a millisecond elapsed. Use `--progress` for progress on standard error when
  redirecting, or `--quiet` to suppress it. Press Ctrl+C to cancel.
- `--mft` tries Windows NTFS volume metadata for whole fixed drives. It can
  include paths in protected folders if your account has volume access.
  It never elevates. If unavailable, cmd-rs discards partial volume results
  and scans directories instead. Use `--progress` to see which method ran.
- `--raw` reads the NTFS Master File Table directly on fixed drive roots.
  It overlaps reads with parsing unless you use `-j 1`. It needs direct
  volume read access, generally from an elevated shell. It uses no indexing
  service, writes no volume data and never requests elevation. Use
  `--progress` to see which drives fell back to directory scans because
  of access restrictions, unsupported formats or inconsistent records.
  Raw progress counts include internal records and count a hard-linked
  file once. Results can still list multiple names. cmd-rs checks selected
  paths and sizes before printing. Live metadata can lag recent writes,
  so rerun without `--raw` to double-check a changing volume.
- Unreadable locations produce a warning and exit code 1. Readable results
  still appear. A complete scan with no matches succeeds with empty output.

### Repeat a scan in the same shell

Run `largest --all --reuse --progress` and return to the prompt. Run it
again in the same cmd-rs window to apply pending changes to the saved
ranking. Add `-b` for bytes or change `-n` to see more or fewer results.
The first run scans the directories. Only one ranking is kept in memory.
Run `largest --clear` or exit the shell to release it and its directory
handles. Separate `/c` processes cannot share the ranking.

Changing roots, size mode or minimum size starts a new scan. A larger
requested count, lost notifications or too few remaining candidates can
also trigger a rescan. An incomplete ranking keeps exit code 1 on reuse.
Omit `--reuse` for an independent fresh scan. This option uses the same
notification mechanism and limitations as `--watch` below and cannot be
combined with `--watch`, `--raw` or `--mft`.

### Watch for changes

Run `largest --watch` for the current directory or `largest --all --watch`
for fixed drives. The first scan builds a ranking, then cmd-rs prints a new
list only when the top results change. Use `--allocated` to track allocation
instead of file length. Stop with **Ctrl+C**. Closing the window also ends
the watch. No background service or index file is installed.

Each root must be a directory that supports Windows change notifications.
cmd-rs subscribes before the scan starts and keeps extra candidates in memory
so that removing a large file usually only requires updating the ranking.
Moved-in folders are scanned. Dropped notifications or too few remaining
candidates trigger a fresh scan. A busy tree can therefore take longer to
update. Keep redirected output outside the watched tree.

Live updates depend on filesystem notifications. Windows can defer changes
until a writer flushes or closes a file. On local drives cmd-rs checks the
sizes and other in-scope names of hard-linked contenders using file handles.
A write through a name outside the watched tree can still go unnoticed.
Run a fresh scan after writes finish. Watch mode warns once about skipped
paths and continues following readable files. A new cmd-rs process always
starts with a fresh scan. No ranking survives a restart.

## Session recovery

Suppose you're working in a project, with another directory saved on the
`pushd` stack. Use `session save review` before switching to another task.
Later, type `session restore review`. The prompt changes to the saved folder.
Use `popd` to visit the stacked directory or press Up to recall a recent line.
Review the line before pressing Enter.

| Command | Effect |
| --- | --- |
| `session` or `session list` | List closed windows and named saves by local time, ID and folder. |
| `session restore` | Return to the most recent usable closed window. |
| `session restore auto-1234abcd` | Restore the specific ID shown by the list. |
| `session save review` | Keep a named point until explicitly deleted. Existing names are protected. |
| `session restore review` | Return to that point without consuming it. |
| `session undo` | Switch back to the location and stack from before the last restore. |
| `session delete review` | Delete one named save or closed window by ID. |
| `session off` | Discard this window's automatic point and disable recovery here. History remains separate. |

Names are case insensitive and use 1–32 ASCII letters, numbers, hyphens or
underscores. The `auto-` prefix is reserved. On this prompt, use the explicit
filename `session.cmd` for the source tree's private shell launcher.

For a terminal profile, launch `cmd-rs.exe --restore` or `cmd-rs.exe --restore review`.
Setup adds **Resume cmd-rs** to Start. The normal launcher starts fresh.
Startup still runs your usual shell initialisation. Recovery itself never runs
a saved command. It cannot reopen programs, reproduce output, restore an
unfinished line, undo file changes or reinstate environment variables or aliases.

When you launch Claude Code, Codex or xmas from the enhanced prompt, cmd-rs
also saves just before handing over the console. This covers closing the tab
even during your first command. Look for the tool in `session list` and restore
the window. Press **Right** on the empty prompt to fill the suggestion, review
it and press **Enter** to run it. Type something else to ignore it.

The hint uses the last recognized interactive launch in that folder.
For example, `claude --resume UUID` or `codex resume UUID` can target the ID
you supplied. Otherwise, choose a saved chat in the tool's picker. Switching
chats inside the tool does not update the hint. The xmas wrapper gets
`--safe`. Normal shell history is separate and may include original arguments.
cmd-rs never reads chat logs. Availability depends on the tool, account and
saved conversation. Running tasks, unsent text and unsaved output cannot be
recovered this way.

The enhanced editor checkpoints after completed commands. A sudden close can
recover the last completed prompt. Open windows are excluded. Normal exits
are ordered by close time and interrupted windows by checkpoint time. Up to
12 closed automatic points are kept after cleanup. Named saves are separate.
Use fixed local drives. Mapped drive stacks are excluded. A missing destination
leaves the current location intact. Missing secondary folders are skipped.

Set `CMDRS_RECOVERY=0` **before launching** to disable recovery. It is also
inactive in plain mode, without the enhanced editor, in batch files and under
`/D`. Leading-space commands skip the immediate automatic save and history
entry. Later commands can still save the resulting folder. For private work,
disable recovery and manage command history separately.

Recovery uses references to the last 50 eligible history entries from the
window. Only matching commands already in memory can return as suggestions.
History clearing, rotation or switching history files can make them unavailable.
See [files used by cmd-rs](FILE-FORMATS.md) for storage and removal.

## Private sessions

Run `cmd-rs.exe /session` to select a private copy of the interpreter for the
current process tree. This adjusts ComSpec and PATH and supplies integration for
.NET SDK MSBuild Exec. Use `/session:basic` to change just ComSpec and PATH.
Some programs, including MSBuild in its default configuration, can choose
Windows CMD by its full path. Close the session to return to your normal environment.

Set `CMDRS_BRIDGE=0` for compatibility mode with Unix fallback disabled.
An executable named `cmd.exe` starts in compatibility mode by default.
Use `CMDRS_BRIDGE=2` if you also want enhanced path handling in batch files.

## Startup file

An enhanced interactive window runs the commands in `%USERPROFILE%\.cmdrsrc`
before its first prompt, one per line. Blank lines and lines that start with `#`
are skipped. `/d`, `/c`, `/k` and compatibility mode skip the file. Text in
`.cmdrs_motd` is shown under the welcome and is never run. An empty `.hushlogin`
hides the welcome. See [files used by cmd-rs](FILE-FORMATS.md).

## Unix-style names and quotes

At the prompt, Unix commands expand wildcards themselves. A quoted part is taken
as it is: `"my dir"/*.txt` expands only `*.txt`, and `"my dir\"` keeps its
backslash. A word that matches nothing is passed on as typed. Braces expand
too, as in `cp notes.{txt,bak}`.

## Where cmd-rs differs from Windows CMD

Batch files are compared with Windows CMD output byte for byte. These
differences are intended:

- `del ""` is refused. Windows CMD offers to delete everything in the folder.
- `type notes.txt:stream` shows an alternate data stream. Windows CMD refuses it.
- Lines may grow longer than 8191 characters when variables are replaced.
  Windows CMD stops the batch file.
- Batch files may start with a UTF-8 byte order mark.
- CALL can go some three times deeper before it is taken for endless recursion.
- The help texts, including those MKLINK and COLOR print after a mistake, are cmd-rs's own.

Unix commands, path translation and the enhanced prompt are for typing. Batch
files get none of them unless you set `CMDRS_BRIDGE=2`.

## Ember desktop

A console opened by the Ember desktop has `EMBER_SUITE=1` set. At its prompt and
after `cmd-rs.exe /c`, `notepad`, `explorer`, `control`, `wt` and `cmd` then start
the Ember application of the same purpose. So do `start` with a folder, a document
or an `ms-settings:` address. The desktop passes on where its applications are:

| Variable | Application |
| --- | --- |
| `EMBER_NOTEPAD_RS` | `notepad-rs.exe`, for text and source files |
| `DESKTOP_RS_FILE_MANAGER` | `explorer-rs.exe`, for folders and previews |
| `EMBER_SETTINGS` | `EmberSettings.exe` |
| `EMBER_WT_RS` | `wt.exe` |
| `EMBER_CMD_RS` | `cmd-rs.exe` |

Each must be a full path to an existing file of that name. Without one, the
name goes to Windows as usual. A full path such as `C:\Windows\notepad.exe`
always starts that program. Batch files are never redirected, and neither is
anything in compatibility mode. Clear `EMBER_SUITE` to turn this off.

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
