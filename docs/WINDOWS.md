# Windows compatibility

## Supported configurations

The release has x64 and x86 builds. Both run in Windows 11 tests. The x86
tests use WOW64. Native Windows 7, 8, 8.1, 10 and ARM64 still need separate trials.
The updater uses Windows PowerShell and a writable local installation folder.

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

## Testing a change

Build the release first. In a disposable Windows environment, run
`python tests/compat_legacy.py`, `python tests/compat_survey.py` and
`python tests/compat_files.py`. For console behaviour, run
`python tests/console/runner.py` after building the debug executable with
`cargo build`. See [contributing](../CONTRIBUTING.md) for the Rust tests.

For compatibility reports, distinguish processor architecture from the
operating system version. A successful installer run does not establish
compatibility with Windows servicing or with every legacy script.
