# Security policy

## Supported versions

The latest stable release receives fixes. Run `cmd-rs.exe --cmd-rs-version`
to identify your version and architecture.

## Reporting a vulnerability

Send a private report to [PhoenixxLabs](mailto:phoenixx@phoenixxlabs.com)
with the subject **cmd-rs security report**. Keep security reports out of public
issues and pull requests.

Include the version, Windows build, shell mode, impact and the smallest example
you can share safely. Use invented paths, filenames and values. Leave out
credentials, full environment listings, command histories and private scripts.

## What to review

- Batch files and commands run with the caller's privileges. Review scripts
  and startup commands before running them.
- Two things run commands when the shell starts: the AutoRun registry values
  that Windows CMD also reads and, in an enhanced window, the file `.cmdrsrc` in
  your profile folder.
  Anything that can write to your profile can change that file. Use `/d` to skip
  both. `.cmdrs_motd` is only displayed. See [local files](docs/FILE-FORMATS.md).
- Interactive history may contain sensitive arguments. See [local files](docs/FILE-FORMATS.md).
- Only an explicit self-update installs a new build. Release checks trust the
  GitHub project, its publishers and the PhoenixxLabs CDN when used as a fallback.
  SHA-256 verifies the downloaded bytes against the selected metadata.
  Releases from 0.2.6 on also carry a signed record of the workflow run that
  built them. The updater does not read it. Check a download yourself with
  `gh attestation verify cmd-rs-x64.exe --repo phoenixxlabs/cmd-rs`.
  The executables are not code signed.
  See [release checks](docs/RELEASE.md) and [recovery](docs/GUIDE.md#recover-a-previous-version).
- Keep Windows system files intact. For isolated trials, use a private
  executable and a temporary session as described in [Windows compatibility](docs/WINDOWS.md).
