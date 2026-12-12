"""Paired Unicode command and file checks. Run in a disposable Windows guest."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def cases():
    for text in ["caf\u00e9", "Gr\u00fc\u00dfe", "\u041f\u0440\u0438\u0432\u0435\u0442",
                 "\u6771\u4eac", "\u03b1\u03b2\u03b3", "e\u0301", "A\U0001f680B"]:
        for line in [
            "echo %VALUE%",
            "echo !VALUE!",
            'if /i "%VALUE%"=="%UPPER%" echo match',
            "echo %VALUE:~0,1%",
            "echo %VALUE:~-1%",
            "echo %VALUE:~1,-1%",
            'echo %VALUE%>"%VALUE%.txt"',
            'copy /y "%VALUE%.txt" "second %VALUE%.txt"',
            'ren "%VALUE%.txt" "new %VALUE%.txt"',
            'dir /b "*.txt"',
            'for %i in (*.txt) do @echo [%~ni]',
            'if exist "%VALUE%.txt" echo found',
            'md "sub %VALUE%" && cd "sub %VALUE%" && cd',
            'echo %VALUE%|findstr.exe /r "."',
        ]:
            yield text, line


def run(shell, folder, text, line):
    folder.mkdir()
    (folder / (text + ".txt")).write_bytes(b"original")
    env = dict(os.environ, VALUE=text, UPPER=text.upper(), ComSpec=str(shell), CMDRS_BRIDGE="0")
    p = subprocess.run(f'"{shell}" /d /u /v:on /c {line}', cwd=folder, env=env,
                       input=b"", capture_output=True, timeout=10)
    files = {str(f.relative_to(folder)): f.read_bytes().hex() if f.is_file() else None
             for f in folder.rglob("*")}
    return [p.returncode, p.stdout.hex(), p.stderr.hex(), files]


if __name__ == "__main__":
    reference, candidate, report = map(Path, sys.argv[1:])
    differences = []
    with tempfile.TemporaryDirectory(prefix="Unicode lab ") as root:
        for number, (text, line) in enumerate(cases(), 1):
            pair = []
            for i, shell in enumerate((reference, candidate)):
                path = Path(root) / "sample"
                pair.append(run(shell, path, text, line))
                path.rename(Path(root) / f"saved-{number}-{i}")
            if pair[0] != pair[1]:
                differences.append(dict(value=text, command=line, reference=pair[0], candidate=pair[1]))
    report.write_text(json.dumps(dict(total=number, differences=differences), indent=2))
    print(number, "Unicode comparisons,", len(differences), "differences")
    sys.exit(bool(differences))
