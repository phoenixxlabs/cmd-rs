"""Measure cmd-rs against cmd.exe: memory at an idle prompt, start-up time, script speed, peak memory.

    python tests/bench/bench.py            (uses target/release/cmd-rs.exe; RS=... to choose another)

Both shells run the same way: in a real, windowless console for the idle figures, with plain pipes for
the timed scripts. Times are the best of several runs.
"""
import ctypes, ctypes.wintypes as w, os, sys, time, subprocess, shutil, statistics, json
sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, 'tests', 'console'))
import conpty as pty
RS = os.environ.get('RS', os.path.join(REPO, 'target', 'release', 'cmd-rs.exe'))
CMD = os.path.join(os.environ.get('SystemRoot', 'C:\\Windows'), 'System32', 'cmd.exe')
BOX = os.path.join(REPO, 'target', 'tmp', 'bench')
SHELLS = [('cmd.exe', CMD), ('cmd-rs', RS)]

k = ctypes.WinDLL('kernel32', use_last_error=True)
psapi = ctypes.WinDLL('psapi', use_last_error=True)

class PMC(ctypes.Structure):
    _fields_ = [('cb', w.DWORD), ('PageFaultCount', w.DWORD), ('PeakWorkingSetSize', ctypes.c_size_t),
                ('WorkingSetSize', ctypes.c_size_t), ('QuotaPeakPagedPoolUsage', ctypes.c_size_t),
                ('QuotaPagedPoolUsage', ctypes.c_size_t), ('QuotaPeakNonPagedPoolUsage', ctypes.c_size_t),
                ('QuotaNonPagedPoolUsage', ctypes.c_size_t), ('PagefileUsage', ctypes.c_size_t),
                ('PeakPagefileUsage', ctypes.c_size_t), ('PrivateUsage', ctypes.c_size_t)]

k.OpenProcess.restype = w.HANDLE
k.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
psapi.GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.POINTER(PMC), w.DWORD]
k.GetProcessHandleCount.argtypes = [w.HANDLE, ctypes.POINTER(w.DWORD)]

def env():
    drop = {'NO_COLOR', 'PROMPT', 'NODEFAULTCURRENTDIRECTORYINEXEPATH', 'CLAUDECODE', 'XMAS', 'TERM', 'MSYSTEM'}
    e = {a: b for a, b in os.environ.items() if a.upper() not in drop and not a.startswith('=')}
    root = os.environ.get('SYSTEMROOT', 'C:/Windows').replace('/', chr(92))
    e['PATH'] = root + chr(92) + 'system32;' + root
    return e

def mem(handle):
    c = PMC(); c.cb = ctypes.sizeof(PMC)
    psapi.GetProcessMemoryInfo(handle, ctypes.byref(c), c.cb)
    return c

def idle(path):
    """Figures for a shell sitting at its prompt in a console."""
    got = {}
    def probe(pid):
        time.sleep(1.5)
        h = k.OpenProcess(0x1000 | 0x0400 | 0x0010, False, pid)
        c = mem(h)
        n = w.DWORD(); k.GetProcessHandleCount(h, ctypes.byref(n))
        ps = subprocess.run(['powershell', '-NoProfile', '-Command',
                             f"$p = Get-Process -Id {pid}; $c = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter 'IDProcess={pid}'; "
                             "@{threads=$p.Threads.Count; privws=[int64]$c.WorkingSetPrivate} | ConvertTo-Json"],
                            capture_output=True, text=True)
        extra = json.loads(ps.stdout)
        got.update(commit=c.PrivateUsage, ws=c.WorkingSetSize, privws=extra['privws'], threads=extra['threads'], handles=n.value)
        k.CloseHandle(h)
    os.makedirs(BOX, exist_ok=True)
    pty.session(f'"{path}" /d', ['echo ready\r'], BOX, env(), probe=probe)
    return got

def timed(path, args, cwd, runs, stdin=None):
    """Best and median wall time of a run, and its peak memory."""
    times, peak_ws, peak_commit = [], 0, 0
    for _ in range(runs):
        t0 = time.perf_counter()
        p = subprocess.Popen(f'"{path}" {args}', cwd=cwd, env=env(), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        p.wait()
        times.append(time.perf_counter() - t0)
        c = mem(int(p._handle))
        peak_ws, peak_commit = max(peak_ws, c.PeakWorkingSetSize), max(peak_commit, c.PeakPagefileUsage)
    return min(times), statistics.median(times), peak_ws, peak_commit

SCRIPTS = {
 'count to 200,000 (for /l + set /a)': '@echo off\nset n=0\nfor /l %%i in (1,1,200000) do set /a n+=1 >nul\necho %n%\n',
 'goto loop, 20,000 turns': '@echo off\nset n=0\n:top\nset /a n+=1\nif %n% lss 20000 goto top\necho %n%\n',
 'call :label, 20,000 calls': '@echo off\nsetlocal enabledelayedexpansion\nset n=0\nfor /l %%i in (1,1,20000) do call :add %%i\necho !n!\ngoto :eof\n:add\nset /a n+=%1\ngoto :eof\n',
 'string work, 50,000 turns': '@echo off\nsetlocal enabledelayedexpansion\nset s=abcdefghijklmnopqrstuvwxyz\nfor /l %%i in (1,1,50000) do (\n  set t=!s:~3,10!\n  set u=!t:e=E!\n  if "!u!"=="x" echo never\n)\necho !u!\n',
 'write 100,000 lines to a file': '@echo off\n(for /l %%i in (1,1,100000) do echo line number %%i of the file)>out.txt\n',
 'for /f over a 100,000-line file': '@echo off\n(for /l %%i in (1,1,100000) do echo %%i word%%i tail)>in.txt\nset n=0\nfor /f "tokens=1,2" %%a in (in.txt) do set /a n+=1 >nul\necho %n%\n',
 'dir /s /b of System32\\drivers': '@echo off\ndir /s /b %SystemRoot%\\System32\\drivers >nul\n',
 'start 200 programs (cmd /c of itself)': '@echo off\nfor /l %%i in (1,1,200) do "%SUT%" /d /c rem\n',
 'pipe 200 times (echo | find)': '@echo off\nfor /l %%i in (1,1,200) do echo abc| find "b" >nul\n',
}

def mb(n): return f'{n / 1048576:.2f} MB'

def main():
    print(f'cmd.exe  {os.path.getsize(CMD):>9,} bytes   {CMD}')
    print(f'cmd-rs   {os.path.getsize(RS):>9,} bytes   {RS}\n')

    print('Idle at the prompt (in a console)')
    rows = {name: idle(path) for name, path in SHELLS}
    for key, label, fmt in (('commit', 'private commit', mb), ('ws', 'working set', mb), ('privws', 'private working set', mb), ('threads', 'threads', str), ('handles', 'handles', str)):
        a, b = rows['cmd.exe'][key], rows['cmd-rs'][key]
        print(f'  {label:<22} cmd.exe {fmt(a):>10}   cmd-rs {fmt(b):>10}   ({b / a:.2f}x)')

    print('\nStart-up: run the shell and leave again (300 runs each, best / median)')
    for args, label in (('/d /c exit', '/c exit'), ('/d /c echo hi', '/c echo hi')):
        r = {name: timed(path, args, BOX, 300) for name, path in SHELLS}
        a, b = r['cmd.exe'], r['cmd-rs']
        print(f'  {label:<14} cmd.exe {a[0]*1000:6.2f} / {a[1]*1000:6.2f} ms   cmd-rs {b[0]*1000:6.2f} / {b[1]*1000:6.2f} ms   ({a[1] / b[1]:.2f}x faster at the median)')

    print('\nScripts (best of 3) and their peak memory')
    for label, body in SCRIPTS.items():
        res = {}
        for name, path in SHELLS:
            shutil.rmtree(BOX, ignore_errors=True); os.makedirs(BOX)
            with open(os.path.join(BOX, 't.bat'), 'w', newline='\r\n') as f: f.write(body)
            e = env(); e['SUT'] = path
            best, peak_ws, peak_commit = 1e9, 0, 0
            for _ in range(3):
                t0 = time.perf_counter()
                p = subprocess.Popen(f'"{path}" /d /c t.bat', cwd=BOX, env=e, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                p.wait()
                best = min(best, time.perf_counter() - t0)
                c = mem(int(p._handle))
                peak_ws, peak_commit = max(peak_ws, c.PeakWorkingSetSize), max(peak_commit, c.PeakPagefileUsage)
            res[name] = (best, peak_ws, peak_commit)
        a, b = res['cmd.exe'], res['cmd-rs']
        print(f'  {label:<40} cmd.exe {a[0]:7.3f} s   cmd-rs {b[0]:7.3f} s   ({a[0] / b[0]:5.2f}x)   peak commit {mb(a[2])} vs {mb(b[2])}')

main()
