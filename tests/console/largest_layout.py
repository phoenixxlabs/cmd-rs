import os, sys, tempfile
from pathlib import Path
sys.path.insert(0,'tests/console')
import conpty
exe=Path(sys.argv[1]).resolve()
env=dict(os.environ,CMDRS_BRIDGE='1',PROMPT='$G')
env.pop("NO_COLOR",None)
with tempfile.TemporaryDirectory(prefix='cmdrs-output-') as tmp:
    base=Path(tmp)
    for name,n in [('Archives/backup.zip',10<<20),('Media/Video 2026.mp4',6<<20),('Projects/notes.txt',908),('Media/empty.dat',0),('Projects/long directory name with several components and another component/very long file name with spaces and a long extension.rust',1234567)]:
        f=base/name
        f.parent.mkdir(parents=True,exist_ok=True)
        with f.open('wb') as stream:stream.truncate(n)
    def render(cols, opts='', no_color=False):
        conpty.COLS=cols
        e=dict(env, NO_COLOR='1') if no_color else env
        raw,code,*_=conpty.session(f'"{exe}" /d /c largest {opts}',[],tmp,e,raw=True,end=None)
        assert code==0, (cols, code)
        sc=conpty.Screen()
        sc.feed(raw)
        return raw, sc.text()
    for cols in (120,80,45):
        raw,text=render(cols,'--progress')
        assert 'Largest files' in text and 'backup.zip' in text and '10.00 MiB' in text
        assert ('Relative' in text)==(cols==120)
        assert any('Size' in line and 'Folder' in line for line in text.splitlines())==(cols>=80)
        assert all(field in text for field in ('Files','Folders','Avg files/s','Elapsed')), text
        assert '\x1b[96m' in raw
        assert '...' in text
        assert all(len(line)<cols for line in text.splitlines()), text
    raw,text=render(80,'--quiet')
    assert 'Avg files/s' not in text
    raw,text=render(120,'--allocated',True)
    assert 'Allocated size' in text and '\x1b[96m' not in raw
    for opt in ('--plain','-b'):
        raw,text=render(120,opt)
        assert 'Largest files' not in text and 'backup.zip' in text and 'Relative' not in text
    raw,text=render(80,'--min 1G')
    assert 'No matching files' in text
    print(exe.name,'layout checks matched at 120, 80, 45 columns, NO_COLOR, --plain, -b and empty results')
