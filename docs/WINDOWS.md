# Windows compatibility

## Supported configurations

The release has x64 and x86 builds. Both run in Windows 11 tests. The x86
tests use WOW64. Windows 10 and ARM64 still need separate trials. The Rust
toolchain that builds cmd-rs supports Windows 10 and later, so Windows 7, 8 and
8.1 are not supported.
The updater uses Windows PowerShell 5.1 and a writable local installation folder.
It works from any shell, including PowerShell 7.

## Choosing a shell

| Goal | Command |
| --- | --- |
| Run a script without startup commands | `cmd-rs.exe /d /c build.cmd` |
| Keep the prompt open after a command | `cmd-rs.exe /d /k echo ready` |
| Try a private session for child processes | `cmd-rs.exe /session` |
| Select only ComSpec and PATH in this process tree | `cmd-rs.exe /session:basic` |
| Check for a release in compatibility mode | `cmd-rs.exe --self-update --check` |

An application can name an absolute path to Microsoft CMD. ComSpec and PATH
cannot change that choice. Verify the process path when testing a new caller.
Keep the Windows system copies available for servicing and recovery.

Setup needs every `cmd-rs.exe` from its install folder to be closed before it can
replace or remove that file. It lists the ones that still run, also those without
a window, such as a server that another program started through ComSpec. Changing
only the options works while they run. An older Setup keeps a newer installed
version. `cmd-rs-setup.exe --uninstall --quiet` returns after the removal, with 0
for success and 1 for a problem.

## Testing a change

Build the release first. Run `python tests/compat_legacy.py`,
`python tests/compat_survey.py` and `python tests/compat_files.py`. They compare
`target/release/cmd-rs.exe` with Windows CMD in temporary folders. Use
`--exe PATH` for another build. `python tests/unix/gnu.py` compares the Unix
commands with the tools of Git for Windows, and `python tests/console/runner.py`
types into real consoles. Both use the debug executable from `cargo build`
unless the variable `RS` names another one. CI runs all of these on the release
files. See [contributing](../CONTRIBUTING.md) for the Rust tests.

For compatibility reports, distinguish processor architecture from the
operating system version. A successful installer run does not establish
compatibility with Windows servicing or with every legacy script.
