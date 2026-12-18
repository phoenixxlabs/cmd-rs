# The dressed window: the welcome, the coloured prompt, and the line editor that reads its own keys.
# None of it exists under /D, so these cases start the shell without it, each with a home folder of its own.
#     python tests/console/runner.py tests/console/dress.py
import re, tempfile, conpty

UP, DOWN, RIGHT, LEFT, DEL, HOME, END = '\x1b[A', '\x1b[B', '\x1b[C', '\x1b[D', '\x1b[3~', '\x1b[H', '\x1b[F'
USER, HOST = os.environ.get('USERNAME', ''), os.environ.get('COMPUTERNAME', '')
F = {'alpha.txt': 'first\n', 'beta.txt': 'second\n'}
# room for 70 characters after the prompt, however long the names in it are here
COLS = conpty.COLS = max(120, len(f'{USER}@{HOST}:{BOX} (feature-x)> ') + 70)

def home(files=None):
    os.makedirs(WORK, exist_ok=True)
    h = tempfile.mkdtemp(prefix='home-', dir=WORK)
    for name, body in (files or {}).items():
        with open(os.path.join(h, name), 'w', encoding='utf-8') as f: f.write(body)
    return h

def dressed(name, steps, wanted, unwanted=(), files=None, env=None, setup=None, end='exit\r', h=None):
    h = h or home(files)
    e = {'USERPROFILE': h, 'LOCALAPPDATA': h, 'APPDATA': h}
    e.update(env or {})
    t, code, title = one(RS, steps, '', setup, e, end)
    missing = [x for x in wanted if x.lower() not in t.lower()]
    there = [x for x in unwanted if x.lower() in t.lower()]
    good = not missing and not there
    results.append(good)
    print(('ok    ' if good else 'MISS  ') + name)
    if not good:
        print('    missing: ' + repr(missing) + '  should not be there: ' + repr(there)); print('\n'.join('    | ' + l for l in t.splitlines()))

# the welcome
dressed('welcome', ['echo hi\r'], ['Welcome back, ' + USER, 'Memory', 'Up', 'Disk', '\nhi\n'])
dressed('welcome-own-words', ['echo hi\r'], ['Welcome back', 'these are my own words'], files={'.cmdrs_motd': 'these are my own words\n'})
dressed('welcome-hushed', ['echo hi\r'], ['\nhi\n'], unwanted=['Welcome back'], files={'.hushlogin': ''})
dressed('welcome-off', ['echo hi\r'], ['\nhi\n'], unwanted=['Welcome back'], env={'CMDRS_WELCOME': '0'})
dressed('plain', ['echo hi\r'], ['SB>echo hi'], unwanted=['Welcome back', USER + '@'], env={'CMDRS_PLAIN': '1'})
dressed('motd-command', ['cls\r', 'motd\r'], ['Welcome back', 'again and again'], files={'.cmdrs_motd': 'again and again\n'})

# the prompt
# Stop branch discovery at the sandbox even when running inside a checkout.
dressed('resize-first-key', [(None, COLS - 10), 'echo aligned\r'], ['SB> echo aligned'], setup={'.git': None})
dressed('prompt', ['echo hi\r'], [f'{USER}@{HOST}:SB> echo hi'], setup={'.git': None})
dressed('prompt-home', ['cd ~\r', 'echo hi\r'], [f'{USER}@{HOST}:~> echo hi'])
dressed('prompt-branch', ['echo hi\r'], ['SB (feature-x)> echo hi'], setup={'.git/HEAD': 'ref: refs/heads/feature-x\n'})
dressed('prompt-branch-from-below', ['cd sub\r', 'echo hi\r'], ['sub (main)> echo hi'], setup={'.git/HEAD': 'ref: refs/heads/main\n', 'sub/x.txt': 'x\n'})
dressed('prompt-ps1', ['echo hi\r'], [f'[{USER} {os.path.basename(BOX)}]$ echo hi'], env={'PS1': '[\\u \\W]\\$ '})
dressed('prompt-of-cmd', ['prompt $G$G$S\r', 'echo hi\r'], ['>> echo hi'])

# the editor
dressed('edit-line', ['echo abc\r'], ['\nabc\n'])
dressed('edit-insert', ['echo ac', LEFT, 'b\r'], ['\nabc\n'])
dressed('edit-home-delete-end', ['XXecho mid', '\x01', DEL + DEL, '\x05', '!\r'], ['\nmid!\n'])
dressed('edit-home-end-keys', ['cho mid', HOME, 'e', END, '?\r'], ['\nmid?\n'])
dressed('edit-backspace', ['echo abcX\x7f\r'], ['\nabc\n'])
dressed('edit-word-back', ['echo one two', '\x17', 'three\r'], ['\none three\n'])
dressed('edit-kill', ['echo keep drop', LEFT * 5, '\x0b', '\r'], ['\nkeep\n'], unwanted=['\nkeep drop\n'])
dressed('edit-kill-start', ['nonsense echo kept', LEFT * 9, '\x15', '\r'], ['\nkept\n'])
dressed('edit-escape', ['rubbish', '\x1b', 'echo clean\r'], ['\nclean\n'], unwanted=["'rubbish'"])
dressed('edit-history-up', ['echo alpha\r', 'echo beta\r', UP + UP, '-again\r'], ['\nalpha-again\n'])
dressed('edit-history-down', ['echo alpha\r', 'echo beta\r', UP + UP + DOWN, '-again\r'], ['\nbeta-again\n'])
dressed('edit-history-prefix', ['echo alpha\r', 'dir /b\r', 'ec', UP, '-pre\r'], ['\nalpha-pre\n'], setup=F)
dressed('edit-suggestion', ['echo suggested-text\r', 'echo sug', RIGHT, '-x\r'], ['\nsuggested-text-x\n'])
dressed('edit-suggestion-shown', ['echo suggested-text\r', 'cls\r', ('echo sug', 0.6)], ['echo suggested-text'], end='')
dressed('edit-search', ['echo findme-123\r', 'dir /b\r', '\x12', 'findme', '\x05', '-r\r'], ['\nfindme-123-r\n'], setup=F)
dressed('edit-search-runs', ['set /a 6*7\r', 'cls\r', '\x12', '6*7', '\r'], ['42'], setup=F)
dressed('edit-ctrl-c', ['echo abandoned', ('\x03', 0.5), 'echo after\r'], ['abandoned^C', '\nafter\n'])
dressed('edit-ctrl-d', ['echo before\r', '\x04'], ['\nbefore\n', 'exit'], end='')
dressed('edit-tab', ['type al\t\r'], ['type alpha.txt', '\nfirst'], setup=F)
dressed('edit-tab-cycles', ['type \t\t\r'], ['type beta.txt', '\nsecond'], setup=F)
dressed('edit-bare-dash', [('ls -', 0.5)], ['> ls -'], unwanted=['--color'], files={'.cmdrs_history': 'ls --color=always -\n'}, end='')
dressed('edit-short-flags', ['ls -', RIGHT, '\t\t\r'], ['> ls -a'], unwanted=['--color'], files={'.cmdrs_history': 'ls --color=always -\n'})
dressed('edit-long-value', ['ls --col\tne\t\r'], ['> ls --color=never'])
dressed('edit-tab-value-cycle', ['ls --col\t\t\t\r'], ['> ls --color=always'])
dressed('edit-tab-after-separator', ['ls -- -\t\r'], ['> ls -- -dash.txt'], setup={'-dash.txt': 'data'})
dressed('edit-tab-hidden-history', ['type al\t', RIGHT, '\r'], ['> type alpha.txt', '\nfirst'], unwanted=['extra'], setup=F,
        files={'.cmdrs_history': 'type alpha.txt extra\n'})
dressed('edit-end-no-accept', ['echo sug', END, '\r'], ['\nsug\n'], files={'.cmdrs_history': 'echo suggested\n'})
dressed('edit-tab-nested', ['type fol\t\t\r'], ['type "folder one\\inner.txt"', '\ninside'], setup={'folder one/inner.txt': 'inside\n'})
dressed('edit-tab-dir-only', ['cd fo\t\r', 'cd\r'], ['> cd folder', '\nSB\\folder\n'], setup={'foo.txt': '', 'folder/file': ''})
dressed('edit-tab-midline', ['echo al.txt tail', LEFT * 9, '\t\r'], ['\nalpha.txt tail\n'], setup=F)
dressed('edit-tab-alias', ['shortc\t hi\r'], ['\nsaid hi\n'], files={'.cmdrsrc': "alias shortcut='echo said'\n"})
dressed('edit-tab-command-not-folder', ['gre\t\t -c first alpha.txt\r'], ['> grep -c first alpha.txt', '\n1\n'],
        setup={**F, 'grep/child': '', 'green.txt': ''})
dressed('edit-tab-subcommand-not-folder', ['git stat\t\t', '\x03'], ['> git status^C'], setup={'status/child': ''})
dressed('edit-tab-command-no-match', ['zzfol\t', '\x03'], ['> zzfol^C'], setup={'zzfolder/child': ''})
dressed('edit-tab-explicit-folder', ['cd ./zzfo\t\r', 'cd\r'], ['\nSB\\zzfolder\n'], setup={'zzfolder/child': ''})
dressed('edit-wraps', ['set V=' + 'x' * (COLS + 30) + '\r', f'echo %V:~{COLS + 25},5%end\r'], ['\nxxxxxend\n'])
dressed('edit-wraps-and-edits', ['cho ' + 'y' * (COLS + 30) + 'end', HOME, 'e', END, '\x7f\x7f\x7f', 'fin\r'], ['yyyyfin\n'])
dressed('edit-unicode', ['echo éè漢X', LEFT * 2, '-', '\r'], ['\néè-漢X\n'])
dressed('edit-alias', ["alias say='echo said'\r", 'say hello\r'], ['\nsaid hello\n'])
dressed('edit-startup-alias', ['gs\r'], ['\nfrom-startup\n'], files={'.cmdrsrc': "alias gs='echo from-startup'\n"})
dressed('edit-more', ['echo a ^\r', 'b\r'], ['More?', '\na b\n'])
dressed('edit-unix', ["cat alpha.txt | grep -c first\r"], ['\n1\n'], setup=F)
dressed('edit-editor-off', ['echo plain-read\r'], ['Welcome back', '\nplain-read\n'], env={'CMDRS_EDITOR': '0'})

# history
dressed('history-listed', ['echo a1\r', 'history\r'], ['    1  echo a1', '    2  history'])
dressed('history-not-doubled', ['echo a1\r', 'echo a1\r', ' echo secret\r', 'history\r'], ['    2  history'], unwanted=['echo secret\n    '])
H = home()
dressed('history-kept-1', ['echo persisted-line\r'], ['\npersisted-line\n'], h=H)
dressed('history-kept-2', ['history\r', 'echo pers', RIGHT, '-two\r'], ['    1  echo persisted-line', '\npersisted-line-two\n'], h=H)
dressed('history-cleared', ['history -c\r', 'echo fresh\r', 'history\r'], ['    1  echo fresh'], unwanted=['persisted-line'], h=H)
dressed('edit-word-delete-key', ['echo one two\x08three\r'], ['\none three\n'])

# colour reaches the screen (the raw text the console sent, not the picture of it)
def raw_case(name, steps, wanted, env=None):
    d = box(F)
    h = home()
    e = {'USERPROFILE': h, 'LOCALAPPDATA': h, 'APPDATA': h}
    e.update(env or {})
    text = session(RS, steps, d, clean_env(e), raw=True)[0]
    # a console may pass colours on as they were written or write them out its own way: (either, or)
    missing = [x for x in wanted if not any(way in text for way in (x if isinstance(x, tuple) else (x,)))]
    results.append(not missing)
    print(('ok    ' if not missing else 'MISS  ') + name)
    if not missing:
        return
    print('    missing: ' + repr(missing)); print('    ' + repr(text[-1500:]))

raw_case('colour-command-known', ['echo hi\r'], [('\x1b[32', '\x1b[1;32')])
raw_case('colour-command-unknown', ['nosuchthing-xyz\r'], ['\x1b[31'])
raw_case('colour-off', ['nosuchthing-xyz\r'], ['nosuchthing-xyz'], env={'NO_COLOR': '1'})
raw_case('colour-diff', ['diff alpha.txt beta.txt\r'], ['\x1b[31', '\x1b[32'])

# the F keys of the console's editor, bash's !! and !$, and LS_COLORS
dressed('edit-f3', ['echo copied-line\r', 'echo ', '\x1bOR', '-f3\r'], ['\ncopied-line-f3\n'])
dressed('edit-f5', ['echo whole-line\r', '\x1b[15~', '-f5\r'], ['\nwhole-line-f5\n'])
dressed('edit-f1', ['echo abc\r', '\x1bOP' * 6, 'Z\r'], ['\naZ\n'])
dressed('edit-f7-list', ['echo first-one\r', 'echo second-one\r', 'cls\r', ('\x1b[18~', 0.6)], ['    1  echo first-one', '    2  echo second-one', '    3  cls'], end='')
dressed('edit-f7-runs', ['echo first-one\r', 'echo second-one\r', 'cls\r', ('\x1b[18~', 0.4), UP, '\r'], ['\nsecond-one\n'], unwanted=['    1  echo first-one'])
dressed('edit-f7-edits', ['echo first-one\r', 'echo second-one\r', 'cls\r', ('\x1b[18~', 0.4), UP + UP, RIGHT, '-more\r'], ['\nfirst-one-more\n'])
dressed('edit-f7-escape', ['echo first-one\r', 'cls\r', 'echo ty', ('\x1b[18~', 0.4), '\x1b', 'ped\r'], ['\ntyped\n'], unwanted=['    1  echo first-one'])
dressed('edit-f2', ['echo abc-def\r', '\x1bOQ', '-', 'X\r'], ['\nabcX\n'])
dressed('edit-f4', ['echo abc-def', HOME, RIGHT * 5, '\x1bOS', '-', '\r'], ['\n-def\n'])
dressed('edit-f9', ['echo nine-a\r', 'echo nine-b\r', '\x1b[20~', '1', '\r', '-x\r'], ['\nnine-a-x\n'])
dressed('edit-f8', ['echo alpha\r', 'dir /b\r', 'ec', '\x1b[19~', '-f8\r'], ['\nalpha-f8\n'], setup=F)
dressed('bang-bang', ['echo again\r', '!!\r', 'echo [!!]\r'], ['\n[echo again]\n'])
dressed('bang-dollar', ['echo one two last-word\r', 'echo got !$\r'], ['echo got last-word', '\ngot last-word\n'])
dressed('bang-left-alone', ['echo a\r', "echo 'keep !!' hi!\r"], ["\n'keep !!' hi!\n"])
raw_case('colour-ls-colors', ['ls\r'], ['\x1b[33'], env={'LS_COLORS': 'di=01;34:*.txt=33'})

# what comes from .git is shown only if git would have written it, and looked for only on this machine
dressed('prompt-branch-escape', ['echo hi\r'], ['SB> echo hi'], unwanted=['(a'], setup={'.git/HEAD': 'ref: refs/heads/a\x1b]0;PWNED\x07b\n'})
dressed('prompt-branch-one-line', ['echo hi\r'], ['SB (a)> echo hi'], unwanted=['PWNED'], setup={'.git/HEAD': 'ref: refs/heads/a\nPWNED\n'})
dressed('prompt-worktree', ['cd tree\r', 'echo hi\r'], ['tree (side)> echo hi'], setup={'tree/.git': 'gitdir: ../main/worktrees/x\n', 'main/worktrees/x/HEAD': 'ref: refs/heads/side\n'})
dressed('prompt-worktree-absolute', ['cd tree\r', 'echo hi\r'], ['tree (side)> echo hi'],
        setup={'tree/.git': f'gitdir: {BOX}/g\n'.replace('\\', '/'), 'g/HEAD': 'ref: refs/heads/side\n'})
for n, start in enumerate(['//?/', '//./', '\\\\localhost\\']):
    away = start + (BOX.replace(':', '$', 1) if n == 2 else BOX) + '/g\n'
    dressed(f'prompt-worktree-elsewhere-{n + 1}', ['cd tree\r', 'echo hi\r'], ['tree> echo hi'], unwanted=['(side)'], setup={'tree/.git': 'gitdir: ' + away, 'g/HEAD': 'ref: refs/heads/side\n'})
dressed('prompt-folder-marks', ['cd a\t\r', 'echo hi\r'], ['\\a?b?c> echo hi'], setup={'a\u202eb\x9bc/x': ''})

# suggestions: an option that leads to something is a command, options alone are left to Tab
def recalled(line): return {'.cmdrs_history': line + '\n'}
dressed('hint-option-and-value', ['echo', ('', 0.4)], ['> echo -m http.server'], files=recalled('echo -m http.server'), end='')
dressed('hint-option-accepted', ['echo', RIGHT, '\r'], ['\n-m http.server\n'], files=recalled('echo -m http.server'))
dressed('hint-options-only', ['ls', ('', 0.4)], ['> ls'], unwanted=['-la'], files=recalled('ls -la'), end='')
dressed('hint-control-characters', ['echo', ('', 0.4)], ['> echo'], unwanted=['PWNED'], files=recalled('echo \x1b]0;PWNED\x07'), end='')
dressed('hint-longer-than-the-screen', ['dir /b\r', ('e', 0.5)], ['keep.txt', '...'], files=recalled('echo ' + 'abcdefghi ' * 900), setup={'keep.txt': ''}, end='')

# Tab where a bracket holds names, and where it holds commands
Z = {'zeta.txt': 'Z\n', 'zulu/x': ''}
dressed('tab-for-list', ['for %i in (zet\t) do @echo got-%i\r'], ['\ngot-zeta.txt\n'], setup=Z)
dressed('tab-for-file', ['for /f %i in (zet\t) do @echo got-%i\r'], ['\ngot-Z\n'], setup=Z)
dressed('tab-for-command', ["for /f %i in ('git sta\t", '\x03'], ["in ('git status^C"], setup=Z)
dressed('tab-do-command', ['for %i in (a) do git sta\t', '\x03'], ['do git status^C'], setup=Z)
dressed('tab-block-command', ['if 1==1 (git sta\t', '\x03'], ['(git status^C'], setup=Z)
dressed('tab-first-word-file', ['zet\t', '\x03'], ['> zeta.txt^C'], setup=Z)
dressed('tab-alias-subcommand', ['g sta\t', '\x03'], ['> g status^C'], files={'.cmdrsrc': 'alias g=git\n'})
dressed('tab-alias-folders', ['go z\t\r', 'cd\r'], ['\nSB\\zulu\n'], files={'.cmdrsrc': 'alias go=cd\n'}, setup=Z)

# cells: the cursor has to be where the console put the character. What is typed shows it
dressed('cells-emoji', ['echo \u2705\u2b50 abc', LEFT * 3, 'X', ('', 0.3)], ['> echo \u2705\u2b50 Xabc'], end='')
dressed('cells-family', ['echo \U0001F468\u200d\U0001F469\u200d\U0001F467 abc', LEFT * 3, 'X', ('', 0.3)], ['> echo \U0001F468\u200d\U0001F469\u200d\U0001F467 Xabc'], end='')
dressed('cells-flag', ['echo \U0001F1F8\U0001F1EA abc', LEFT * 4, 'X\r'], ['\n\U0001F1F8\U0001F1EAX abc\n'])
dressed('cells-accent', ['echo e\u0301e\u0301 abc', LEFT * 3, 'X', ('', 0.3)], ['> echo e\u0301e\u0301 Xabc'], end='')
dressed('cells-accent-whole', ['echo e\u0301', '\x7f', 'x\r'], ['\nx\n'])
dressed('cells-wide-at-the-edge', ['cls\r', 'echo ' + 'x' * (COLS - len(f'{USER}@{HOST}:{BOX}> ') - 6) + '\u6f22abc', LEFT * 2, ('Z', 0.4)], ['x\n\u6f22aZbc'], end='')
dressed('history-tab', [UP, ('!', 0.4)], ['!'], unwanted=['\t'], files=recalled('echo a\tb'), end='')
dressed('history-control-characters', [UP, ('', 0.4)], ['> echo ^[]0;PWNED^Gx'], files=recalled('echo \x1b]0;PWNED\x07x'), end='')
dressed('resize-keeps-the-cursor', ['echo e\u0301e\u0301 abc', LEFT * 3, (None, COLS - 10), 'X', ('', 0.3)], ['> echo e\u0301e\u0301 Xabc'], end='')
dressed('resize-keeps-the-cursor-tabs', [UP, LEFT * 2, (None, COLS - 10), 'X', ('', 0.3)], ['b       Xcd'], files=recalled('echo a\tb\tcd'), end='')

# keys
def press(vk, c, down=1, state=0, times=1): return f'\x1b[{vk};0;{ord(c)};{down};{state};{times}_'
dressed('key-held-down', ['echo ', press(65, 'a', times=4) + press(65, 'a', 0), '\r'], ['\naaaa\n'])
dressed('key-rollover', ['echo ', press(65, 'a') + press(66, 'b') + press(65, 'a', 0) + press(66, 'b', 0), ('', 0.4)], ['> echo ab'], end='')
dressed('keys-by-word', ['echo one two three', '\x1bb', '\x1bb', 'X', '\x1bf', 'Y', '\x1bd', '\r'], ['\none XtwoY\n'])
dressed('keys-last-word', ['echo a first\r', 'echo b "second one"\r', 'echo got ', '\x1b.', '\x1b.', '\r'], ['\ngot first\n'])
dressed('keys-yank', ['echo one two three', '\x17\x17', 'mid ', '\x19', '\r'], ['\none mid two three\n'])
dressed('keys-cut-both-ways', ['rubbish echo abc rubbish', LEFT * 8, '\x1b[1;5F', '\x01', RIGHT * 8, '\x1b[1;5H', '\r'], ['\nabc\n'])
dressed('keys-undo', ['echo one two', '\x17', '\x1a', '-back\r', 'echo lost', '\x1b', '\x1f', '-found\r'], ['\none two-back\n', '\nlost-found\n'])
dressed('keys-oldest-newest', ['\x1b[5~', '-old\r', 'echo x', '\x1b[6~', '-new\r'], ['\nfirst-old\n', '\nfirst-old-new\n'], files=recalled('echo first\necho last'))
dressed('search-any-case', ['\x12', 'OLDLINE', '\r'], ['\noldline\n'], files=recalled('echo oldline'))
dressed('search-failed', ['\x12', ('zzz', 0.4)], ["(failed reverse-i-search)`zzz':"], files=recalled('echo oldline'), end='')
dressed('f7-scrolls', ['cls\r', ('\x1b[18~', 0.4), UP * 25, '\r'], ['\nn15\n'], files=recalled('\n'.join(f'echo n{n}' for n in range(40))))
dressed('paste-indented', ['\techo hi\r\t\techo there\r'], ['\nhi\n', '\nthere\n'], setup=Z)

# the pager: the last cell of a full row, wide characters, what would move the terminal
EDGE = 'x' * (COLS - 1) + 'Z'
dressed('less-full-row', ['less long.txt\r', ('', 0.4)], ['xZ\nline 2\n'], setup={'long.txt': EDGE + '\n' + ''.join(f'line {n}\n' for n in range(2, conpty.ROWS * 2))}, end='')
dressed('less-shows-escapes', ['less c.txt\r'], ['ESC[31mredESC[0m ESC]0;PWNED^G'], setup={'c.txt': '\x1b[31mred\x1b[0m \x1b]0;PWNED\x07\n'})
dressed('less-numbers', ['less -N alpha.txt\r'], ['      1 first'], setup=F)
dressed('less-unknown-option', ['less -Z alpha.txt\r', 'echo [%errorlevel%]\r'], ["less: invalid option -- 'Z'", '[1]'], setup=F)

# A full-screen program that was killed leaves its screen and modes behind, and the wheel would then go through the
# commands instead of the text. What the terminal is left with is what counts, so the modes are read as they were sent.
KILLED = """import sys, os, time, ctypes
k = ctypes.WinDLL('kernel32'); k.GetStdHandle.restype = ctypes.c_void_p
k.SetConsoleMode(ctypes.c_void_p(k.GetStdHandle(-11)), 7)
k.SetConsoleMode(ctypes.c_void_p(k.GetStdHandle(-10)), 0x208)
sys.stdout.write(chr(27) + '[?1049h' + ''.join(chr(27) + '[?%dh' % n for n in (1000, 1002, 1003, 1006, 2004)) + 'FULL')
sys.stdout.flush(); time.sleep(0.5); os._exit(1)
"""
def modes_left(name, steps, setup=None):
    h = home()
    e = clean_env({'USERPROFILE': h, 'LOCALAPPDATA': h, 'APPDATA': h})
    text = session(RS, steps, box(setup), e, raw=True, end='')[0]
    on = set()
    for modes, how in re.findall(r'\x1b\[\?([\d;]+)([hl])', text):
        for m in modes.split(';'):
            (on.add if how == 'h' else on.discard)(int(m))
    left = on & {1000, 1002, 1003, 1006, 1047, 1049, 2004}
    good = 'FULL' in text and 'still here' in text and not left
    results.append(good)
    print(('ok    ' if good else 'MISS  ') + name + ('' if good else f'  still on: {sorted(left)}'))
modes_left('killed-full-screen', [(f'"{sys.executable}" killed.py\r', 2), ('echo still here\r', 0.5)], {'killed.py': KILLED})

# pasting, from a clipboard that is not the user's
import clipboard
if clipboard.private():
    clipboard.put('echo one\r\necho two\r\n\techo three\r\n')
    dressed('paste-runs-nothing', [('\x16', 0.5)], ['> echo one  (2 more pasted lines'], unwanted=['\none\n'], end='')
    dressed('paste-lines', ['\x16', '\r', '\r', '\r', 'echo done\r'], ['\none\n', '\ntwo\n', '\nthree\n', '\ndone\n'])
    dressed('paste-dropped', ['\x16', '\r', ('\x03', 0.3), 'echo done\r'], ['\none\n', '\ndone\n'], unwanted=['\ntwo\n'])
    clipboard.put('for %i in (1 2) do @(\r\n  echo x%i\r\n)\r\necho after')
    dressed('paste-block', ['\x16', '\r', ('\r', 0.3), ('\r', 0.3), '\r'], ['\nx1\n', '\nx2\n', '\nafter\n'])
    dressed('paste-block-typed-ahead', ['\x16', '\r' * 4], ['\nx1\n', '\nx2\n', '\nafter\n'])
else:
    print('skip  pasting: no clipboard of our own to be had here')
