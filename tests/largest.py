"""Offline largest checks against either packaged Windows architecture."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

exe = Path(sys.argv[1]).resolve(strict=True)
count = 0


def run(args, code=0):
    global count
    result = subprocess.run(f'"{exe}" /d /c largest {args}', cwd=root, timeout=15,
                            env=dict(os.environ, CMDRS_BRIDGE='1', PATH=''), capture_output=True)
    assert result.returncode == code, (args, result.returncode, result.stderr)
    count += 1
    return result


with tempfile.TemporaryDirectory(prefix='cmdrs largest ') as tmp:
    root = Path(tmp)
    (root / 'a folder').mkdir()
    (root / 'empty').mkdir()
    for name, size in [('a folder/a.bin', 4097), ('second', 1024), ('third', 1024), ('zero', 0)]:
        (root / name).write_bytes(bytes(size))
    expected = [b'4097', b'1024', b'1024', b'0']
    one = run('-b -j 1')
    assert [line.split(b'\t')[0] for line in one.stdout.splitlines()] == expected
    assert not one.stderr
    assert run('-b -j 8 --progress').stdout == one.stdout
    assert run('-n 2 -b').stdout.splitlines()[-1].endswith(b'\\second')
    assert run('-b --min 1K').stdout.splitlines() == one.stdout.splitlines()[:3]
    assert run('--min 1G').stdout == run('empty').stdout == b''
    assert run('"a folder"').stdout.startswith(b'4.00 KiB\t')
    assert run('-b second third second').stdout.splitlines() == one.stdout.splitlines()[1:3]
    raw = run('--raw --progress -b .')
    assert raw.stdout == one.stdout and b'using directory scan' in raw.stderr
    fallback = run('--mft --progress -b .')
    assert b'using directory scan' in fallback.stderr and fallback.stdout == one.stdout
    partial = run('missing second -b', 1)
    assert b'incomplete scan' in partial.stderr and partial.stdout.splitlines() == one.stdout.splitlines()[1:2]
    for invalid in ('-n 0', '-n 10001', '-j 33', '--all .', '--min bad', '--unknown'):
        assert not run(invalid, 1).stdout
    usage = run('--help').stdout
    assert b'largest' in usage and b'-all' in usage
    for form in ('help', '-help', '-h', '/?', '--all -h'):
        assert run(form).stdout == usage, form
    for form in ('all', '-all', '--all'):
        assert b'explicit paths' in run(form + ' .', 1).stderr
    assert run('-bytes -top 2 -threads 2 -min 1K -plain -quiet').stdout == run('-b -n 2').stdout
    assert run('-clear').stdout == b''
    for name in ('all', 'help', '--help', '-h', '-all'):
        path = root / name
        path.write_bytes(b'abc')
        assert run('-b -- ' + name).stdout.startswith(b'3\t')
        assert run('"' + name + '" -b').stdout.startswith(b'3\t')
        path.unlink()
    for i in range(50):
        folder = root / str(i)
        folder.mkdir()
        (folder / 'test.bin').write_bytes(bytes(100 + i))
    assert run('-j 1 -n 35 -b').stdout == run('-j 16 -n 35 -b').stdout
    assert b'Usage: largest' in run('--help').stdout

    # Cross a native directory buffer boundary and share nested jobs between
    # workers. The oracle comes from the bytes we wrote, not a second walk.
    base = root / 'tree'
    base.mkdir()
    expected = []
    for i in range(1300):
        sub = base if i < 1000 else base / str(i % 37) / 'deep'
        sub.mkdir(parents=True, exist_ok=True)
        p = sub / f'file-{i:04}.bin'
        n = (i * 47) % 257
        p.write_bytes(bytes(n))
        expected.append((n, str(p.relative_to(base))))
    os.link(base / 'file-0001.bin', base / 'hardlink')
    expected.append((47, 'hardlink'))
    expected.sort(key=lambda item: (-item[0], item[1]))
    for workers in (1, 8, 32):
        rows = run(f'tree -n 2000 -b -j {workers}').stdout.splitlines()
        actual = [(int(n), path.split(b'\\tree\\', 1)[1].decode('ascii'))
                  for n, path in (row.split(b'\t', 1) for row in rows)]
        assert actual == expected, (workers, len(actual))

    # Use a sparse file to test 64-bit lengths without allocating gigabytes.
    sparse = root / 'hole.bin'
    sparse.touch()
    if subprocess.run(['fsutil.exe', 'sparse', 'setflag', sparse], capture_output=True).returncode == 0:
        with sparse.open('r+b') as f:
            f.seek((5 << 30) - 1)
            f.write(b'1')
            f.flush()
            os.fsync(f.fileno())
        assert run('-b --min 4G').stdout.startswith(b'5368709120\t')
        single = run('--allocated hole.bin -b').stdout
        used = int(single.split(b'\t')[0])
        assert 0 < used < (1 << 20), used
        assert single in run('--allocated . -b -n 2000').stdout
        assert run('--allocated --min 4G').stdout == b''
    else:
        print('Sparse fixture unavailable on this volume')

print(f'{exe.name}: {count} largest runs passed')
