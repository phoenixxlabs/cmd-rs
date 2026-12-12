# Third-party notices

Setup uses Windows Forms on .NET Framework and bundles an installer and uninstaller built with [NSIS](https://nsis.sourceforge.io/License).

The [Cargo dependency inventory](dependency-notices.txt) is generated from
the locked graph by [update-notices.ps1](../scripts/update-notices.ps1).
The check stops packaging if that graph gains a dependency. Review its licence,
redistribution conditions and required notices before changing the inventory.

The build uses the Rust standard library and the MSVC toolchain. See the
[Rust distribution licences](https://github.com/rust-lang/rust/tree/master/LICENSES).
Windows PowerShell, GitHub CLI, WinGet, Python and the applications used for
compatibility tests are separate programs. Their installers and test data
are excluded from the release.
