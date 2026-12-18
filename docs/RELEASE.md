# Releasing cmd-rs

## Prepare

Use a clean Windows checkout and the [development tools](../CONTRIBUTING.md#development-setup).
Update the package version, lockfile, application manifest and changelog together.
Use a stable three-part version. The tag must be that version prefixed by `v`.

Run the contributor checks. Review the staged paths and commit identities before
pushing. Exclude local logs, shell histories, private machine details, VM images,
credentials and deployment notes. Check both executable files for build paths.

## Build and package

Use the .NET Framework 4.8 compiler and WPF assemblies included with Windows.
Run the following commands in a disposable Windows build environment.

```powershell
.\scripts\build-release.ps1
$package = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
.\scripts\package-release.ps1 -Tag ("v" + $package.packages[0].version)
python -B tests/console/recovery.py dist/cmd-rs-x64.exe
python -B tests/console/recovery.py dist/cmd-rs-x86.exe
```

The build remaps local source paths. Packaging checks the Cargo and manifest
versions, dependency notices, executable version and processor architecture.
It writes `cmd-rs-setup.exe`, `cmd-rs-x64.exe`, `cmd-rs-x86.exe` and `SHA256SUMS` to `dist`.
Use `.\scripts\measure-memory.ps1 -Executable .\dist\cmd-rs-x64.exe` for an
optional local comparison with Microsoft CMD. Record the machine configuration
and workload with any measurements.

## Publish

Push a version tag only for a reviewed commit. The release workflow runs every
CI check on that commit. If all pass, it puts the files they tested in a
**draft**, with a signed record of the run that built them. Confirm that record with
`gh attestation verify dist\cmd-rs-x64.exe --repo phoenixxlabs/cmd-rs`. Review the draft's files and notes, including the two Required Notice lines
from [LICENSE](../LICENSE). Verify the SHA-256 digest and size of each executable.
Check the Setup options, review screen, home directory, shortcuts, profile JSON and removal in a disposable Windows account. Confirm that a custom user ComSpec survives setup and removal.
Use **Launch cmd-rs** in a fresh classic console with VT processing initially off. Check the welcome for literal escape sequences, then resize before typing the first command.
Download both builds in a test VM and check interactive startup, batch exit codes,
updates from the preceding version and recovery after an interrupted download.

Publish a stable release as latest when the tests are complete. Confirm that
`update self --check` on the preceding build offers the new version and that
the published build reports itself current. Avoid replacing assets on an existing
version. Ship a new version for a correction.

## Public mirror

The PhoenixxLabs server polls GitHub's public latest release every five minutes.
There is no CDN upload job or deployment credential in this repository.
The sync checks both architectures and their GitHub digests before advancing
`https://cdn.phoenixxlabs.com/cmd-rs/latest.json`. Private releases stay on GitHub.
After a public release, compare the live manifest with the GitHub asset digests.

## Offline update and Setup tests

These run in temporary folders. They change no installation, registry value or
profile, and contact no server. CI runs them on the packaged files.

```powershell
python -B tests/update_fixture.py dist/cmd-rs-x64.exe dist/cmd-rs-x86.exe target/updates
python -B tests/self_update.py target/updates
python -B tests/update_cdn.py target/updates
python -B tests/installer_private.py dist/cmd-rs-x64.exe dist/cmd-rs-x86.exe
```

[The fixture](../tests/update_fixture.py) needs a new folder outside Windows. It
compiles [a stand-in for GitHub CLI](../tests/release_fixture.cs) and
[one for a newer release](../tests/release_probe.cs), version 99.0.0, with the C#
compiler of the Windows .NET Framework. [The update harness](../tests/self_update.py)
then updates the two builds under test, including failures and rollback.
[The transport checks](../tests/update_cdn.py) replace the web requests of the
embedded script. [The Setup checks](../tests/installer_private.py) compile Setup
against private folders and a private registry file.

Test the real release metadata and asset downloads separately. Run
[sandbox-setup.ps1](../tests/sandbox-setup.ps1) in Windows Sandbox for the
released Setup file itself.
