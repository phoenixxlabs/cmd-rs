"""Run with python tests/console/recovery.py [path to cmd-rs.exe]. Uses isolated profiles and real ConPTYs."""
from pathlib import Path
import os
import sys
import tempfile
from conpty import session
import conpty
conpty.COLS = 240  # so that no line wraps, however long the names of the user, the machine and the folder are

EXE = Path(sys.argv[1] if len(sys.argv) > 1 else 'target/debug/cmd-rs.exe').resolve(strict=True)
UP = '\x1b[A'
count = 0


def check(label, condition, screen=''):
    global count
    assert condition, label + '\n' + screen
    print('ok    ' + label, flush=True)
    count += 1


def shell(*steps, args='', probe=None, crash=False, **options):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith('CMDRS_') and k.upper() not in ('PROMPT', 'PS1', 'NODEFAULTCURRENTDIRECTORYINEXEPATH')}
    env.update(USERPROFILE=str(root), LOCALAPPDATA=str(root), CMDRS_WELCOME='0', CMDRS_BRIDGE='1', CMDRS_RECOVERY='1',
               CMDRS_HISTFILE=str(root / 'history'), PATH=os.environ['SystemRoot'] + '\\System32')
    env.update(options)
    t, code, _, _ = session(f'"{EXE}" {args}', [s+'\r' for s in steps], str(root), env,
                            settle=0.14, probe=probe, end='' if crash else 'exit 0\r')
    assert code == (777 if crash else 0), (code, t)
    return t


with tempfile.TemporaryDirectory(prefix='cmdrs resume ') as folder:
    folder = os.path.realpath(folder)  # TEMP may be in the short form, C:\Users\RUNNER~1, and the shell shows the long one
    root = Path(folder)
    store = root / 'cmd-rs' / 'recovery'
    project = root / 'project one'
    project.mkdir()
    (project / 'src').mkdir()
    (root / 'session.cmd').write_text('@echo explicit-launcher\n')
    t = shell('session list', 'session.cmd', 'session off')
    check('bare command and explicit .cmd coexist', 'No closed sessions' in t and '\nexplicit-launcher\n' in t, t)
    shell('cd "project one"', args='/d')
    shell('cd "project one"', CMDRS_RECOVERY='0')
    check('plain and disabled windows do not save', not list(store.glob('*')))
    t = shell('pushd "project one"', 'pushd src', 'echo before', 'session save Build', 'cd ..',
              'session save build', 'echo marker>>stamp', 'set SECRET=hidden', ' echo private')
    check('named point cannot be overwritten', 'Saved build' in t and 'name already saved' in t, t)
    check('one automatic point per window', len(list(store.glob('point-auto-*.crs'))) == 1)
    check('no plaintext saved in checkpoints', all(b'project one' not in p.read_bytes() and b'hidden' not in p.read_bytes()
                                                   for p in store.glob('*.crs')))
    t = shell('session list', 'session restore', 'cd', 'if defined SECRET echo leaked', 'session undo', 'cd')
    check('latest closed session and undo', 'Restored auto-' in t and '\n'+str(project)+'\n' in t and
          'Restored previous location' in t and '\n'+folder+'\n' in t, t)
    check('no execution or environment replay', '\nleaked\n' not in t and (project / 'stamp').read_text().strip() == 'marker', t)
    t = shell(UP+'-again', 'cd -', 'popd', 'popd', 'cd', args='--restore BUILD')
    check('restore on launch and history recall', 'Restored build' in t and '\nbefore-again\n' in t, t)
    check('previous directory and nested stack', '\n'+str(project)+'\n' in t and '\n'+folder+'\n' in t, t)
    t = shell('history -c', 'session restore build', 'history')
    check('clearing history prevents old suggestions', 'echo before' not in t, t)
    (project/'src').rmdir()
    t = shell('session restore build', 'cd', 'session delete build', 'session save ../bad')
    check('missing folder leaves cwd untouched', 'folder unavailable' in t and '\n'+folder+'\n' in t, t)
    check('delete and reject traversal', 'Deleted build' in t and not (store/'point-build.crs').exists() and 'see man session' in t, t)
    count_before = len(list(store.glob('*.crs')))
    shell('cd "project one"', 'session off', 'cd ..')
    check('opt out discards only this window', len(list(store.glob('*.crs'))) == count_before)
    (store/'point-bad.crs').write_bytes(b'bad')
    t = shell('session list', 'session restore bad', 'session delete bad')
    check('corrupt point recoverable', '[unavailable]' in t and 'Deleted bad' in t, t)

with tempfile.TemporaryDirectory(prefix='cmdrs crash ') as folder:
    folder = os.path.realpath(folder)
    root = Path(folder)
    store = root/'cmd-rs'/'recovery'
    (root/'working').mkdir()
    observed = []

    def inspect(_):
        observed.append(shell('session list', 'session restore'))

    shell('cd working', probe=inspect, crash=True)
    check('other open windows excluded', 'No closed sessions' in observed[0] and 'no restorable' in observed[0], observed[0])
    t = shell('cd', args='--restore')
    check('abrupt termination preserves checkpoint', 'Restored auto-' in t and '\n'+str(root/'working')+'\n' in t, t)
    check('ownership markers released', not list(store.glob('*.live')))

with tempfile.TemporaryDirectory(prefix='cmdrs retention ') as folder:
    folder = os.path.realpath(folder)
    root = Path(folder)
    store = root/'cmd-rs'/'recovery'
    shell('session save pinned')
    # Seed older checkpoints directly so the test doesn't have to start 15 processes.
    for i in range(15):
        file = store / f'point-auto-{i:08x}.crs'
        file.write_bytes((store/'point-pinned.crs').read_bytes())
        os.utime(file, (1700000000+i,)*2)
    shell('echo newest')
    check('retention bound', len(list(store.glob('point-auto-*.crs'))) == 12)
    check('oldest pruned first', not (store/'point-auto-00000003.crs').exists() and (store/'point-auto-00000004.crs').exists())
    check('named saves never pruned', (store/'point-pinned.crs').exists())
    t = shell('session restore auto-00000004', 'session delete auto-00000004')
    check('restore and remove by ID', 'Restored auto-00000004' in t and 'Deleted auto-00000004' in t, t)
uid = '01234567-89ab-cdef-0123-456789abcdef'
for name, tail, expected in [
        ('codex', '', 'resume'),
        ('claude', ' --resume '+uid+' --verbose', '--resume '+uid),
        ('xmas', ' --codex', '--codex --safe --resume')]:
    with tempfile.TemporaryDirectory(prefix='cmdrs agent ') as folder:
        root = Path(folder)
        shim = root/(name+'.cmd')
        log = root/'calls.txt'
        shim.write_text('@echo off\n>>calls.txt echo holding\nset /p wait=waiting\n')
        screen = shell(name+tail, crash=True)
        check(name+' interrupted in first foreground command', 'waiting' in screen and log.read_text().strip() == 'holding', screen)
        shim.write_text('@echo off\n>>calls.txt echo %*\n')
        t = shell(args='--restore')
        check(name+' offers resume without executing', name+' '+expected in t and log.read_text().strip() == 'holding', t)
        t = shell('session restore', '\x1b[C')
        check(name+' explicit resume only', log.read_text().splitlines() == ['holding', expected], t)
        shell('cd cmd-rs')
        t = shell(args='--restore')
        check(name+' unrelated directory gets no hint', 'Right to fill' not in t, t)
with tempfile.TemporaryDirectory(prefix='cmdrs private ') as folder:
    folder = os.path.realpath(folder)
    root = Path(folder)
    (root/'claude.cmd').write_text('@echo off\n')
    shell(' claude', 'claude --no-session-persistence')
    t = shell(args='--restore')
    check('private and transient launches excluded', 'Right to fill' not in t, t)
print(f'{count} recovery checks passed')
