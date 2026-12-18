<p align="center">
  <a href="https://phoenixxlabs.com"><img src="docs/images/cmd-rs.png" width="96" height="96" alt="cmd-rs"></a>
</p>

<h1 align="center">cmd-rs</h1>

<p align="center">
  A Windows command shell for batch files and everyday terminal work, written in Rust.
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#licensing">Licensing</a> ·
  <a href="docs/GUIDE.md">User guide</a> ·
  <a href="CHANGELOG.md">What’s new</a>
</p>

Run an existing batch file, search a log with grep, then pass its matches to
a Windows program in the same terminal. **cmd-rs** understands CMD syntax and
includes tools such as grep, awk, sed and ls. You can use it alongside Windows CMD.

<p align="center">
  <a href="docs/images/project-shell.png"><img src="docs/images/project-shell.png" width="960" alt="cmd-rs listing a project, finding two warnings with grep and sorting source filenames in wt-rs"></a>
</p>

## Licensing

**Free for personal and other non-commercial use. Paid work requires a commercial licence.**

I run licensing on trust. There’s one download. The shell never asks for a key or checks whether you’ve paid.

| How you use it | What you need |
| --- | --- |
| Personal scripts, study or a hobby project | Free under [PolyForm Noncommercial 1.0.0](LICENSE) |
| Use by a school, charity or another [qualifying organisation](COMMERCIAL-LICENSE.md#free-use) | Free under the same licence |
| Paid work, including freelance work on your own computer | [Commercial licence](https://phoenixxlabs.com/pricing) |
| A computer owned, leased or managed by a for-profit business | Commercial licence, even for occasional use |
| Evaluating it for your organisation | Up to **3 devices for 30 days** without buying a licence |
| Bundling it commercially with a product, image or service | [Separate written agreement](COMMERCIAL-LICENSE.md#redistribution) |

One licence covers cmd-rs and every other program I publish under these terms.
Device licences are a one-off purchase. Site licences renew yearly.

[Compare prices](https://phoenixxlabs.com/pricing) · [Read the licensing guide](COMMERCIAL-LICENSE.md) · [Commercial terms](https://phoenixxlabs.com/terms)

## Get started

Download [cmd-rs Setup](https://github.com/phoenixxlabs/cmd-rs/releases/latest/download/cmd-rs-setup.exe).
Setup picks the x64 or x86 build, installs it for your Windows account and adds
**cmd-rs** and **Getting started** to Start. Open **cmd-rs** to begin in your
home folder. Choose **Continue** to review terminal integration. Use **Modify** or **Uninstall** in Windows Settings to manage the installation.

- **CMD mode** starts a private session with its own `cmd.exe` and child-process PATH.
- **Windows Terminal** adds a profile. Restart Terminal to see it.
- **wt-rs** detects the installed shell. Select **Open in wt-rs** for a dedicated shortcut. Setup finds installed wt-rs automatically. Use **Browse** for a portable copy.
- **Account ComSpec** is off by default. It changes which shell applications using
  that variable start. Sign out and back in to refresh it. Clear the option to undo it.
  System files, global PATH and applications using absolute paths stay unchanged.

For a portable copy, choose `cmd-rs-x64.exe` or `cmd-rs-x86.exe` from the
[release assets](https://github.com/phoenixxlabs/cmd-rs/releases/latest) and
save it in a writable folder. These executables launch the shell directly.

To build from source on Windows, install Rust with the MSVC toolchain and the
Visual Studio C++ build tools. Run these commands in PowerShell from the checkout.

```powershell
cargo build --locked --release
.\target\release\cmd-rs.exe
```

Run `install.cmd` to copy that build to `%LOCALAPPDATA%\Programs\cmd-rs\cmd-rs.exe`.
This source installation script leaves Windows CMD, your PATH and the system ComSpec setting alone.

## Try it

```bat
for %f in (*.rs) do @echo %f
dir /b src | grep shell
man grep
largest --all -n 10
largest --raw --all --progress
largest --allocated --min 1G C:\
largest --watch -n 5
largest --all --reuse --progress
largest --clear
update self --check
```

Press **Tab** to complete a command, argument, or path. Press it again to
cycle matches, or use **Shift+Tab** to go backwards. In the enhanced editor,
a second Tab on a unique folder completes an entry inside it.

- Type `ls -` and press **Tab** for `-l`, then again for `-a`. Use `ls --` for long options.
- At the start of a command, Tab cycles runnable commands and aliases. Use `./` or `.\` to start a path.
- Type `git sta` and press **Tab** for `git status`. Common Git, Cargo, npm and pnpm subcommands are built in.
- Type `ls --color=n` and press **Tab** for `ls --color=never`.
- Use `cd` to complete folders only. After `ls -- `, Tab treats dash-prefixed names as paths.
- If nothing runnable matches, Tab completes a file name.

Option completion uses cmd-rs's built-in command help. Press **Ctrl+R** to
search history, **Right** to accept a visible suggestion, or **Ctrl+Right**
to take one word. **End** moves the cursor without accepting a suggestion.

Use `cmd-rs.exe /d /c build.cmd` to run a batch file and exit.

Use `largest` to [find large files](docs/GUIDE.md#find-large-files) without printing the entire directory tree.

Applications can [bundle cmd-rs as a detached scanner](docs/SCANNER.md) and receive
live previews, partial-result warnings and refreshed rankings over pipes.

## Pick up where you left off

Open **Resume cmd-rs** from Start or type **`session restore`** at an enhanced
prompt to reopen the last available closed session. Use `session list` to see
other windows and named saves. For example, before switching projects, run
`session save website`. Later, run `session restore website` or start a new
window with `cmd-rs.exe --restore website`. Use `session undo` to go back.

Recovery restores local folders and recent suggestions without running old
commands. If you closed the tab during Claude Code or Codex, press **Right**
to fill the suggested resume command, then **Enter** to run it. Without an
explicit conversation ID, choose the chat in the tool's picker.
See [session recovery](docs/GUIDE.md#session-recovery) for retention,
privacy controls and limitations.

Use `man grep` to check the available flags. Here `grep -c` counts the lines containing `WARN` in a sample build log.

<p align="center">
  <a href="docs/images/grep-help.png"><img src="docs/images/grep-help.png" width="960" alt="Built-in grep help and a count of two matching lines in build.log"></a>
</p>

## Updates

Run **`update self`** to check GitHub for the latest stable release, with the
PhoenixxLabs CDN as a fallback. From 0.2.1, review the version and source, then
type **Y** to install or press **Enter** to decline. Use `update self --check`
for a read-only check on any version with the updater. In 0.2.0, `update self`
installs immediately if a newer version is available.

Open a new shell for the new version. Your current shell keeps running. A copy of the old
executable stays beside the new one for [recovery](docs/GUIDE.md#recover-a-previous-version).

The CDN mirrors public releases only. Private releases require repository access and a signed-in GitHub CLI.
Running `update` alone checks Windows, applications and games without installing anything.

## Compatibility

The project is tested against Microsoft CMD on Windows 11, including x86 and x64
processes. A 32-bit process on Windows 11 doesn't establish compatibility with an
older 32-bit Windows installation. Keep Windows CMD available for servicing and
for applications that use its absolute path.

[Using a private shell session](docs/GUIDE.md#private-sessions) · [Reporting a difference](docs/GUIDE.md#reporting-a-difference)

## Project notes

- [Contributing](CONTRIBUTING.md) · [Security policy](SECURITY.md) · [Windows compatibility](docs/WINDOWS.md)
- [Architecture](docs/ARCHITECTURE.md) · [File formats](docs/FILE-FORMATS.md) · [Third-party notices](docs/THIRD-PARTY.md)
- [Building a release](docs/RELEASE.md) · [Version history](CHANGELOG.md)

Copyright © 2026 Phoenixx. This project is source-available under
[PolyForm Noncommercial](LICENSE) and a separate [commercial licence](COMMERCIAL-LICENSE.md).
