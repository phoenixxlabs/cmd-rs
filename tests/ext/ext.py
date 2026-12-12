"""Command extensions turned off (SETLOCAL DISABLEEXTENSIONS, cmd /E:OFF): each piece of tests/ext/probes.txt
is run as its own batch file by cmd.exe and by cmd-rs, and what they print and return must be the same.
A syntax error ends a batch file, which is why every construct has a file to itself.

    python tests/ext/ext.py [numbers]      (RS=path picks the build, default target/debug)
"""
import subprocess, os, shutil, difflib, sys
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
RS = os.environ.get('RS', os.path.join(REPO, 'target', 'debug', 'cmd-rs.exe'))
BOX = os.path.join(REPO, 'target', 'tmp', 'ext-box')
PROBES = open(os.path.join(HERE, 'probes.txt')).read().strip(chr(10)).split(chr(10) + '===' + chr(10))
only = sys.argv[1:]
same = 0
for n, probe in enumerate(PROBES):
    if only and str(n) not in only: continue
    out = []
    for sh in ('cmd.exe', RS):
        d = BOX
        shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        open(os.path.join(d, 't.bat'), 'w', newline='\r\n').write('@echo off\nsetlocal disableextensions\n' + probe + '\necho done %errorlevel%\n')
        env = {k: v for k, v in os.environ.items() if k.upper() not in ('NO_COLOR', 'PROMPT', 'NODEFAULTCURRENTDIRECTORYINEXEPATH', 'V', 'N', 'Q', 'P', 'X')}
        env['CMDRS_BRIDGE'] = '0'
        env['PATH'] = os.environ.get('SYSTEMROOT', 'C:/Windows').replace('/', chr(92)) + chr(92) + 'system32'
        try:
            p = subprocess.Popen(f'"{sh}" /d /c t.bat a1 a2', cwd=d, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL)
            o, e = p.communicate(timeout=10)
            text = (o + b'--stderr--' + bytes([10]) + e).decode('cp437', 'replace').replace(chr(13) + chr(10), chr(10)) + f'exit {p.returncode}'
        except subprocess.TimeoutExpired:
            subprocess.run(f'taskkill /T /F /PID {p.pid}', capture_output=True)
            try: p.communicate(timeout=5)
            except Exception: pass
            text = 'TIMEOUT'
        out.append(text)
    if probe.strip() == 'set':
        out = ['\n'.join(l for l in o.splitlines() if not l.upper().startswith(('PROMPT', 'CMDRS', 'COMSPEC'))) for o in out]
    if out[0] == out[1]:
        same += 1
        if only: print(out[0])
        continue
    print(f'##### {n}: ' + probe.replace('\n', ' // '))
    for l in difflib.unified_diff(out[0].splitlines(), out[1].splitlines(), 'cmd.exe', 'cmd-rs', lineterm='', n=1): print('   ' + l)
print(f'{same} of {len(PROBES)} the same')
