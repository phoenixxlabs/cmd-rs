"""Test same-shell rankings against fresh scans after independent filesystem changes."""
import os
from pathlib import Path
import queue
import re
import subprocess as sp
import sys
import tempfile
import threading
import time

exe = Path(sys.argv[1]).resolve(strict=True)
env = dict(os.environ, CMDRS_BRIDGE='1', PROMPT='@@')
with tempfile.TemporaryDirectory(prefix='cmdrs-reuse-') as tmp:
    base = Path(tmp)
    root = base/'tree'
    root.mkdir()
    for i in range(300):
        (root/str(i)).write_bytes(bytes(i))
    with sp.Popen([exe, '/q', '/d'], cwd=base, stdin=sp.PIPE, stdout=sp.PIPE,
                  stderr=sp.STDOUT, env=env) as proc:
        lines = queue.Queue()

        def reader():
            for line in proc.stdout:
                lines.put(line.strip())
            lines.put(None)

        threading.Thread(target=reader, daemon=True).start()

        def command(cmd):
            proc.stdin.write((cmd + '\r\necho END-TEST\r\n').encode())
            proc.stdin.flush()
            result = []
            while True:
                line = lines.get(timeout=15)
                assert line is not None
                if line.endswith(b'END-TEST'):
                    return b'\n'.join(result)
                result.append(line)

        times = []

        def check(hit=True, opts='-n 3'):
            args = 'largest -b tree ' + opts
            start = time.perf_counter()
            out = command(args+' --reuse --progress')
            ms = (time.perf_counter()-start)*1000
            assert (b'updated session ranking' in out) == hit, out
            if hit:
                times.append(round(ms, 2))
            fresh = sp.check_output([exe, '/d', '/c', args], cwd=base, env=env, timeout=15)
            assert re.findall(rb'\d+\t[^\n]+', out) == fresh.splitlines(), (out, fresh)
            return [int(row.split(b'\t')[0]) for row in fresh.splitlines()]

        try:
            check(False)
            if '--stress' in sys.argv:
                group = base/'incoming'
                group.mkdir()
                for i in range(2000):
                    sub = group/str(i % 40)
                    sub.mkdir(exist_ok=True)
                    (sub/str(i)).write_bytes(bytes(i+1))
                group.rename(root/'moved')
                assert check() == [2000, 1999, 1998]
                (root/'moved').rename(root/'renamed')
                assert check() == [2000, 1999, 1998]
                (root/'renamed').rename(group)
                assert check(False) == [299, 298, 297]
                print('2,000 files moved in, renamed and moved out')
                # The shell is idle. This exceeds a single 64 KiB notification buffer.
                for i in range(6000):
                    (root/(f'storm{i:05}-'+'x'*96)).write_bytes(bytes(i % 7))
                (root/'last').write_bytes(bytes(12000))
                assert check(False) == [12000, 299, 298]
                print('6,000 file burst forced rescan, final write found')
                special = root/'original'
                special.write_bytes(bytes(18000))
                alt = root/'linked'
                os.link(special, alt)
                assert check() == [18000, 18000, 12000]
                special.write_bytes(bytes(24000))
                assert check() == [24000, 24000, 12000]
                alt.write_bytes(bytes(20))
                assert check() == [12000, 299, 298]
                print('Hard link growth and shrink matched independent byte counts')
                alt.unlink()
                special.unlink()
                (root/'last').unlink()
            check()
            new = root/'file with spaces'
            new.write_bytes(bytes(600))
            check()
            new.write_bytes(bytes(100))
            check()
            new.write_bytes(bytes(700))
            new.rename(root/'renamed')
            check()
            (root/'renamed').unlink()
            check()
            sub = base/'group'
            sub.mkdir()
            (sub/'hit').write_bytes(bytes(900))
            sub.rename(root/'group')
            check()
            (root/'group').rename(sub)
            check()
            check(True, '-n 7')
            check(False, '--min 295')
            check(True, '--min 295')
            check(False, '--allocated')
            check(True, '--allocated')
            command('largest --clear')
            check(False)
            root.rename(base/'old')
            root.mkdir()
            (root/'replacement').write_bytes(bytes(400))
            check(False)
            check()
            command('largest --clear')
            assert b'without --watch' in command('largest --reuse --watch tree')
            proc.stdin.write(b'exit 0\r\n')
            proc.stdin.flush()
            assert proc.wait(timeout=5) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        print(exe.name, 'session rankings matched, reuse round trips (ms)', times)
