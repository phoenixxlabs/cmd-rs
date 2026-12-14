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

Push a version tag only for a reviewed commit. The release workflow builds a
**draft**. Review its files and notes, including the two Required Notice lines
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

## Offline update tests

[The update harness](../tests/self_update.py) uses a controlled fixture for the
0.1.99 to 0.2.6 transition. The fixture directory contains `seed` and `release`
subfolders with both architecture-specific builds. Compile
[release_fixture.cs](../tests/release_fixture.cs) as `GitHub CLI/gh.exe` and
[release_probe.cs](../tests/release_probe.cs) as `probe.exe` inside that
directory. Use the Windows .NET Framework C# compiler. Keep the test directory
outside Windows and separate from the real GitHub CLI installation.

Copy `src/unix/update.ps1` into the fixture root and keep `tests/console/conpty.py`
alongside the tests. Run `python tests/update_cdn.py PATH_TO_FIXTURE` to simulate
the two transports without contacting either service.

Run `python tests/self_update.py PATH_TO_FIXTURE` in a disposable guest. The
fixture exercises failures and rollback without GitHub credentials. Test the
real release metadata and asset downloads separately.
