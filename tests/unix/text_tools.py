"""grep, sed, awk and diff where no comparison with the GNU tools is possible or wanted: files that must
be left alone, encodings kept, patterns that once crashed or never ended, keys pressed during a run.
Every case states what is expected and was wrong before the fix it belongs to.

    python tests/unix/text_tools.py              every case
    python tests/unix/text_tools.py sed          the cases with "sed" in their name
    RS=path\\to\\cmd-rs.exe python ...             the build to test (default: target/debug)

Everything happens in target/tmp/text-tools, the settings folders of the shell included.
"""
import os, shutil, subprocess, sys, time

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
RS = os.environ.get("RS", os.path.join(REPO, "target", "debug", "cmd-rs.exe"))
ROOT = os.environ.get("SYSTEMROOT", "C:/Windows").replace("/", chr(92))
BOX = os.path.join(REPO, "target", "tmp", "text-tools")
HOME = os.path.join(BOX, "home")
D = os.path.join(BOX, "work")
ENV = {"SystemRoot": ROOT, "PATH": ROOT + "\\System32", "CMDRS_BRIDGE": "2", "TEMP": HOME, "TMP": HOME, "USERPROFILE": HOME,
       "HOME": HOME, "LOCALAPPDATA": HOME, "APPDATA": HOME, "CMDRS_HISTFILE": os.path.join(HOME, "history"), "LC_ALL": "C"}
CRASH = {0xC00000FD: "stack overflow", 0xC0000409: "abort", 0xC0000005: "access violation"}
CASES = []
B = chr(92)


def case(f):
    CASES.append(f)
    return f


def put(name, data):
    os.makedirs(os.path.dirname(os.path.join(D, name)), exist_ok=True)
    with open(os.path.join(D, name), "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode("utf-8"))


def get(name):
    with open(os.path.join(D, name), "rb") as f:
        return f.read()


class Ran:
    def __init__(self, code, out, err):
        self.code, self.raw, self.err = code & 0xFFFFFFFF, out, err.decode("utf-8", "replace").replace("\r\n", "\n")
        self.out = out.decode("utf-8", "replace").replace("\r\n", "\n")

    def __repr__(self):
        return f"exit {CRASH.get(self.code, self.code)}, out {self.out[:300]!r}, err {self.err[:300]!r}"


def sh(line, stdin=b"", timeout=30):
    """One command line on the build under test."""
    try:
        p = subprocess.run(f'"{RS}" /d /c {line}', cwd=D, env=ENV, input=stdin, capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return Ran(999, b"", b"NOT FINISHED after %d seconds" % timeout)
    return Ran(p.returncode, p.stdout, p.stderr)


def want(r, code=None, out=None, err=None):
    """The exit code, the whole output and a piece of the message, each when given."""
    assert code is None or r.code == code, f"exit code {code} expected: {r}"
    assert out is None or r.out == out, f"output {out!r} expected: {r}"
    assert err is None or err in r.err, f"message with {err!r} expected: {r}"


def refused(line, files, code=1, err=None, stdin=b""):
    """The command fails with this code, prints nothing and leaves the files as they were."""
    before = {f: (get(f), os.stat(os.path.join(D, f)).st_mtime_ns) for f in files}
    r = sh(line, stdin)
    want(r, code, "", err)
    assert r.err.strip(), f"a message expected: {r}"
    for f, (data, stamp) in before.items():
        assert get(f) == data, f"{f} was changed by a command that failed: {get(f)[:80]!r}"
        assert os.stat(os.path.join(D, f)).st_mtime_ns == stamp, f"{f} was written again by a command that failed"


# ---------------------------------------------------------------- sed

@case
def sed_ctrl_c_leaves_files():
    sys.path.insert(0, os.path.join(REPO, "tests", "console"))
    import conpty
    put("f1", "x one\nx two\n")
    put("f2", "x three\n")
    # the script never ends: only Ctrl+C stops it, with the first file half done and the second waiting
    _, code, _, _ = conpty.session(f'"{RS}" /d /c sed -i ":a;s/x/x/;ta" f1 f2', [("\x03", 1.0)], D, ENV, raw=True, end=None)
    assert get("f1") == b"x one\nx two\n", f"f1 after Ctrl+C: {get('f1')!r}"
    assert get("f2") == b"x three\n", f"f2 after Ctrl+C: {get('f2')!r}"
    assert sorted(os.listdir(D)) == ["f1", "f2"], f"left behind: {os.listdir(D)}"
    assert code != 0, "the run ended with 0 after Ctrl+C"


@case
def sed_script_checked_before_files():
    put("f", "abc\nhome\n")
    refused("sed -i s/a/b/d f", ["f"], err="unknown option to `s'")
    refused("sed -i s/home/dir/config/ f", ["f"], err="unknown option to `s'")
    refused("sed -i -e p -e dx f", ["f"], err="extra characters after command")
    refused("sed -i -e p -e k f", ["f"], err="unknown command")
    refused('sed -i "{p" f', ["f"], err="unmatched `{'")
    refused('sed -i "p;}" f', ["f"], err="unexpected `}'")
    refused('sed -i "1,2:a" f', ["f"], err=": doesn't want any addresses")
    refused('sed -i "s/a/b/e" f', ["f"])
    refused('sed -i "s/a/b/w" f', ["f"], err="missing filename")
    want(sh("sed s/home/dir/config/", b"home\n"), 1, "")


@case
def sed_unchanged_file_not_rewritten():
    put("f", "abc\r\ndef")
    old = 1_500_000_000_000_000_000
    os.utime(os.path.join(D, "f"), ns=(old, old))
    want(sh("sed -i s/zzz/y/ f"), 0, "")
    assert get("f") == b"abc\r\ndef"
    assert os.stat(os.path.join(D, "f")).st_mtime_ns == old, "a file with no change was written again"
    want(sh("sed -i s/abc/y/ f"), 0, "")
    assert get("f") == b"y\r\ndef"


@case
def sed_in_place_keeps_encoding():
    put("bom", b"\xef\xbb\xbfone\r\ntwo\r\n")
    want(sh("sed -i s/two/2/ bom"), 0, "")
    assert get("bom") == b"\xef\xbb\xbfone\r\n2\r\n", get("bom")
    put("wide", "one\r\ntw\u00f6\r\nthree".encode("utf-16"))
    want(sh("sed -i s/three/3/ wide"), 0, "")
    assert get("wide") == "one\r\ntw\u00f6\r\n3".encode("utf-16"), get("wide")
    # bytes that are not UTF-8 come through as they are, also with the console set to UTF-8
    put("latin", b"caf\xe9 \xff\xfe\nabc\nna\xefve abc\n")
    want(sh("chcp 65001 >nul & sed -i s/abc/x/ latin"), 0, "")
    assert get("latin") == b"caf\xe9 \xff\xfe\nx\nna\xefve x\n", get("latin")
    # each line keeps the ending it had
    put("mixed", b"a\r\na\na")
    want(sh("sed -i s/a/b/ mixed"), 0, "")
    assert get("mixed") == b"b\r\nb\nb", get("mixed")


@case
def sed_quit_code_stops_in_place():
    put("f", "1\n2\n3\n")
    put("g", "4\n5\n")
    want(sh("sed -i 2q5 f g"), 5, "")
    assert get("g") == b"4\n5\n", f"g was touched after q: {get('g')!r}"
    assert get("f") == b"1\n2\n", get("f")  # GNU sed cuts the file here too
    want(sh("sed 2Q7", b"1\n2\n3\n"), 7, "1\n")


@case
def sed_gnu_extensions():
    want(sh(r'sed -E "s/(\w+) (\w+)/\U\1\E \u\2 \LABC\E d/"', b"hello world\n"), 0, "HELLO World abc d\n")
    want(sh('sed "0,/a/s//X/"', b"a\na\n"), 0, "X\na\n")
    want(sh(r'sed -z "s/\n/,/g"', b"a\nb\n"), 0, "a,b,")
    put("one", "1\n2\n")
    put("two", "3\n")
    want(sh('sed -n "$p" one two'), 0, "3\n")
    want(sh('sed -s -n "$p;1F" one two'), 0, "one\n2\n3\ntwo\n")  # -s: each file has its own line 1 and last line
    want(sh('sed "s/b$/X/Mg;s/A/y/I"', b"ab\n"), 0, "yX\n")
    want(sh(r'sed "N;s/^b/X/M"', b"a\nb\n"), 0, "a\nX\n")
    want(sh(r'sed "s/\<o/0/g;s/\Bo\b/9/"', b"foo oboe\n"), 0, "fo9 0boe\n")
    want(sh(r'sed "s/\w\+\s\S/[&]/;s/\W$/!/"', b"ab cd.\n"), 0, "[ab c]d!\n")
    want(sh(r'sed "s/[\]/X/"', b"a" + B.encode() + b"b\n"), 0, "aXb\n")
    want(sh(r'sed "s/\x41\tb/[\x42\n\t]/"', b"A\tb\n"), 0, "[B\n\t]\n")
    want(sh('sed "/b/s//X/;/c/!s//Y/"', b"abc\nab\n"), 0, "aXc\naX\n")  # the empty regex is the last one tried on this line: /c/ on the second
    want(sh('sed -n "/a/w kept" one two'), 0, "")
    put("three", "a1\nb\na2\n")
    want(sh('sed -n "/a/w kept" three'), 0, "")
    assert get("kept") == b"a1\na2\n", get("kept")
    want(sh('sed "1r two" one'), 0, "1\n3\n2\n")


@case
def sed_options():
    put("f", "a\n")
    want(sh("sed --expression=s/a/b/ --quiet --expression=p f"), 0, "b\n")
    want(sh('sed -n -r "s/(a)|b/[\\1]/p" f'), 0, "[a]\n")
    want(sh('sed -n --regexp-extended "s/(a)/[\\1]/p" f'), 0, "[a]\n")
    refused("sed --frobnicate s/a/b/ f", ["f"], err="--frobnicate")
    refused("sed -y s/a/b/ f", ["f"])
    want(sh("sed --in-place=.bak s/a/b/ f"), 0, "")
    assert (get("f"), get("f.bak")) == (b"b\n", b"a\n")
    want(sh('sed -i"old_*" s/b/c/ f'), 0, "")
    assert (get("f"), get("old_f")) == (b"c\n", b"b\n")
    os.mkdir(os.path.join(D, "keep"))
    want(sh('sed -i"keep/*.was" s/c/d/ f'), 0, "")
    assert (get("f"), get("keep/f.was")) == (b"d\n", b"c\n")


# ---------------------------------------------------------------- grep

@case
def grep_perl():
    want(sh('grep -oP "a.*?b"', b"aXbYb\n"), 0, "aXb\n")
    want(sh('grep -oP "a.+?"', b"aXbYb\n"), 0, "aX\n")
    want(sh('grep -oP "foo(?=bar)"', b"foobaz foobar\n"), 0, "foo\n")
    want(sh('grep -oP "foo(?!bar)..."', b"foobar foobaz\n"), 0, "foobaz\n")
    want(sh('grep -oP "(?<=x)y+"', b"y xyy\n"), 0, "yy\n")
    want(sh('grep -oP "(?<!x)y"', b"xy zy\n"), 0, "y\n")
    want(sh(r'grep -oP "key=\K\w+"', b"key=value\n"), 0, "value\n")
    want(sh('grep -P "(?i)ABC"', b"xabcx\nab\n"), 0, "xabcx\n")
    want(sh(r'grep -oP "(?:ab)+\x41\d+"', b"ababA12 abA\n"), 0, "ababA12\n")
    want(sh(r'grep -oP "(a)(?<n>b)\k<n>\1"', b"abba\n"), 0, "abba\n")
    # what the engine cannot do is refused, never read as plain text
    want(sh(r'grep -P "\p{Lu}"', b"p{Lu}\n"), 2, "")
    want(sh('grep -P "(?R)"', b"(?R)\n"), 2, "")
    want(sh('grep -P "a(?=b"', b"a(?=b\n"), 2, "")


@case
def grep_basic_rules():
    want(sh('grep "US$5"', b"US$5\nUS\n"), 0, "US$5\n")
    want(sh('grep "^* item"', b"* item\n item\n"), 0, "* item\n")
    want(sh(r'grep -o "ab\+"', b"abbb a\n"), 0, "abbb\n")
    want(sh(r'grep -o "ab\?c"', b"ac abc abbc\n"), 0, "ac\nabc\n")
    want(sh(r'grep -o "cat\|dog"', b"dog cat\n"), 0, "dog\ncat\n")
    want(sh(r'grep -o "a\{2,3\}"', b"a aa aaaa\n"), 0, "aa\naaa\n")
    want(sh(r'grep "^\(.\)\(.\)\2\1$"', b"abba\nabab\n"), 0, "abba\n")
    want(sh('grep "a+b"', b"aab\na+b\n"), 0, "a+b\n")
    want(sh(r'grep -E "a{1"', b"a{1\n"), 0, "a{1\n")


@case
def grep_options():
    put("f", "a\nb\na\na\n")
    put("g", "b\n")
    want(sh("grep -nc a f"), 0, "3\n")
    want(sh("grep -m 0 a f"), 1, "")
    want(sh("grep -m 2 -c a f"), 0, "2\n")
    r = sh("grep -lZ a f g")
    assert (r.code, r.raw) == (0, b"f\0"), r
    r = sh("grep --null -c a f g")
    assert (r.code, r.raw.replace(b"\r\n", b"\n")) == (0, b"f\x003\ng\x000\n"), r
    want(sh("grep -L a f g"), 0, "g\n")
    want(sh("grep -L a g"), 1, "g\n")  # as GNU grep 3.0: the code says whether a line was selected
    refused("grep --frobnicate a f", [], 2, "--frobnicate")
    refused("grep -j a f", [], 2)
    # what matched is printed, and the file that was not there still counts
    want(sh("grep -H a g missing f"), 2, "f:a\nf:a\nf:a\n", "missing")
    want(sh("grep -s a missing"), 2, "")
    want(sh("grep -q a f missing"), 0, "")


@case
def grep_include_exclude():
    put("top.txt", "hit\n")
    put("top.log", "hit\n")
    put("sub/in.txt", "hit\n")
    put("sub/in.log", "hit\n")
    put("skip/in.txt", "hit\n")
    put("sub/skip/deep.txt", "hit\n")
    paths = lambda r: sorted(r.out.replace(B, "/").split())
    assert paths(sh('grep -rl --include="*.txt" hit .')) == ["./skip/in.txt", "./sub/in.txt", "./sub/skip/deep.txt", "./top.txt"]
    assert paths(sh('grep -rl --exclude="*.txt" hit .')) == ["./sub/in.log", "./top.log"]
    assert paths(sh("grep -rl --exclude-dir=skip hit .")) == ["./sub/in.log", "./sub/in.txt", "./top.log", "./top.txt"]
    assert paths(sh('grep -rl --include="*.txt" --exclude="in*" hit sub top.txt top.log')) == ["sub/skip/deep.txt", "top.txt"]
    # a name given on the line is searched whatever --include says, as GNU grep does
    assert paths(sh('grep -l --exclude="*.log" hit top.log top.txt')) == ["top.txt"]


@case
def grep_skips_its_own_output():
    put("a.txt", "x line\n" * 2000)
    # before the fix this never ended and filled the disk: watch the size and stop it at 20 MB or 20 seconds
    out = os.path.join(D, "out")
    p = subprocess.Popen(f'"{RS}" /d /c "grep -r x . >out"', cwd=D, env=ENV, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    start = time.time()
    while p.poll() is None:
        size = os.path.getsize(out) if os.path.exists(out) else 0
        if size > 20_000_000 or time.time() - start > 20:
            p.kill()
            p.wait()
            os.remove(out)
            raise AssertionError(f"grep was still reading its own output after {time.time() - start:.1f} s, {size} bytes written")
        time.sleep(0.05)
    err = p.stderr.read().decode("utf-8", "replace")
    assert "out" in err and "is also the output" in err, f"message: {err!r}"
    assert get("out").count(b"\n") == 2000, f"{get('out').count(10)} lines"
    assert p.returncode == 2, f"exit {p.returncode}"


# ---------------------------------------------------------------- the regex engine

@case
def regex_long_lines_do_not_overflow():
    put("ab", "ab" * 100_000 + "\n")
    want(sh('sed -E "s/^(ab)*$/X/" ab'), 0, "X\n")
    want(sh(r'sed "s/^\(ab\)*$/X/" ab'), 0, "X\n")
    put("words", "word " * 20_000 + "\n")
    r = sh(r'grep -oE "(\w+ )+" words')
    assert (r.code, len(r.out)) == (0, 100_001), f"exit {CRASH.get(r.code, r.code)}, {len(r.out)} characters"
    want(sh(r'grep -cP "^(\w+ )+$" words'), 0, "1\n")
    want(sh('awk "/^(ab)*$/ { n++ } END { print n }" ab'), 0, "1\n")
    # nesting has a limit, and beyond it there is a message
    put("deep", "(" * 100_000 + "a" + ")" * 100_000 + "\n")
    for kind in ("-E", "-P"):
        want(sh(f"grep {kind} -f deep ab"), 2, "", "too big")


@case
def regex_time_stays_linear():
    start = time.time()
    put("a30", "a" * 30 + "\n")
    put("a5k", "a" * 5000 + "\n")
    put("x5k", "x" * 5000 + "\n")
    want(sh('sed -E "s/^(a?){30}a{30}$/[\\1]/" a30', timeout=10), 0, "[]\n")
    want(sh('grep -cE "^(a?){30}a{30}$" a30', timeout=10), 0, "1\n")
    want(sh('grep -cE "(a|aa)+$" a5k', timeout=10), 0, "1\n")
    want(sh('grep -cE "((a*)*)*b" a5k', timeout=10), 1, "0\n")
    want(sh('grep -cE "(x+x+)+y" x5k', timeout=10), 1, "0\n")
    want(sh('grep -cE "(.*)(.*)(.*)(.*)(.*)y" x5k', timeout=10), 1, "0\n")
    want(sh('sed -E "s/(a*)*b/X/" a5k', timeout=10), 0, "a" * 5000 + "\n")
    want(sh('grep -cP "(a+)+b" a5k', timeout=10), 1, "0\n")
    assert time.time() - start < 15, f"{time.time() - start:.1f} seconds for patterns that take none"


@case
def regex_back_references_end():
    put("a30", "a" * 30 + "\n")
    put("odd", "a" * 4999 + "\n")
    want(sh(r'grep -E "(a+)+\1b" a30', timeout=20), 1, "")
    want(sh(r'sed "s/\(a*\)*\1b/X/" a30', timeout=20), 0, "a" * 30 + "\n")
    # where the work cannot be done in reasonable time the answer is an error, not a wait without end
    want(sh(r'grep -E "^(a+)(a+)(a+)\3\2\1$" odd', timeout=20), 2, "", "takes too long")


# ---------------------------------------------------------------- awk

@case
def awk_in_place_refused():
    put("f", "a b\n")
    refused('awk -i inplace "{ print $2 }" f', ["f"], 2, "inplace")
    refused('awk --include=inplace "{ print $2 }" f', ["f"], 2, "inplace")
    refused('awk --frobnicate "{ print $2 }" f', ["f"], 1, "frobnicate")
    refused('awk -Z "{ print $2 }" f', ["f"], 1)


@case
def awk_limits_are_errors():
    put("f", "a b\n")
    put("brackets.awk", "BEGIN { print " + "(" * 100_000 + "1" + ")" * 100_000 + " }\n")
    want(sh("awk -f brackets.awk"), 1, "", "nested too deeply")  # in the program text: 1, as other syntax errors
    put("blocks.awk", "BEGIN " + "{" * 100_000 + "}" * 100_000 + "\n")
    want(sh("awk -f blocks.awk"), 1, "", "nested too deeply")
    put("unary.awk", "BEGIN { print " + "!" * 100_000 + "1 }\n")
    want(sh("awk -f unary.awk"), 1, "", "nested too deeply")
    put("calls.awk", "function f(n) { return n ? f(n - 1) + 1 : 0 }\nBEGIN { print f(20); print f(1000000) }\n")
    want(sh("awk -f calls.awk"), 2, "20\n", "calls itself too deeply")
    # a sum of 100,000 terms is a tree that deep as well; one of 100 is not
    put("sum.awk", "BEGIN { print " + "1+" * 100_000 + "1 }\n")
    want(sh("awk -f sum.awk"), 2, "", "nested too deeply")
    put("sum.awk", "BEGIN { print " + "1+" * 100 + "1 }\n")
    want(sh("awk -f sum.awk"), 0, "101\n")
    put("wide.awk", 'BEGIN { printf "%.70000f|%5000d|\\n", 1, 2; printf "%*d", 3000000000, 1 }\n')
    r = sh("awk -f wide.awk")
    assert r.code == 2 and len(r.out) == 70003 + 5001 + 1 and r.err.strip(), f"exit {CRASH.get(r.code, r.code)}, {len(r.out)} characters, {r.err[:200]!r}"
    put("fields.awk", "{ NF = 1e12; print }\n")
    want(sh("awk -f fields.awk f"), 2, "")


# ---------------------------------------------------------------- diff

@case
def diff_bytes_decide():
    put("plain", "one\ntwo\n")
    put("bom", b"\xef\xbb\xbfone\ntwo\n")
    put("wide", "one\ntwo\n".encode("utf-16"))
    put("wide2", "one\n2\n".encode("utf-16"))
    r = sh("diff plain bom")
    assert r.code == 1 and r.out.startswith("1c1\n< one\n---\n> \ufeffone\n"), r
    want(sh("diff -q plain bom"), 1, "Files plain and bom differ\n")
    want(sh("diff plain wide"), 1, "Binary files plain and wide differ\n")
    want(sh("diff -s wide wide"), 0, "Files wide and wide are identical\n")
    want(sh("diff wide wide2"), 1, "2c2\n< two\n---\n> 2\n")
    put("bin1", b"a\0b\n")
    put("bin2", b"a\0c\n")
    want(sh("diff bin1 bin2"), 1, "Binary files bin1 and bin2 differ\n")
    want(sh("diff -q bin1 bin2"), 1, "Files bin1 and bin2 differ\n")
    want(sh("diff -a bin1 bin2"), 1, "1c1\n< a\0b\n---\n> a\0c\n")


@case
def diff_folders():
    put("A/same", "s\n")
    put("A/gone", "g1\ng2\n")
    put("A/sub/deep", "d\n")
    put("A/skip.log", "old\n")
    put("B/same", "s\n")
    put("B/new", "n\n")
    put("B/skip.log", "new\n")
    put("B/more/in", "i\n")
    lines = lambda r: r.out.replace(B, "/").split("\n")
    r = sh("diff -r -x *.log A B")
    assert r.code == 1 and lines(r) == ["Only in A: gone", "Only in B: more", "Only in B: new", "Only in A: sub", ""], r
    r = sh("diff -ruN --exclude=*.log A B")
    text = "\n".join(l for l in lines(r) if not l.startswith(("--- ", "+++ ")))
    assert r.code == 1 and text == ("diff -ruN '--exclude=*.log' A/gone B/gone\n@@ -1,2 +0,0 @@\n-g1\n-g2\n"
                                    "diff -ruN '--exclude=*.log' A/more/in B/more/in\n@@ -0,0 +1 @@\n+i\n"
                                    "diff -ruN '--exclude=*.log' A/new B/new\n@@ -0,0 +1 @@\n+n\n"
                                    "diff -ruN '--exclude=*.log' A/sub/deep B/sub/deep\n@@ -1 +0,0 @@\n-d\n"), r
    r = sh("diff -N A/gone B/gone")
    assert r.code == 1 and r.out == "1,2d0\n< g1\n< g2\n", r
    want(sh("diff A/gone B/gone"), 2, "", "gone: No such file")
    want(sh("diff -rq A/same B"), 0, "")


@case
def diff_options():
    put("a", "".join(f"{i}\n" for i in range(1, 21)))
    put("b", "".join(f"{i}\n" for i in range(1, 21)).replace("10\n", "ten\n"))
    whole = "@@ -1,20 +1,20 @@\n" + "".join(f" {i}\n" for i in range(1, 10)) + "-10\n+ten\n" + "".join(f" {i}\n" for i in range(11, 21))
    for n in ("4000000000", "18446744073709551615", "99999999999999999999999"):
        r = sh(f"diff -U {n} --label x --label y a b")
        assert r.code == 1 and r.out == "--- x\n+++ y\n" + whole, f"-U {n}: {r}"
    want(sh("diff -U 0 -L x -L y a b"), 1, "--- x\n+++ y\n@@ -10 +10 @@\n-10\n+ten\n")
    want(sh("diff -u1 -L x -L y a b"), 1, "--- x\n+++ y\n@@ -9,3 +9,3 @@\n 9\n-10\n+ten\n 11\n")
    want(sh("diff -C 1 -L x -L y a b"), 1, "*** x\n--- y\n***************\n*** 9,11 ****\n  9\n! 10\n  11\n--- 9,11 ----\n  9\n! ten\n  11\n")
    want(sh("diff -U x a b"), 2, "", "invalid context length")
    for bad in ("--frobnicate", "-y", "-e", "-I x", "-u -c", "-L 1 -L 2 -L 3 -u"):
        r = sh(f"diff {bad} a b")
        assert r.code == 2 and r.out == "" and r.err.strip(), f"diff {bad}: {r}"
    want(sh("diff a"), 2, "", "missing operand")


def main():
    only = sys.argv[1] if len(sys.argv) > 1 else ""
    bad = total = 0
    for f in CASES:
        if only not in f.__name__:
            continue
        shutil.rmtree(BOX, ignore_errors=True)
        os.makedirs(D)
        os.makedirs(HOME)
        total += 1
        try:
            f()
        except AssertionError as e:
            bad += 1
            print(f"=== {f.__name__}\n    {e}\n")
    shutil.rmtree(BOX, ignore_errors=True)
    print(f"{total - bad} of {total} text tool cases pass")
    return 1 if bad else 0


sys.exit(main())
