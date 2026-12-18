"""Console tests: type the same keys at cmd.exe and at cmd-rs, each in its own real (windowless) console,
and compare what ends up on the screen and the exit code.

    python tests/console/runner.py                  all of tests/console/cases.py
    python tests/console/runner.py other.py         another file of cases
    RS=path\\to\\cmd-rs.exe python ...            the build to test (default: target/debug)

Scripts are covered by `cargo test --test diff`; this covers what only exists on a console: the prompt,
line editing, Tab completion, Ctrl+C, Ctrl+Z, questions answered at the keyboard.
"""
import atexit, difflib, os, shutil, sys, tempfile, time
sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
from conpty import session
RS = os.environ.get('RS', os.path.join(REPO, 'target', 'debug', 'cmd-rs.exe'))
# everything is made in one folder that goes away at the end. It is in the temporary folder, written out in full
# (RUNNER~1 is not how a prompt shows it) and so on the drive of Windows, which some cases change folders on
WORK = os.path.join(os.path.realpath(tempfile.gettempdir()), f'cmdrs-{os.getpid()}')
BOX = os.path.join(WORK, 'console-sb')
atexit.register(shutil.rmtree, WORK, ignore_errors=True)
results = []

def clean_env(extra):
    drop = {'NO_COLOR', 'PROMPT', 'NODEFAULTCURRENTDIRECTORYINEXEPATH', 'CLAUDECODE', 'XMAS', 'TERM', 'MSYSTEM'}
    # nor anything that sets up the shell of whoever runs the tests
    drop |= {'PS1', 'LS_COLORS', 'HOME', 'COPYCMD', 'DIRCMD', 'LESS', 'LC_ALL', 'LANG'}
    own = ('=', 'CMDRS_', 'EMBER', 'DESKTOP_RS', 'WT_')
    env = {a: b for a, b in os.environ.items() if a.upper() not in drop and not a.upper().startswith(own)}
    root = os.environ.get('SYSTEMROOT', 'C:/Windows').replace('/', chr(92))
    env['PATH'] = root + chr(92) + 'system32;' + root
    env.update(extra)
    env.setdefault('CMDRS_RECOVERY', '0')
    return env

def box(setup):
    # what the last case ran may take a moment to let go of the folder
    for _ in range(50):
        shutil.rmtree(BOX, ignore_errors=True)
        if not os.path.exists(BOX): break
        time.sleep(0.1)
    os.makedirs(BOX)
    for name, body in (setup or {}).items():
        p = os.path.join(BOX, name)
        if body is None: os.makedirs(p)
        else:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, 'w', newline='\r\n') as f: f.write(body)
    return BOX

def one(shell, steps, switches, setup, extra, end='exit\r'):
    d = box(setup)
    text, code, title, cur = session(f'{shell} {switches}'.strip(), steps, d, clean_env(extra), end=end)
    return text.replace(d, 'SB'), code, title.replace(d, 'SB')

def cut(s):
    i = s.find('SB>')
    return s[i:] if i >= 0 else s

def compare(name, steps, switches='/d', setup=None, env={'CMDRS_BRIDGE': '0'}, show=False, end='exit\r', banner=False):
    """The same keys at both shells. The start-up banner differs by design and is left out unless asked."""
    # a key can come a moment early or late for either of them: only a difference that stays is one
    for tries in range(1, 4):
        a = one('cmd.exe', steps, switches, setup, env, end)
        b = one(RS, steps, switches, setup, env, end)
        ao, bo = (a[0], b[0]) if banner else (cut(a[0]), cut(b[0]))
        same = ao == bo and a[1] == b[1]
        if same: break
    results.append(same)
    print(('ok    ' if same else 'DIFF  ') + name + (f' (try {tries})' if same and tries > 1 else ''))
    if not same:
        for l in difflib.unified_diff(ao.splitlines(), bo.splitlines(), 'cmd.exe', 'cmd-rs', lineterm='', n=2):
            print('    ' + l)
        if a[1] != b[1]: print(f'    exit: cmd.exe {a[1]}  cmd-rs {b[1]}')
    if show:
        print('    ---- cmd.exe screen'); print('\n'.join('    | ' + l for l in ao.splitlines()))
    return same

def expect(name, steps, wanted, switches='/d', setup=None, env={}, end='exit\r'):
    """cmd-rs only (what cmd.exe cannot do): every string in `wanted` must be on the screen."""
    t, code, title = one(RS, steps, switches, setup, env, end)
    missing = [x for x in wanted if x.lower() not in t.lower()]  # names keep whatever case the system gives them
    results.append(not missing)
    print(('ok    ' if not missing else 'MISS  ') + name)
    if missing:
        print('    missing: ' + repr(missing)); print('\n'.join('    | ' + l for l in t.splitlines()))

def only(name, shell, steps, switches='/d', setup=None, env={}, end='exit\r'):
    t, code, title = one(RS if shell == 'rs' else shell, steps, switches, setup, env, end)
    print(f'=== {name} [{shell}] exit {code} title {title!r}')
    print('\n'.join('    | ' + l for l in t.splitlines()))

exec(open(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, 'cases.py'), encoding='utf-8').read())
if results:
    print(f'{sum(results)} of {len(results)} console cases pass')
    sys.exit(0 if all(results) else 1)
