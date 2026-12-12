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
  and startup commands before running them. Use `/d` to skip AutoRun.
- Interactive history may contain sensitive arguments. See [local files](docs/FILE-FORMATS.md).
- Only an explicit self-update installs a new build. Release checks trust the
  GitHub project, its publishers and the PhoenixxLabs CDN when used as a fallback.
  SHA-256 verifies the downloaded bytes against the selected metadata.
  See [release checks](docs/RELEASE.md) and [recovery](docs/GUIDE.md#recover-a-previous-version).
- Keep Windows system files intact. For isolated trials, use a private
  executable and a temporary session as described in [Windows compatibility](docs/WINDOWS.md).
