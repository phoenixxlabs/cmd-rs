"""Check shared console styling and every registered help page without running the documented commands."""
from pathlib import Path
import os
import re
import subprocess as sp
import sys
import tempfile
import conpty

exe = Path(sys.argv[1]).resolve(strict=True)
base = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv)>2 else None
# (a program on PATH goes before ours, and Git brings its own df, ls and stat)
system = os.environ['SystemRoot']
env = dict(os.environ, CMDRS_BRIDGE='1', CMDRS_RECOVERY='0', PROMPT='$G', PATH=f'{system}\\System32;{system}')
for key in ('NO_COLOR', 'CMDRS_PLAIN', 'LS_COLORS'):
    env.pop(key, None)

with tempfile.TemporaryDirectory(prefix='cmdrs-layout-') as tmp:
    root = Path(tmp)
    (root/'sample.txt').write_bytes(b'alpha\r\nbeta\r\n')
    (root/'example.exe').write_bytes(b'123')

    def pipe(app, cmd):
        p = sp.run(f'"{app}" /d /c {cmd}', cwd=root, env=env, capture_output=True, timeout=12)
        assert b'\x1b' not in p.stdout + p.stderr, cmd
        return p.returncode, p.stdout, p.stderr

    registry = (Path(__file__).resolve().parents[2]/'src/unix/mod.rs').read_text(encoding='utf8')
    registry = registry.split("cmds! { COMMANDS:")[1].split("pub fn lookup")[0]
    names = re.findall(r'^\s*"([^"]+)" => ', registry, re.M)
    assert len(names)>80 and all(re.fullmatch(r'[\w.-]+|\[', name) for name in names), names
    for name in names:
        command = 'man '+name
        result = pipe(exe, command)
        assert result[0]==0 and result[1].startswith(b'Usage: '), (name,result)
        if base:
            assert result == pipe(base,command), name
    print('Help pages checked', len(names), 'baseline compared', bool(base), flush=True)

    commands = ['ls -lh','ls -1','stat -c %s sample.txt','du -h','largest -b',
                'largest','cat sample.txt','grep alpha sample.txt','head -n 1 sample.txt',
                'tail -n 1 sample.txt','ls missing','echo hello','dir /b','wc -c sample.txt']
    for command in commands:
        result = pipe(exe, command)
        if base:
            assert result == pipe(base,command), command
    for cmd in ('df -hT .','free -ht','ps','stat sample.txt'):
        assert pipe(exe,cmd)[0]==0,cmd
    print('Plain command checks',len(commands)+4,flush=True)

    def screen(cols,cmd,**settings):
        conpty.COLS=cols
        raw,code,*_=conpty.session(f'"{exe}" /d /c {cmd}',[],tmp,dict(env,**settings),raw=True,end=None)
        sc=conpty.Screen()
        sc.feed(raw)
        text=sc.text()
        assert code==0, (cmd,code)
        return raw,text

    cmd='df -hT . & free -ht & ls -lh & du -h & stat sample.txt & man ls'
    for cols in (46,80,120):
        raw,text=screen(cols,cmd)
        assert all(x in text for x in ('Disk usage','Memory','sample.txt','Modified','Usage:','Lists files.')), (cols,text)
        assert '\x1b[96m' in raw and re.search(r'\x1b\[(?:0|39|)m',raw)
        assert 'e.txt' in text and 'example.exe' in text
        assert all(len(line)<cols for line in text.splitlines()), (cols,text)
    raw,text=screen(110,cmd,NO_COLOR='1')
    assert 'Disk usage' in text and not re.search(r'\x1b\[[0-9;]*(?:9[0136]|1)m',raw)
    raw,text=screen(110,cmd,CMDRS_PLAIN='1')
    assert 'Disk usage' not in text and 'Filesystem' in text and '\x1b[96m' not in raw
    print('Console checks at 46, 80, 120 columns, NO_COLOR and CMDRS_PLAIN matched')

    # Run only the manual pages. Group them to stay below the screen's scrollback.
    for i in range(0, len(names), 10):
        batch=names[i:i+10]
        raw,text=screen(62,' & '.join('man '+name for name in batch))
        assert text.count('Usage:')==len(batch), (batch, text[:200])
        assert '\x1b[96m' in raw
        assert all(len(line)<62 for line in text.splitlines()), batch
    print('Interactive manuals at 62 columns',len(names))
