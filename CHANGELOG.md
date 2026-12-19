# Changes

## 0.2.6

### File scans

- Add a versioned `--scanner-v1` pipe interface for applications that bundle cmd-rs.
- Run `largest` to rank files by logical size or use `--allocated` for disk usage.
- Scan fixed local drives with `largest all`, `largest -all` or `largest --all`. Run `largest help` for options.
- Watch a folder with `--watch` or refresh a ranking in the same shell with `--reuse`. Use `largest --clear` to stop tracking changes.
- Show scan totals, elapsed time and average throughput. Report skipped locations once per watch. Use `--plain` for full paths.
- Batch directory reads across workers and group workers on compatible x64 processors. Optional `--mft` and `--raw` scans fall back to directory traversal when volume access is unavailable.

### Console and batch compatibility

- Share colours, column sizing and help formatting across built-in commands. Adapt disk, memory and session reports to narrow windows.
- Reject missing COPY destination directories with a trailing separator, including when joining multiple source files.

### Prompt and editor

- Scroll the text with the wheel again after a full-screen program is killed. The terminal was left on that program's screen, where the wheel went through earlier commands. The arrow keys still do that.
- Paste several lines with Ctrl+V without running them. Each waits at a prompt for Enter, and Ctrl+C drops the rest.
- Keep the cursor in place with emoji, accents, wide characters and tabs, in the Windows console and in Windows Terminal.
- Move and edit by word with Alt+B, Alt+F and Alt+D. Insert the last word of the previous line with Alt+.. Undo with Ctrl+Z or Ctrl+_, take back a cut with Ctrl+Y, and cut to either end with Ctrl+Home and Ctrl+End.
- Jump to the oldest and newest history line with PageUp and PageDown. Scroll the F7 list. Search with Ctrl+R in any case; it says when nothing matches.
- Complete file names with Tab inside `for ... in (...)` and through aliases. A first word that names no command completes as a file.
- Keep escape sequences in branch and folder names out of the prompt. Ignore a `.git` file that points to another machine.
- `less`: pass colours with `-R`, stay on the screen with `-X`, wrap wide text correctly and refuse unknown options.
- Leave out hard-link names in hidden, system or Trash folders with `largest --file-search visible`.

### Unix commands

- Pass each name from `find -exec` and `xargs` to the command as one argument, whatever characters it holds. Refuse a name that `cmd /c` would read as commands.
- Ask before acting with `cp -i`, `mv -i`, `rm -i` and `-I`, `find -ok`, `xargs -p` and `killall -i`. No answer means no.
- Rename a busy folder with `mv` instead of copying and deleting it. Never walk into a junction or symbolic link, and never into a reparse point whose kind can't be read.
- Keep a good archive or an existing file with `zip` and `unzip` unless `-o` or `-n` says otherwise.
- Leave a file made private with `chmod 600` or `mkdir -m 700` to the account that runs the command, not to whoever `USERNAME` names.
- Refuse unknown options, and exit with GNU's codes: `env` 125 to 127, `xargs` 123 to 127, `grep`, `diff`, `ls` and `sort` 2.
- Refuse days that don't exist in `date -d`, `touch -d` and `find -newermt`.
- Stop a filter whose output is also its input, and report read and write errors.
- Report sizes and counts too large for memory instead of crashing. Cap bracket nesting in `find` expressions.
- Fix `sort -nu`, `-c`, `-M`, `-R` and `-z`, `uniq -D`, `seq -f`, `nl -n`, `tr` ranges, `cat -v`, `base64 -d`, `xxd` and `printf`, checked against GNU coreutils.
- Add `mktemp`, `truncate`, `shuf`, `fold`, `strings`, `od`, `split`, `column`, `expr`, `test` and `[`. A program or batch file of the same name still runs first.

### Text tools

- Check a whole `sed` script before touching any file. With `-i`, leave every file as it was if the run fails or is interrupted, and keep its encoding, byte-order mark and line endings.
- Add `sed` `\U \L \u \l \E`, `0,/re/`, `-z`, `-s`, the `M` and `I` flags, `F`, `Q`, `w`, `r` and word and class escapes.
- Add real `grep -P`: lookaround, lazy quantifiers, `\K` and inline flags. Follow GNU's basic-regex rules and exit codes, and add `-Z` and `-m 0`. Stop `grep -r` from reading its own output file.
- Rewrite the regular-expression engine without recursion over the text. Long lines and hostile patterns no longer crash or freeze it; a pattern that would take too long stops with an error and exit 2.
- Add `awk` `asort` and `asorti`. Accept any printf width, and report deep nesting as an error instead of crashing. Refuse `-i inplace`.
- Compare files byte for byte in `diff`, so a byte-order mark or another encoding counts. Add `-r`, `-N`, `-x`, `-c`, `-C`, `-p`, `-Z`, `-a`, `--label` and `--color`, and report binary files.

### Batch files

Each of these now does what Windows CMD does:

- Refuse `del /a:z *` and other attribute letters that don't exist. They were ignored, so every matching file was deleted.
- Refuse DEL switches with more after the letter, such as `/sq` or `/p-`, as Windows CMD does. They deleted files without the switch. Read `/-s`, `/-f` and `/-a` as Windows CMD does.
- Report a syntax error for `verify` with a slash, and Windows CMD's error for `start /d ""`.
- Treat a quoted `":x"` as a missing drive, as Windows CMD does, not as a label to pass over.
- Return ERRORLEVEL from `call`, so that `call build.bat || goto failed` notices a failure inside the script.
- Pass the command of `for /f` on with its quotes, which fixes `for /f %%i in ('"tool.exe" "an argument"')`.
- Reject mistakes in the options of `for /f`, and read `skip=0x10` and `tokens=1-3,5*` by the same rules.
- Leave `%~f1`, `%~dp1` and the other path forms empty for an empty argument. Stop the batch file when `%~` names no argument.
- End scripts that call themselves without limit with an error. They crashed the shell.
- Take a `^` at the end of a label or of `rem ^` to continue on the next line. Accept labels after `&` and inside brackets where CMD does.
- Report a line that ends in `&&`, `||` or `|` as an error. It no longer runs on into the next line.
- Show the variables of the calling `for` loop to loops in the batch file or label it calls.
- Rename files only when `ren` is given a wildcard. Follow `COPYCMD` in batch files.
- Change to the first match with `cd proj*` and `pushd proj*`.
- Print a heading for each name given to `dir`, count its totals the same way, and size `/w` columns alike. Report a bad `DIRCMD`.
- Show file times in `dir` and `%~t1` with the current offset from UTC.
- Write redirected text in the code page that was in use when its line was read.
- Find `cmd` through ComSpec when PATH or PATHEXT is empty.
- Match the messages and exit codes of many mistyped commands, among them `md`, `type`, `set /a`, `start /d`, `for` and redirections.

### Ember desktop

- Open folders, documents and settings pages with the desktop's own applications from a prompt or `start`, when Ember opened the console. Batch files and compatibility mode always use the Windows programs, as does any name whose application is missing.

### Updates, Setup and private sessions

- Run `update self` from a shell started in PowerShell 7. From 0.2.5, update once from Windows CMD, Windows PowerShell or Setup.
- Start a later update after one was cut short by a power failure.
- Show the installed version in Windows Settings after a self-update.
- List the processes that keep `cmd-rs.exe` open in Setup. Change options while the shell runs.
- Keep a newer installed version when an older Setup runs. Return from `--uninstall --quiet` once the removal has finished.
- Repair the private copy used by `/session` and remove copies unused for 14 days.
- Load `mpr.dll` and other system libraries from System32 only, never from the folder of a portable copy.
- Attach build provenance to releases. Check a download with `gh attestation verify cmd-rs-x64.exe --repo phoenixxlabs/cmd-rs`.

### Session recovery

- Resume closed enhanced windows with `session restore`, `cmd-rs.exe --restore` or the Resume cmd-rs shortcut.
- Offer native Claude Code, Codex and xmas resume commands after an interrupted session. Nothing runs automatically.
- Save named checkpoints and restore local folders, the pushd stack and suggestions from existing history. Undo a restore without replaying commands.
- Set `CMDRS_RECOVERY=0` before launch to disable recovery. Use `session off` for one window.

## 0.2.5

- Detect installed wt-rs automatically when adding its Start menu shortcut. Browse only when choosing a portable copy.
- Remember the selected copy across repairs and recover from a moved or missing executable without using the Windows Terminal alias.

## 0.2.4

- Use the PhoenixxLabs WPF installer shared with wt-rs. Add maintenance and removal through the same window.
- Preserve selected integrations when upgrading from 0.2.3 and restore files on setup failure.

## 0.2.3

- Enable colour output before printing the welcome in standalone console windows. Use plain text when VT output is unavailable.

- Add PhoenixxLabs Setup with Start menu launchers, an optional desktop shortcut, a Windows Terminal profile, wt-rs integration and a getting started guide.
- Offer a reversible per-account ComSpec setting. Leave Windows system files in place.
- Recalculate the input position after a terminal resize and give long prompts room for commands.
- Compact the welcome screen and show example commands.

## 0.2.1

- Ask before installing an available shell update. Enter declines, and redirected input or output only checks.
- Fall back to the PhoenixxLabs CDN for public releases when GitHub is unavailable.

- Add a contributor guide, security policy, issue forms and release checks for both Windows architectures.
- Align alternate stream sizes in `dir /r` with the local date and time format.

## 0.2.0

- Check and install cmd-rs releases with `update self`. Use `--check` for a preview.
- Keep active shells running through upgrades and save the previous executable.
- Read confirmation prompts and reply letters from Windows language resources.
- Return an unsuccessful exit status when recursive directory removal is declined.
- Stop a failed pipeline before launching later stages.
- Wait for GUI installers in batch files and command-line startup commands.
