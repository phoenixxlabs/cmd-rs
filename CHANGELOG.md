# Changes

## 0.2.6 (unreleased)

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
