# Contributing to cmd-rs

A useful compatibility report can be as small as one command. Include a
reproducible example with invented filenames and the exit code from each shell.

## Development setup

Use Windows with the MSVC C++ build tools, Windows SDK and rustup.
[rust-toolchain.toml](rust-toolchain.toml) pins the Rust version, which Cargo installs on first use.
Python 3.11 or newer runs the optional comparison suites.

```powershell
git clone https://github.com/phoenixxlabs/cmd-rs.git
cd cmd-rs
cargo build --locked --release
.\target\release\cmd-rs.exe /d /c echo ready
```

The checkout is enough to build and test the shell. Leave the system interpreter
available as a reference. See the [source map](docs/ARCHITECTURE.md#source-map)
and [Windows guide](docs/WINDOWS.md).

## Before opening a pull request

```powershell
.\scripts\check.ps1          # everything CI runs, the same way, in about 25 minutes
.\scripts\check.ps1 code     # formatting, Clippy, Rust tests and notices
```

[The script](scripts/check.ps1) is all that CI runs. It sets PATH, the user name and
other surroundings itself, so a pass here should mean a pass there. Add new test
suites to it rather than to the workflow.


- Add a small regression case for behaviour changes. Preserve intentional line
  endings, spaces and control characters in batch fixtures.
- Compare stdout, stderr, exit status and file effects. State which architecture,
  language and Windows build you used. Check the actual executable for nested calls.
- Keep Unix extensions opt-in in compatibility mode. Test a failing command as
  well as the success path.
- Use a disposable VM for installer, session and system integration trials.
  Keep third-party packages, logs and personal data out of the repository.
- Describe user-visible changes under [Unreleased](CHANGELOG.md#unreleased).

## Commit style

Use a short imperative subject and one logical change per commit. Mention significant
AI assistance in the pull request description. Review and test every submitted change.

## Reporting bugs

Use the issue forms for ordinary defects and feature requests. Read the
[security policy](SECURITY.md) before sharing a sensitive report.
See the [release guide](docs/RELEASE.md) for packaging and update checks.

## Licensing of contributions

cmd-rs is dual-licensed: free under PolyForm Noncommercial 1.0.0 and
paid under a commercial licence (see [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md)).
To keep that possible, by submitting a contribution you confirm that:

1. you wrote it, or have the right to submit it;
2. you grant the maintainer a perpetual, worldwide, non-exclusive,
   royalty-free, irrevocable licence to use, modify, sublicense and
   distribute your contribution under the project's licences, including
   commercial licences;
3. you keep the copyright in your contribution.

Add a `Signed-off-by:` line to your commits (`git commit -s`) to confirm this.
