# Bundle the cmd-rs scanner on Windows

Use the same `cmd-rs.exe` as the interactive shell. Scanner v1 runs the
`largest` directory engine directly, before shell initialization. It never
executes a command string. No service or separate scanner DLL is needed.

Bundle a trusted executable at a fixed path in your application, along with
the [licence](../LICENSE) and [commercial terms](../COMMERCIAL-LICENSE.md).
Use an absolute executable path. Avoid PATH lookup in a user-selected folder.

## Start a session

Use `DETACHED_PROCESS` (0x00000008), pipe stdin and stdout and either drain
stderr separately or redirect it to null. A hidden console can still create
a console host. Do not combine the detached flag with a new console.
Keep the process at the caller's privilege level.

This example uses Python on Windows. It requests two rankings for the
current directory, then closes the input pipe. The timeout bounds the example.
A GUI should continuously drain the output on a worker thread.

```python
from pathlib import Path
import subprocess

scanner = Path(__file__).resolve().parent / "tools" / "cmd-rs.exe"
result = subprocess.run(
    [scanner, "--scanner-v1", "--top", "10"],
    input=b"r", capture_output=True, timeout=60,
    creationflags=subprocess.DETACHED_PROCESS, check=True,
)
lines = result.stdout.decode("utf-8").splitlines()
if not lines or lines[0] != "cmd-rs scanner 1":
    raise RuntimeError("Unsupported cmd-rs scanner")
for line in lines[1:]:
    print(line)
```

| Argument | Meaning |
| --- | --- |
| `--root PATH` | Absolute directory. Repeat for multiple roots. Defaults to the working directory. |
| `--file-search visible` or `--file-search hidden` | Explorer RS filename search. Skip system and offline entries and the folder-local Trash. The second option includes hidden entries. A file with several hard links is listed under each name the same rules allow: a name inside a hidden, system or Trash folder is left out like any other file there. Both take a fresh snapshot for every request. Omit this option for ordinary storage analysis. |
| `--all` | All fixed local drives. Mutually exclusive with explicit roots. |
| `--top N` | 1 to 10,000 results, default 10. |
| `--min SIZE` | Minimum bytes, with optional K, M or G suffix. |
| `--threads N` | 1 to 32 workers. Omit to select automatically. |
| `--allocated` | Rank by allocated space. Default is logical size. |

Set the child environment variable `CMDRS_LARGEST_NAME` to a literal
case-insensitive filename substring. Clear it for an unfiltered scan.
Start another process when changing the query, roots or ranking mode.

## Read the wire format

Expect the exact first line `cmd-rs scanner 1`. Reject a missing or different
greeting and apply a startup timeout. This handshake identifies the protocol
independently of the shell release. Input and output must be pipes.
Invalid startup arguments exit with code 2.

Read UTF-8 lines, accepting LF or CRLF. The first scan starts immediately.
Treat each response as a separate ranking.

| Record | Client action |
| --- | --- |
| `largest: scanning ...` | Optional progress text for display. |
| `largest: preview` through `largest: end preview` | Replace provisional rows. Each preview has at most 50 rows. |
| `largest: finished in ...` | Full traversal summary for display. |
| `largest: refreshed` | The cached ranking was refreshed. |
| `BYTES<TAB>PATH` | Unsigned decimal size and absolute path. Split at the first tab. Outside a preview, collect as a final row. |
| `largest: done STATUS MS` | Commit the final rows, including an empty set. STATUS 0 means complete, 1 means partial. MS is elapsed milliseconds. |

Check status on every response, including cached refreshes. A successful
process exit alone does not imply complete results. Treat EOF before a
completion record as a failed request. Discard incomplete frames. Paths are
display data, never command lines. Windows names that cannot be represented
as UTF-8 can lose information during conversion.

After completion, write one byte without a newline and flush. Send `r` to
apply directory changes or `f` to rebuild the ranking. Overflow or unavailable
monitoring can turn a refresh into a full scan. Close stdin after completion
to release the watches and exit. To cancel immediately, terminate only your
own child, wait for it and ignore any queued results for the cancelled scan.
