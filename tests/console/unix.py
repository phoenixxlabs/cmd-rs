# The Unix commands at the prompt: what only a console shows (columns, the pager, Ctrl+C, aliases, Tab).
#     python tests/console/runner.py tests/console/unix.py
import datetime

U = {'alpha.txt': 'first\nsecond apple\nthird\n', 'alpine.txt': 'second\n', 'beta dir/inner.txt': 'inside\n', 'gamma/g.txt': 'g\n',
     'long.txt': ''.join(f'line {n}\n' for n in range(1, 201)), 'run.bat': '@echo off\nls gamma\nfind . -name g.txt\n', 'mixed.txt': 'b\nA\na\nB\n'}
YEAR = str(datetime.date.today().year)

# listing
expect('ls-columns', ['ls\r'], ['alpha.txt  alpine.txt  beta dir  gamma  long.txt'], setup=U)
expect('ls-one-column', ['ls -1\r'], ['alpha.txt\nalpine.txt\nbeta dir'], setup=U)
expect('ls-long', ['ls -l alpha.txt gamma\r'], ['-rw-r--r-- 1 ', ' alpha.txt', 'gamma:', ' g.txt'], setup=U)
expect('ll-la', ['ll gamma\r', 'la\r'], ['drwxr-xr-x', './', '../', 'g.txt', 'alpha.txt  alpine.txt'], setup=U)
expect('ls-missing', ['ls nope\r', 'echo [%errorlevel%]\r'], ["ls: cannot access 'nope': No such file or directory", '[2]'], setup=U)

# quoting at the prompt: single quotes keep | ^ & < > for a Unix command, and only for one
expect('grep-single-quotes', ["grep -E 'first|third' alpha.txt\r"], ['first\nthird'], setup=U)
expect('grep-caret', ["grep '^sec' alpha.txt\r"], ['second apple'], setup=U)
expect('sed-specials', ["sed -n 's/^\\(sec\\)ond/<\\1>&|/p' alpha.txt\r"], ['<sec>second| apple'], setup=U)
expect('pipe-chain', ["cat alpha.txt alpine.txt | grep -v 'third' | sort -u | wc -l\r"], ['\n3\n'], setup=U)
expect('pipe-into-windows', ['ls -1 | find /c ".txt"\r'], ['\n4\n'], setup=U)
expect('echo-keeps-cmd-rules', ["echo 'a|b'\r"], ["'b'' is not recognized"], setup=U)
expect('redirect-out', ["grep -c 'second' alpha.txt alpine.txt > out.txt\r", 'type out.txt\r'], ['alpha.txt:1', 'alpine.txt:1'], setup=U)

# the names Windows has too: by the look of the arguments
expect('find-unix', ['find . -name "*.txt" -maxdepth 1\r'], ['.\\alpha.txt', '.\\alpine.txt', '.\\long.txt'], setup=U)
expect('find-windows', ['find "second" alpha.txt\r'], ['---------- ALPHA.TXT', 'second apple'], setup=U)
expect('sort-unix', ['sort mixed.txt\r'], ['a\nA\nb\nB'], setup=U)
expect('sort-windows', ['sort /r mixed.txt\r'], ['B\nb'], setup=U)
expect('sort-bytes', ['set LC_ALL=C\r', 'sort mixed.txt\r'], ['A\nB\na\nb'], setup=U)
expect('date-unix', ['date +%Y-xx\r'], [YEAR + '-xx'], setup=U)
expect('mkdir-p', ['mkdir -p one/two/three\r', 'ls one/two\r'], ['three'], setup=U)
expect('time-command', ['time echo timed-ok\r'], ['timed-ok', 'real', '0m0.'], setup=U)

# inside a batch file the Windows meanings stay, and the new names still work
expect('batch-file', ['run.bat\r'], ['g.txt', 'Parameter format not correct'], setup=U)
expect('all-off', ['grep x alpha.txt\r'], ["'grep' is not recognized as an internal or external command"], setup=U, env={'CMDRS_BRIDGE': '0'})

# things that run until told to stop, and the pager
expect('less-pages', ['less long.txt\r', (' ', 0.3), ('G', 0.3), ('q', 0.3), 'echo after-less\r'], ['after-less'], setup=U)
expect('less-short-file', ['less alpha.txt\r', 'echo after-less\r'], ['first\nsecond apple\nthird', 'after-less'], setup=U)
expect('less-from-pipe', ['cat long.txt | less\r', ('/line 150\r', 0.3), ('q', 0.3), 'echo after-pipe\r'], ['after-pipe'], setup=U)
expect('watch-stops', ['watch -n 1 echo tick\r', ('\x03', 1.5), 'echo after-watch\r'], ['after-watch'], setup=U)
expect('tail-follow-stops', ['tail -f alpha.txt\r', ('\x03', 0.6), 'echo after-tail\r'], ['third', 'after-tail'], setup=U)
expect('yes-stops', ['yes\r', ('\x03', 0.4), 'echo after-yes\r'], ['after-yes'], setup=U)
expect('sleep-stops', ['sleep 30\r', ('\x03', 0.4), 'echo after-sleep\r'], ['after-sleep'], setup=U)
expect('yes-head', ['yes ok | head -2\r', 'echo after-head\r'], ['ok\nok\n', 'after-head'], setup=U)

# aliases and history live in the console
expect('alias', ["alias hi='echo hello-alias'\r", 'hi there\r', 'alias\r', 'unalias hi\r', 'hi\r'], ['hello-alias there', "alias hi='echo hello-alias'", "'hi' is not recognized"], setup=U)
expect('history-numbered', ['echo one-thing\r', 'history\r'], ['    1  echo one-thing', '    2  history'], setup=U)

# Tab knows the new names
expect('tab-command', ['gre\t -c first alpha.txt\r'], ['grep -c first alpha.txt', '\n1\n'], setup=U)
expect('tab-argument', ['wc -l alp\t\r'], ['wc -l alpha.txt', '3 alpha.txt'], setup=U)

# the rest of the family, once each
expect('which', ['which grep ls cmd\r'], ['grep: shell built-in command', 'ls: shell built-in command', '\\system32\\cmd.exe'], setup=U)
expect('man', ['man tail\r'], ['Usage:', 'tail [-n lines]'], setup=U)
expect('help-switch', ['cut --help\r'], ['Usage:', 'cut -f list'], setup=U)
expect('env-run', ['env GREETING=hello cmd /c echo %GREETING%-there\r', 'echo [%GREETING%]\r'], ['hello-there', '[%GREETING%]'], setup=U)
expect('export-path-list', ['export T_PATH=/mnt/c/tools:~/bin\r', 'echo %T_PATH%\r'], ['C:\\tools;' + os.environ['USERPROFILE'] + '\\bin'], setup=U)
expect('xargs', ['echo alpine.txt | xargs cat\r'], ['second'], setup=U)
expect('wc-and-head', ['wc -l long.txt\r', 'head -2 long.txt\r', 'tail -n 1 long.txt\r'], ['200 long.txt', 'line 1\nline 2', 'line 200'], setup=U)
expect('diff', ['diff alpha.txt alpine.txt\r'], ['1,3c1', '< first', '> second'], setup=U)
expect('rm-recursive', ['rm -rf gamma "beta dir"\r', 'ls\r'], ['alpha.txt  alpine.txt  long.txt'], setup=U)
expect('uname-nproc', ['uname -s\r', 'nproc\r'], ['Windows_NT'], setup=U)
expect('ps', ['ps\r'], ['PID TTY', 'cmd-rs.exe'], setup=U)

# the second round: awk at the prompt, top, and the question before the machine is shut down
expect('awk-fields', ["awk '{print $2, NR}' alpha.txt\r"], ['apple 2'], setup=U)
expect('awk-pipes-and-quotes', ["cat alpha.txt | awk -F' ' '/sec|thi/ {n++} END {print n \" hits\"}'\r"], ['2 hits'], setup=U)
expect('awk-double-quotes', ['awk "{ print NR }" alpine.txt\r'], ['\n1\n'], setup=U)
expect('awk-getline-command', ["awk 'BEGIN {\"echo piped\" | getline x; print x \"-ok\"}'\r"], ['piped-ok'], setup=U)
expect('awk-stops', ["awk 'BEGIN {while (1) n++}'\r", ('\x03', 0.6), 'echo after-awk\r'], ['after-awk'], setup=U)
expect('top-quits', ['top\r', ('M', 1.2), ('q', 0.6), 'echo after-top\r'], ['after-top'], setup=U)
expect('top-ctrl-c', ['top -d 1\r', ('\x03', 1.2), 'echo after-top\r'], ['after-top'], setup=U)
expect('top-batch', ['top -b -n 1 | head -7\r'], ['Tasks:', 'MiB Mem', 'PID USER'], setup=U)
expect('reboot-asks', ['reboot\r', 'n\r', 'echo still-here\r'], ['Restart this computer now?', 'Not done.', 'still-here'], setup=U)
expect('poweroff-asks', ['poweroff\r', '\r', 'echo still-here\r'], ['Shut down this computer now?', 'Not done.', 'still-here'], setup=U)
expect('paste-comm-cmp', ['paste -d, alpha.txt alpine.txt\r', 'cmp alpha.txt alpine.txt\r'], ['first,second', 'alpha.txt alpine.txt differ: byte 1, line 1'], setup=U)
expect('time-all-three', ['time sleep 0.2\r'], ['real', 'user', 'sys'], setup=U)
expect('tab-awk', ['aw\t "{print 7}" alpine.txt\r'], ['awk "{print 7}"', '\n7\n'], setup=U)

# the start-up file: aliases that outlive the window (the home folder is a test one)
import tempfile
os.makedirs(WORK, exist_ok=True)
HOME = tempfile.mkdtemp(prefix='home-', dir=WORK)  # goes away with it
open(os.path.join(HOME, '.cmdrsrc'), 'w').write("# mine\nalias gs='echo from-startup'\n")
expect('startup-file', ['gs\r'], ['from-startup'], switches='', setup=U, env={'USERPROFILE': HOME})
expect('startup-file-skipped', ['gs\r'], ["'gs' is not recognized"], switches='/d', setup=U, env={'USERPROFILE': HOME})
