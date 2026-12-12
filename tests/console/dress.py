# The dressed window: the welcome, the coloured prompt, and the line editor that reads its own keys.
# None of it exists under /D, so these cases start the shell without it, each with a home folder of its own.
#     python tests/console/runner.py tests/console/dress.py
import tempfile

UP, DOWN, RIGHT, LEFT, DEL, HOME, END = '\x1b[A', '\x1b[B', '\x1b[C', '\x1b[D', '\x1b[3~', '\x1b[H', '\x1b[F'
USER, HOST = os.environ.get('USERNAME', ''), os.environ.get('COMPUTERNAME', '')
F = {'alpha.txt': 'first\n', 'beta.txt': 'second\n'}

def home(files=None):
    h = tempfile.mkdtemp(prefix='cmdrs-home-')
    for name, body in (files or {}).items():
        open(os.path.join(h, name), 'w').write(body)
    return h

def dressed(name, steps, wanted, unwanted=(), files=None, env=None, setup=None, end='exit\r', h=None):
    e = {'USERPROFILE': h or home(files)}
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
dressed('resize-first-key', [(None, 90), 'echo aligned\r'], ['SB> echo aligned'])
dressed('prompt', ['echo hi\r'], [f'{USER}@{HOST}:SB> echo hi'])
dressed('prompt-home', ['cd ~\r', 'echo hi\r'], [f'{USER}@{HOST}:~> echo hi'])
dressed('prompt-branch', ['echo hi\r'], ['SB (feature-x)> echo hi'], setup={'.git/HEAD': 'ref: refs/heads/feature-x\n'})
dressed('prompt-branch-from-below', ['cd sub\r', 'echo hi\r'], ['sub (main)> echo hi'], setup={'.git/HEAD': 'ref: refs/heads/main\n', 'sub/x.txt': 'x\n'})
dressed('prompt-ps1', ['echo hi\r'], [f'[{USER} console-sb]$ echo hi'], env={'PS1': '[\\u \\W]\\$ '})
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
dressed('edit-wraps', ['set V=' + 'x' * 150 + '\r', 'echo %V:~145,5%end\r'], ['\nxxxxxend\n'])
dressed('edit-wraps-and-edits', ['cho ' + 'y' * 150 + 'end', HOME, 'e', END, '\x7f\x7f\x7f', 'fin\r'], ['yyyyfin\n'])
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
    e = {'USERPROFILE': home()}
    e.update(env or {})
    text = session(RS, steps, d, clean_env(e), raw=True)[0]
    missing = [x for x in wanted if x not in text]
    results.append(not missing)
    print(('ok    ' if not missing else 'MISS  ') + name)
    if not missing:
        return
    print('    missing: ' + repr(missing)); print('    ' + repr(text[-1500:]))

raw_case('colour-command-known', ['echo hi\r'], ['\x1b[32'])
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
