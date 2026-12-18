"""Run a shell inside a real (windowless) console through ConPTY, type at it, and return the screen text.

    from conpty import session
    screen = session('cmd.exe /d', [('echo hi\r', 0.3), ...], cwd, env)
"""
import ctypes, ctypes.wintypes as w, os, sys, time, threading, re, unicodedata

k = ctypes.WinDLL('kernel32', use_last_error=True)
HPCON = ctypes.c_void_p
SIZE_T = ctypes.c_size_t

class COORD(ctypes.Structure):
    _fields_ = [('X', w.SHORT), ('Y', w.SHORT)]

class STARTUPINFOW(ctypes.Structure):
    _fields_ = [('cb', w.DWORD), ('lpReserved', w.LPWSTR), ('lpDesktop', w.LPWSTR), ('lpTitle', w.LPWSTR),
                ('dwX', w.DWORD), ('dwY', w.DWORD), ('dwXSize', w.DWORD), ('dwYSize', w.DWORD),
                ('dwXCountChars', w.DWORD), ('dwYCountChars', w.DWORD), ('dwFillAttribute', w.DWORD),
                ('dwFlags', w.DWORD), ('wShowWindow', w.WORD), ('cbReserved2', w.WORD),
                ('lpReserved2', ctypes.c_void_p), ('hStdInput', w.HANDLE), ('hStdOutput', w.HANDLE), ('hStdError', w.HANDLE)]

class STARTUPINFOEXW(ctypes.Structure):
    _fields_ = [('StartupInfo', STARTUPINFOW), ('lpAttributeList', ctypes.c_void_p)]

class PROCESS_INFORMATION(ctypes.Structure):
    _fields_ = [('hProcess', w.HANDLE), ('hThread', w.HANDLE), ('dwProcessId', w.DWORD), ('dwThreadId', w.DWORD)]

k.CreatePipe.argtypes = [ctypes.POINTER(w.HANDLE), ctypes.POINTER(w.HANDLE), ctypes.c_void_p, w.DWORD]
# The console of the system, or the newer one a terminal brings along (they count cells differently):
#     CONPTY_DLL=path\\to\\conpty.dll, with OpenConsole.exe beside it
DESKTOP = None  # 'station\\desktop' to start the program in; None: where this one runs
JOINS = bool(os.environ.get('CONPTY_DLL'))  # the newer one keeps a letter and its accent in one cell
if JOINS:
    own = ctypes.WinDLL(os.environ['CONPTY_DLL'])
    create_pty, close_pty, resize_pty = own.ConptyCreatePseudoConsole, own.ConptyClosePseudoConsole, own.ConptyResizePseudoConsole
else:
    create_pty, close_pty, resize_pty = k.CreatePseudoConsole, k.ClosePseudoConsole, k.ResizePseudoConsole
create_pty.argtypes = [COORD, w.HANDLE, w.HANDLE, w.DWORD, ctypes.POINTER(HPCON)]
create_pty.restype = ctypes.c_long
close_pty.argtypes = [HPCON]
close_pty.restype = None
resize_pty.argtypes = [HPCON, COORD]
k.InitializeProcThreadAttributeList.argtypes = [ctypes.c_void_p, w.DWORD, w.DWORD, ctypes.POINTER(SIZE_T)]
k.UpdateProcThreadAttribute.argtypes = [ctypes.c_void_p, w.DWORD, SIZE_T, ctypes.c_void_p, SIZE_T, ctypes.c_void_p, ctypes.c_void_p]
k.CreateProcessW.argtypes = [w.LPCWSTR, w.LPWSTR, ctypes.c_void_p, ctypes.c_void_p, w.BOOL, w.DWORD, ctypes.c_void_p, w.LPCWSTR, ctypes.c_void_p, ctypes.POINTER(PROCESS_INFORMATION)]
k.ReadFile.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD, ctypes.POINTER(w.DWORD), ctypes.c_void_p]
k.WriteFile.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD, ctypes.POINTER(w.DWORD), ctypes.c_void_p]
k.CloseHandle.argtypes = [w.HANDLE]
k.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
k.GetExitCodeProcess.argtypes = [w.HANDLE, ctypes.POINTER(w.DWORD)]
k.TerminateProcess.argtypes = [w.HANDLE, w.UINT]

# The tool that runs this may have left Ctrl+C ignored, and children inherit that: switch it back on.
k.SetConsoleCtrlHandler.argtypes = [ctypes.c_void_p, w.BOOL]
k.SetConsoleCtrlHandler(None, False)

COLS, ROWS = 120, 200

class Screen:
    """Just enough of a terminal to turn ConPTY's output back into lines of text."""
    def __init__(self):
        self.g = [[' '] * COLS for _ in range(ROWS)]
        self.x = self.y = 0
        self.title = ''
        self.wrap = self.glue = self.flag = False
    def put(self, ch):
        # cells are counted as the console counts them, or what follows a wide character lands in the wrong place
        flag = '\U0001f1e6' <= ch <= '\U0001f1ff'
        joined = JOINS and (unicodedata.category(ch) in ('Mn', 'Me', 'Cf') or self.glue or '\U0001f3fb' <= ch <= '\U0001f3ff'
                            or (flag and self.flag))
        self.glue = ch == '\u200d'
        self.flag = flag and not joined
        if joined:
            row, x = self.g[self.y], self.x - (0 if self.wrap else 1)
            while x > 0 and row[x] == '': x -= 1
            row[x] += ch
            if ch == '\ufe0f' and x == self.x - 1: self.put_cell('')  # asked for as an emoji: two cells
            return
        wide = flag or unicodedata.east_asian_width(ch) in 'WF'
        if self.wrap or (wide and self.x == COLS - 1):
            self.x = 0; self.down(); self.wrap = False
        self.put_cell(ch)
        if wide: self.put_cell('')
    def put_cell(self, part):
        self.g[self.y][self.x] = part
        if self.x == COLS - 1: self.wrap = True
        else: self.x += 1
    def down(self):
        if self.y == ROWS - 1:
            self.g.pop(0); self.g.append([' '] * COLS)
        else: self.y += 1
    def feed(self, s):
        i, n = 0, len(s)
        while i < n:
            c = s[i]
            if c == '\x1b':
                if i + 1 >= n: break
                d = s[i + 1]
                if d == '[':
                    m = re.compile(r'\x1b\[([0-9;?<>=! ]*)([@-~])').match(s, i)
                    if not m: break
                    self.csi(m.group(1), m.group(2)); i = m.end(); continue
                if d == ']':
                    j = s.find('\x07', i); j2 = s.find('\x1b\\', i)
                    e = min([v for v in (j, j2) if v >= 0], default=-1)
                    if e < 0: break
                    body = s[i + 2:e]
                    if body.startswith('0;') or body.startswith('2;'): self.title = body[2:]
                    i = e + (1 if s[e] == '\x07' else 2); continue
                i += 2; continue
            if c == '\r': self.x = 0; self.wrap = False
            elif c == '\n': self.down(); self.wrap = False
            elif c == '\b':
                if self.x > 0: self.x -= 1
                self.wrap = False
            elif c == '\x07' or c == '\x00': pass
            elif c == '\t':
                self.x = min(COLS - 1, (self.x // 8 + 1) * 8)
            else: self.put(c)
            i += 1
        return s[i:]
    def csi(self, p, f):
        a = [int(v) if v.isdigit() else 0 for v in p.split(';')] if p and p[0] not in '?<>=!' else [0]
        n = a[0] or 1
        self.wrap = False if f in 'HfABCDGdKJX' else self.wrap
        if f in 'Hf':
            self.y = min(ROWS - 1, max(0, (a[0] or 1) - 1)); self.x = min(COLS - 1, max(0, ((a[1] if len(a) > 1 else 1) or 1) - 1))
        elif f == 'A': self.y = max(0, self.y - n)
        elif f == 'B': self.y = min(ROWS - 1, self.y + n)
        elif f == 'C': self.x = min(COLS - 1, self.x + n)
        elif f == 'D': self.x = max(0, self.x - n)
        elif f == 'G': self.x = min(COLS - 1, n - 1)
        elif f == 'd': self.y = min(ROWS - 1, n - 1)
        elif f == 'K':
            lo, hi = {0: (self.x, COLS), 1: (0, self.x + 1), 2: (0, COLS)}[a[0]]
            for x in range(lo, hi): self.g[self.y][x] = ' '
        elif f == 'X':
            for x in range(self.x, min(COLS, self.x + n)): self.g[self.y][x] = ' '
        elif f == 'J':
            if a[0] in (2, 3):
                self.g = [[' '] * COLS for _ in range(ROWS)]
            elif a[0] == 0:
                for x in range(self.x, COLS): self.g[self.y][x] = ' '
                for y in range(self.y + 1, ROWS): self.g[y] = [' '] * COLS
    def text(self):
        lines = [''.join(r).rstrip() for r in self.g]
        while lines and not lines[-1]: lines.pop()
        return '\n'.join(lines)

def session(cmdline, steps, cwd, env, settle=0.25, raw=False, end='exit\r', probe=None, patience=4000):
    """steps: list of text to type (or (text, wait_seconds)). Returns (screen text, exit code, title, cursor)."""
    in_r, in_w, out_r, out_w = w.HANDLE(), w.HANDLE(), w.HANDLE(), w.HANDLE()
    assert k.CreatePipe(ctypes.byref(in_r), ctypes.byref(in_w), None, 0)
    assert k.CreatePipe(ctypes.byref(out_r), ctypes.byref(out_w), None, 0)
    hpc = HPCON()
    hr = create_pty(COORD(COLS, ROWS), in_r, out_w, 0, ctypes.byref(hpc))
    assert hr == 0, hex(hr & 0xffffffff)
    size = SIZE_T(0)
    k.InitializeProcThreadAttributeList(None, 1, 0, ctypes.byref(size))
    attrs = ctypes.create_string_buffer(size.value)
    assert k.InitializeProcThreadAttributeList(attrs, 1, 0, ctypes.byref(size))
    assert k.UpdateProcThreadAttribute(attrs, 0, 0x00020016, hpc, ctypes.sizeof(HPCON), None, None)
    si = STARTUPINFOEXW(); si.StartupInfo.cb = ctypes.sizeof(STARTUPINFOEXW); si.StartupInfo.lpDesktop = DESKTOP; si.lpAttributeList = ctypes.addressof(attrs)
    si.StartupInfo.dwFlags = 0x100  # STARTF_USESTDHANDLES with null handles: take the pseudo-console's, not ours
    pi = PROCESS_INFORMATION()
    block = ''.join(f'{a}={b}\0' for a, b in sorted(env.items(), key=lambda kv: kv[0].upper())) + '\0'
    envbuf = ctypes.create_unicode_buffer(block, len(block))
    ok = k.CreateProcessW(None, ctypes.create_unicode_buffer(cmdline), None, None, False, 0x00080000 | 0x00000400, envbuf, cwd, ctypes.byref(si), ctypes.byref(pi))
    assert ok, ctypes.get_last_error()
    k.CloseHandle(in_r); k.CloseHandle(out_w)
    chunks = []; last = [time.time()]
    def reader():
        buf = ctypes.create_string_buffer(65536); n = w.DWORD()
        while k.ReadFile(out_r, buf, 65536, ctypes.byref(n), None) and n.value:
            chunks.append(buf.raw[:n.value]); last[0] = time.time()
    t = threading.Thread(target=reader, daemon=True); t.start()
    def quiet(limit=6.0):
        t0 = time.time()
        while time.time() - t0 < limit:
            if time.time() - last[0] > settle: return
            time.sleep(0.02)
    def send(s):
        data = s.encode('utf-8'); n = w.DWORD()
        k.WriteFile(in_w, data, len(data), ctypes.byref(n), None)
    time.sleep(0.4); quiet()
    for st in steps:
        text, wait = st if isinstance(st, tuple) else (st, 0)
        if text is None:  # resize between the prompt and first key
            assert resize_pty(hpc, COORD(wait, ROWS)) == 0
            time.sleep(0.2)
            continue
        send(text); last[0] = time.time()
        if wait: time.sleep(wait)
        quiet()
    if probe:
        probe(pi.dwProcessId)  # look at the process while it sits at its prompt
    if end:
        send(end)
    code = w.DWORD(259)
    if k.WaitForSingleObject(pi.hProcess, patience) != 0:
        k.TerminateProcess(pi.hProcess, 777)
        k.WaitForSingleObject(pi.hProcess, 2000)
    k.GetExitCodeProcess(pi.hProcess, ctypes.byref(code))
    time.sleep(0.3)
    close_pty(hpc)
    t.join(3)
    for h in (in_w, out_r, pi.hProcess, pi.hThread): k.CloseHandle(h)
    data = b''.join(chunks).decode('utf-8', 'replace')
    if raw: return data, code.value, '', (0, 0)
    sc = Screen(); sc.feed(data)
    return sc.text(), code.value, sc.title, (sc.x, sc.y)
