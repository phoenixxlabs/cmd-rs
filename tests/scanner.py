"""Exercise the public scanner interface using only a temporary directory."""
import ctypes
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

exe = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(prefix="scanner & 100% ") as temp:
    root = Path(temp)
    name = "report & ^ %PATH% \u56fe"
    sample = root / (name + ".bin")
    sample.write_bytes(bytes(2345))
    (root / "other").write_bytes(bytes(9999))

    def scan(*args, commands=b"", code=0, query=""):
        result = sp.run([exe, "--scanner-v1", *args], cwd=root, input=commands,
                        capture_output=True, timeout=15, creationflags=sp.DETACHED_PROCESS,
                        env=dict(os.environ, CMDRS_LARGEST_NAME=query, CMDRS_BRIDGE="0", PATH=""))
        assert result.returncode == code, (result.returncode, result.stderr)
        lines = result.stdout.decode("utf-8").splitlines()
        if code:
            assert not lines
            return []
        assert lines[0] == "cmd-rs scanner 1", lines
        frames = []
        rows = []
        preview = False
        for line in lines[1:]:
            if line == "largest: preview":
                preview = True
            elif line == "largest: end preview":
                preview = False
            elif line.startswith("largest: done "):
                assert not preview and line.split()[2] == "0", line
                frames.append(rows)
                rows = []
            elif not preview and not line.startswith("largest: "):
                size, path = line.split("\t", 1)
                rows.append((int(size), Path(path)))
        assert not rows
        return frames

    assert scan("--root", root, "--top", "1", "--threads", "2", commands=b"rf",
                query=name.upper()) == [[(2345, sample)]] * 3
    assert scan("--min", "5K") == [[(9999, root / "other")]]
    assert scan("--allocated", "--top", "1")[0][0][0] >= 0
    for bad in [("--root", "."), ("--top", "0"), ("--threads", "33"),
                ("--all", "--root", root), ("/c", "echo wrong>unexpected")]:
        scan(*bad, code=2)
    assert not (root / "unexpected").exists()
    # every name of a file with several is shown or not by the folders that name is in
    tree = root / "names"
    for folder in ["open/deep", "hidden/deep", "system", ".explorer-trash"]:
        (tree / folder).mkdir(parents=True)
    set_attributes = ctypes.windll.kernel32.SetFileAttributesW
    set_attributes.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32]
    assert set_attributes(str(tree / "hidden"), 2) and set_attributes(str(tree / "system"), 4)
    first = tree / "open" / "one.bin"
    first.write_bytes(bytes(70000))
    others = [tree / name for name in ["open/deep/two.bin", "hidden/three.bin", "hidden/deep/four.bin", "system/five.bin", ".explorer-trash/six.bin"]]
    for other in others:
        os.link(first, other)
    def names(*args):
        return sorted(path for _, path in scan("--root", tree, *args)[0])
    assert names("--file-search", "visible") == sorted([first, others[0]])
    assert names("--file-search", "hidden") == sorted([first, *others[:3]])
    assert names() == sorted([first, *others])
    # a folder asked for by name is searched, whatever it is in or how it is marked
    assert sorted(p for _, p in scan("--root", tree / "hidden", "--file-search", "visible")[0]) == sorted(others[1:3])
    print("Scanner v1: names of one file in hidden, system and trash folders")
    print("Scanner v1: literal filter, refresh, rescan, EOF, allocation and rejected arguments")
