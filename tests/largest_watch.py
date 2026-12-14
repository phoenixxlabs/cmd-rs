"""Live ranking checks. Compare each observed update with a new one-shot scan."""
from pathlib import Path
import os
import queue
import subprocess as sp
import sys
import tempfile
import threading
import time

exe = Path(sys.argv[1]).resolve(strict=True)
env = dict(os.environ, CMDRS_BRIDGE='1', PATH='')
with tempfile.TemporaryDirectory(prefix='largest live ') as tmp:
    base = Path(tmp)
    root = base/'scan'
    root.mkdir()
    files = root/'batch'
    files.mkdir()
    for i in range(320):
        (files/str(i)).write_bytes(bytes(i))
    (root/'backup').write_bytes(b'1')
    cmd = f'"{exe}" /d /c largest -b -n 1'
    observed = queue.Queue()
    elapsed = []
    with sp.Popen(cmd+' --watch', cwd=root, env=env, stdout=sp.PIPE, stderr=sp.PIPE) as p:
        def read():
            for row in p.stdout:
                if row.strip():
                    observed.put(row.strip())
            observed.put(None)

        threading.Thread(target=read, daemon=True).start()

        def check(change):
            start = time.perf_counter()
            change()
            line = observed.get(timeout=10)
            if line is None:
                raise AssertionError(p.stderr.read())
            elapsed.append(round((time.perf_counter()-start)*1000, 1))
            fresh = sp.check_output(cmd, cwd=root, env=env, timeout=10).strip() or b'(no matches)'
            assert line == fresh, (line, fresh)

        try:
            check(lambda: None)
            new = root/'new file'
            check(lambda: new.write_bytes(bytes(700)))
            check(lambda: new.write_bytes(bytes(33)))
            check(lambda: new.write_bytes(bytes(701)))
            check(lambda: new.rename(root/'renamed'))
            check(lambda: (root/'renamed').unlink())
            check(lambda: files.rename(root/'moved'))
            check(lambda: (root/'moved').rename(base/'outside'))
            check(lambda: (root/'backup').unlink())
            check(lambda: (base/'outside').rename(files))
            check(lambda: (files/'319').unlink())
        finally:
            p.kill()
            p.wait(timeout=10)
    print(exe.name, len(elapsed), 'snapshots matched, initial and change times (ms)', elapsed)
