# Changes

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
