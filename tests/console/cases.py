compare('basic', ['echo hello\r', 'ver\r', 'cd\r'])
compare('empty-lines', ['\r', '   \r', ':label\r', ')\r', ') echo x\r', '@\r', 'rem\r', 'echo next\r'])
compare('syntax', ['if\r', 'echo %errorlevel%\r', 'echo a & & echo b\r', 'echo %errorlevel%\r', 'for %%i in (1) do echo x\r', 'echo next\r'])
compare('block', ['if 1==1 (\r', 'echo in\r', 'echo block\r', ')\r', 'echo after\r'])
compare('caret', ['echo one ^\r', 'two\r', 'echo done\r'])
compare('echo-off', ['echo off\r', 'echo a\r', '(\r', 'echo b\r', ')\r', 'echo on\r', 'echo c\r'])
compare('exit-b', ['cmd /c exit 4\r', 'exit /b\r'])
compare('goto', ['goto nowhere\r', 'call :label\r', 'echo %errorlevel%\r'])
compare('q-alone', ['echo\r', 'echo a\r'], switches='/d /q', banner=False)
compare('q-bat', ['echo\r'], switches='/d /q /k t.bat', setup={'t.bat': 'echo in batch\r\nrem x\r\n'})
compare('k-bat', ['echo\r'], switches='/d /k t.bat', setup={'t.bat': 'echo in batch\r\nrem x\r\n'})
compare('ctrl-c', ['echo partial\x03', 'echo next\r', '\x03', '\x03', 'echo %errorlevel%\r'])
compare('ctrl-c-more', ['(\r', 'echo a\r', '\x03', 'echo next\r'])
compare('ctrl-z', ['\x1a\r', 'echo next\r', 'echo a\x1ab\r'])
compare('confirm', ['del d\r', 'x\r', ' y\r', 'n\r', 'del d\r', 'yes\r', 'dir /b d\r'], setup={'d/a.txt': 'a'})
compare('copy-ask', ['copy a.txt b.txt\r', 'q\r', 'y\r', 'type b.txt\r'], setup={'a.txt': 'a\n', 'b.txt': 'b\n'})
compare('set-p', ['set /p V=Name: \r', 'SampleName\r', 'echo [%V%]\r'])
compare('pause', ['pause\r', 'x', 'echo after\r'])
compare('for', ['for %i in (1 2) do @echo %i\r', 'for %i in (1 2) do echo %i\r'])
compare('errorlevel-syntax', ['cmd /c exit 5\r', 'if\r', 'echo %errorlevel%\r'])
compare('paren', ['echo a & )\r', 'echo b & ) & echo c\r', ')echo y\r', 'if 1==1 ) else echo f\r', 'echo end\r'])
compare('exit-b-code', ['exit /b 7\r'], end=None)
compare('prompt', ['prompt $g$g$s\r', 'echo a\r', 'prompt\r', 'echo b\r'])
compare('cls', ['echo a\r', 'cls\r', 'echo b\r'])
compare('batch-ctrl-c-n', ['t.bat\r', ('\x03', 1.0), 'n\r', ('', 5.5), 'echo %errorlevel%\r'], setup={'t.bat': '@echo off\r\necho start\r\nping -n 4 127.0.0.1 >nul\r\necho reached\r\n'})
compare('prog-ctrl-c', ['ping -n 6 127.0.0.1 >nul\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('history', ['echo one\r', 'echo two\r', '\x1b[A\x1b[A\r', '\x1b[A\x08\x08\x08six\r'])
compare('edit', ['echo abcd\x1b[D\x1b[DX\r', 'echo abc\x1b\r', 'echo \tq\r'])
B = {'t.bat': '@echo off\necho start\nping -n 5 127.0.0.1 >nul\necho reached\n',
     'loop.bat': '@echo off\n:top\ngoto top\n',
     'outer.bat': '@echo off\ncall t.bat\necho outer goes on\n'}
compare('batch-ctrl-c', ['t.bat\r', ('\x03', 1.0), 'y\r', 'echo %errorlevel%\r'], setup=B)
compare('batch-ctrl-c-n', ['t.bat\r', ('\x03', 1.0), 'n\r', ('', 4.5), 'echo %errorlevel%\r'], setup=B)
compare('batch-ctrl-c-bad', ['t.bat\r', ('\x03', 1.0), 'x\r', ' y\r', 'yes\r', 'echo %errorlevel%\r'], setup=B)
# A second Ctrl+C at the question: cmd.exe usually carries on with the batch file, but now and then its
# handler thread is late and it asks again, taking whatever is typed next as the answer. cmd-rs always
# carries on, so only cmd-rs is checked.
expect('batch-ctrl-c-twice', ['t.bat\r', ('\x03', 1.0), ('\x03', 0.5), 'echo %errorlevel%\r'], ['^CTerminate batch job (Y/N)?', '^Creached', '>echo %errorlevel%', '-1073741510'], setup=B, env={'CMDRS_BRIDGE': '0'})
compare('nested-ctrl-c', ['outer.bat\r', ('\x03', 1.0), 'y\r', 'echo %errorlevel%\r'], setup=B)
compare('nested-ctrl-c-n', ['outer.bat\r', ('\x03', 1.0), 'n\r', ('', 4.5), 'echo %errorlevel%\r'], setup=B)
compare('prog-ctrl-c', ['ping -n 6 127.0.0.1 >nul\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('prog-ctrl-c-seq', ['ping -n 6 127.0.0.1 >nul & echo after\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('prog-ctrl-c-and', ['ping -n 6 127.0.0.1 >nul && echo yes || echo no\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('for-ctrl-c', ['for /l %i in (1,1,100000000) do @rem\r', ('\x03', 0.8), 'echo %errorlevel%\r'])
compare('pause-ctrl-c', ['pause\r', ('\x03', 0.5), 'echo %errorlevel%\r'])
compare('setp-ctrl-c', ['set /p V=Name: \r', ('\x03', 0.5), 'echo [%V%] %errorlevel%\r'])
compare('confirm-ctrl-c', ['del d\r', ('\x03', 0.5), 'dir /b d\r'], setup={'d/a.txt': 'a'})
compare('pipe-ctrl-c', ['ping -n 6 127.0.0.1 | find "zzz"\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('c-switch-prog', [('\x03', 1.0)], switches='/d /c "ping -n 6 127.0.0.1 >nul"', end=None, banner=True)
compare('c-switch-batch', [('\x03', 1.0), 'y\r'], switches='/d /c t.bat', setup=B, end=None, banner=True)
compare('c-switch-seq', [('\x03', 1.0)], switches='/d /c "ping -n 6 127.0.0.1 >nul & echo after"', end=None, banner=True)
compare('k-switch-prog', [('\x03', 1.0), 'echo %errorlevel%\r'], switches='/d /k "ping -n 6 127.0.0.1 >nul"', banner=True)
B2 = {'t.bat': '@echo off\necho start\nping -n 5 127.0.0.1 >nul\necho reached\n',
     'p.bat': '@echo off\necho start\npause\necho reached\n',
     's.bat': '@echo off\necho start\nset /p V=Name: \necho reached [%V%]\n',
     'd/a.txt': 'a', 'a.txt': 'a\n', 'b.txt': 'b\n'}
compare('copy-ctrl-c', ['copy a.txt b.txt\r', ('\x03', 0.5), 'echo %errorlevel%\r'], setup=B2)
compare('date-ctrl-c', ['date\r', ('\x03', 0.5), 'echo %errorlevel%\r'], setup=B2)
expect('twice-wait', ['t.bat\r', ('\x03', 1.0), ('\x03', 0.5), ('', 4.5), 'echo %errorlevel%\r'], ['^CTerminate batch job (Y/N)?', '^Creached', '>echo %errorlevel%', '-1073741510'], setup=B2, env={'CMDRS_BRIDGE': '0'})
compare('pause-bat', ['p.bat\r', ('\x03', 0.5), 'y\r', 'echo %errorlevel%\r'], setup=B2)
compare('pause-bat-n', ['p.bat\r', ('\x03', 0.5), 'n\r', 'echo %errorlevel%\r'], setup=B2)
# Ctrl+C at SET /P inside a batch file: cmd.exe races here (it asks, or carries on without asking,
# depending on which thread gets there first). cmd-rs always asks, so only cmd-rs is checked.
expect('setp-bat', ['s.bat\r', ('\x03', 0.5), 'y\r', 'echo %errorlevel%\r'], ['Name: ^CTerminate batch job (Y/N)? y'], setup=B2, env={'CMDRS_BRIDGE': '0'})
expect('setp-bat-n', ['s.bat\r', ('\x03', 0.5), 'n\r', 'echo %errorlevel%\r'], ['Name: ^CTerminate batch job (Y/N)? n', 'reached []'], setup=B2, env={'CMDRS_BRIDGE': '0'})
compare('more', ['more\r', 'abc\r', ('\x03', 0.5), 'echo %errorlevel%\r'], setup=B2)
compare('c-batch-y', [('\x03', 1.0), 'y\r'], switches='/d /c "t.bat & echo after"', setup=B2, end=None, banner=True)
compare('c-batch-n', [('\x03', 1.0), 'n\r'], switches='/d /c "t.bat & echo after"', setup=B2, end=None, banner=True)
compare('batch-seq-y', ['t.bat & echo after\r', ('\x03', 1.0), 'y\r', 'echo %errorlevel%\r'], setup=B2)
compare('both-nul', ['ping -n 6 127.0.0.1 >nul 2>&1\r', ('\x03', 1.0), 'echo %errorlevel%\r'])
compare('to-file', ['ping -n 6 127.0.0.1 >o.txt 2>e.txt\r', ('\x03', 1.0), 'type e.txt\r', 'find /c "^C" o.txt\r'])

# ---- Tab completion, against cmd.exe (bridge off, so cmd-rs completes exactly as cmd does) ----------
T = {'alpha.txt': 'first\n', 'alpine.txt': 'second\n', 'beta dir/inner.txt': 'inside\n', 'gamma/g.txt': 'g\n', 'prog.bat': '@echo prog ran\n', 'a&b.txt': 'amp\n'}
compare('tab-first', ['type al\t\r'], setup=T)
compare('tab-second', ['type al\t\t\r'], setup=T)
compare('tab-cycle', ['type al\t\t\t\r'], setup=T)
compare('tab-back', ['type al\t\x1b[Z\r'], setup=T)
compare('tab-back-first', ['type al\x1b[Z\r'], setup=T)
compare('tab-dir-space', ['cd be\t\r', 'cd\r'], setup=T)
compare('tab-dirs-only', ['cd \t\r', 'cd\r'], setup=T)
compare('tab-dirs-only-2', ['cd \t\t\r', 'cd\r'], setup=T)
compare('tab-in-quotes', ['type "beta dir\in\t\r'], setup=T)
compare('tab-after-dir', ['type gamma\\t\r'], setup=T)
compare('tab-after-redirect', ['echo x>al\t\r', 'type alpha.txt\r'], setup=T)
compare('tab-none', ['type zz\t\r'], setup=T)
compare('tab-then-more', ['type al\t & echo done\r'], setup=T)
compare('tab-special', ['type a\t\t\t\r'], setup=T)
compare('tab-empty', ['type \t\r'], setup=T)
compare('tab-command', ['pro\t\r'], setup=T)
compare('tab-edit-after', ['type al\t\x08\x08\x08\x08\x08\x08\x08\x08\x08beta\t\r'], setup=T)
compare('tab-wild', ['type *.bat\t\r'], setup=T)
compare('tab-twice-two-words', ['copy al\t ga\t\r', 'dir /b gamma\r'], setup=T)
# the word is put where the console drew the line, however many cells its characters took
N = {'e\u0301te\u0301 one.txt': 'A\n', '\u6f22\u5b57 two.txt': 'B\n'}
compare('tab-accent', ['type e\u0301\t\r'], setup=N)
compare('tab-wide', ['echo x & type \u6f22\t\r'], setup=N)

# ---- where cmd.exe starts the word that Tab completes ---------------------------------------------
words = ['rem x|al\t', 'rem x<al\t', 'rem x>al\t', 'rem x^al\t', 'rem x+al\t', 'rem x%al\t', 'rem x!al\t', "rem x'al\t",
         'rem x[al\t', 'rem x]al\t', 'rem x{al\t', 'rem x}al\t', 'rem x)al\t', 'rem x~al\t', 'rem x`al\t', 'rem x"al\t', 'rem be"ta d\t',
         'rem .\\al\t', 'rem ./al\t', 'rem x/al\t', 'rem /al\t', 'rem gamma/\t', 'rem gamma\\\t', 'rem "gamma"\\\t', 'rem ..\\console-sb\\al\t',
         'rem "al\t\t', 'rem "be\t\\in\t', 'rem be\t\\\t', 'rem %cd%\\al\t', 'rem %windir%\\win.in\t', 'rem c:al\t', 'rem "x" "al\t', 'rem a"l\t', 'rem "a"l\t']
for i, s in enumerate(words):
    compare('w%02d %s' % (i, s.strip()), [s + '\r'], setup=T)

# ---- the Linux-style bridge (cmd-rs only: what is on the screen afterwards) -------------------------
HOME = os.environ['USERPROFILE']
expect('bridge-cd-slash', ['cd /Windows\r', 'cd\r'], ['C:\\Windows'], setup=T)
expect('bridge-cd-home', ['cd ~\r', 'cd\r'], [HOME], setup=T)
expect('bridge-pwd', ['pwd\r'], ['SB'], setup=T)
expect('bridge-ls', ['ls\r'], ['alpha.txt', 'gamma'], setup=T)
expect('bridge-ls-dir', ['ls gamma/\r'], ['g.txt'], setup=T)
expect('bridge-cat', ['cat alpha.txt\r'], ['first'], setup=T)
expect('bridge-touch', ['touch new.txt\r', 'if exist new.txt echo made-ok\r'], ['made-ok'], setup=T)
expect('bridge-rm', ['rm alpine.txt\r', 'if not exist alpine.txt echo gone-ok\r'], ['gone-ok'], setup=T)
expect('bridge-cp', ['cp alpha.txt copy.txt\r', 'cat copy.txt\r'], ['first'], setup=T)
expect('bridge-mv', ['mv alpha.txt moved.txt\r', 'if exist moved.txt if not exist alpha.txt echo moved-ok\r'], ['moved-ok'], setup=T)
expect('bridge-which', ['which cmd\r', 'which echo\r'], ['\\system32\\cmd.exe', 'echo: shell built-in command'], setup=T)
expect('bridge-export', ['export FOO=bar\r', 'echo [%FOO%]\r', 'unset FOO\r', 'echo [%FOO%]\r'], ['[bar]', '[%FOO%]'], setup=T)
expect('bridge-ll', ['ll\r'], ['alpha.txt', '-rw-r--r--', 'drwxr-xr-x', 'gamma/'], setup=T)
expect('bridge-history', ['echo one-thing\r', 'history\r'], ['echo one-thing'], setup=T)
expect('bridge-dot-slash', ['./prog.bat\r'], ['prog ran'], setup=T)
expect('bridge-dev-null', ['echo hi > /dev/null\r', 'echo after-null\r'], ['after-null'], setup=T)
expect('bridge-mnt', ['cd /mnt/c/Windows\r', 'cd\r'], ['C:\\Windows'], setup=T)
expect('bridge-tab-slash', ['cd /Win\t\r', 'cd\r'], ['cd /Windows/', 'C:\\Windows'], setup=T)
expect('bridge-tab-mnt', ['cd /mnt/c/Win\t\r', 'cd\r'], ['cd /mnt/c/Windows/', 'C:\\Windows'], setup=T)
expect('bridge-tab-var', ['echo %SystemR\t\r'], ['echo %SystemRoot%'], setup=T)
expect('bridge-tab-dir-slash', ['cat gamma/\t\r'], ['cat gamma/g.txt'], setup=T)
expect('bridge-tab-command', ['ech\t hello-there\r'], ['echo hello-there'], setup=T)
expect('bridge-tab-redirect', ['echo x >al\t\r', 'type alpha.txt\r'], ['echo x >alpha.txt'], setup=T)
expect('bridge-switch-still', ['dir /b\r', 'cd /d C:\\Windows\r', 'cd\r', 'echo a/b\r'], ['alpha.txt', 'C:\\Windows', 'a/b'], setup=T)
expect('bridge-off', ['ls\r'], ["'ls' is not recognized as an internal or external command"], setup=T, env={'CMDRS_BRIDGE': '0'})
