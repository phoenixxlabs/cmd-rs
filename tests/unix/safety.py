"""What the Unix commands must never do to files: each case is a folder, a command, and what has to be in the
folder afterwards. Names with every character Windows allows go through find and xargs, answers are given to
questions, things are in the way, in use or missing.

    python tests/unix/safety.py                        target/debug/cmd-rs.exe
    python tests/unix/safety.py path\\to\\cmd-rs.exe     another build
    python tests/unix/safety.py path\\to\\cmd-rs.exe mv  only the cases that contain "mv"

Everything happens in target/tmp, with a home folder of its own.
"""
import http.server, io, msvcrt, os, re, shutil, stat, subprocess, sys, threading, time, zipfile

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
RS = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO, "target", "debug", "cmd-rs.exe"))
ONLY = sys.argv[2] if len(sys.argv) > 2 else ""
ROOT = os.environ.get("SYSTEMROOT", "C:\\Windows")
TOP = os.path.join(REPO, "target", "tmp", "safety")
BOX = os.path.join(TOP, "box")
HOME = os.path.join(TOP, "home")
FOLDER, JUNCTION = "folder", "junction"

drop = {"NO_COLOR", "PROMPT", "CMDRS_BRIDGE", "LANG", "LC_ALL", "NODEFAULTCURRENTDIRECTORYINEXEPATH"}
env = {k: v for k, v in os.environ.items() if k.upper() not in drop}
env.update({k: HOME for k in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP")})
env.update(PATH=f"{ROOT}\\system32;{ROOT}", CMDRS_HISTFILE=os.path.join(HOME, "hist"))


def far(p):
    """A path that Windows takes to the letter, dots and blanks at the end too."""
    return "\\\\?\\" + os.path.abspath(p) if not p.startswith("\\\\?\\") else p


def wipe(d):
    d = far(d)
    if not os.path.lexists(d):
        return
    for name in os.listdir(d):
        p = d + "\\" + name
        mode = os.lstat(p)
        if mode.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            os.rmdir(p) if mode.st_file_attributes & stat.FILE_ATTRIBUTE_DIRECTORY else os.unlink(p)
        elif stat.S_ISDIR(mode.st_mode):
            wipe(p)
        else:
            os.chmod(p, stat.S_IWRITE)
            os.unlink(p)
    os.rmdir(d)


def put(files):
    for name, what in files.items():
        read_only, name = name.startswith("ro:"), name.removeprefix("ro:")
        p = far(BOX) + "\\" + name.replace("/", "\\")
        os.makedirs(p.rsplit("\\", 1)[0], exist_ok=True)
        if what is FOLDER:
            os.makedirs(p, exist_ok=True)
        elif isinstance(what, tuple):
            subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/j", p[4:], os.path.join(BOX, what[1])], capture_output=True, check=True)
        else:
            with open(p, "wb") as f:
                f.write(what if isinstance(what, bytes) else what.encode())
            if read_only:
                os.chmod(p, stat.S_IREAD)


def look(d=None, under=""):
    d = d or far(BOX)
    found = {}
    for name in os.listdir(d):
        p = d + "\\" + name
        mode = os.lstat(p)
        if mode.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            target = os.readlink(p).removeprefix("\\\\?\\")
            found[under + name] = (JUNCTION, os.path.relpath(target, BOX) if os.path.isabs(target) else target)
        elif stat.S_ISDIR(mode.st_mode):
            inner = look(p, under + name + "/")
            found.update(inner or {under + name: FOLDER})
        else:
            with open(p, "rb") as f:
                data = f.read()
            found[under + name] = zip_text(data) or data.decode("utf-8", "replace").replace("\r\n", "\n")
    return found


def zip_text(data):
    """An archive as what is in it, so that two can be compared; None when it is none."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            return {i.filename: z.read(i).decode() for i in z.infolist()}
    except Exception:
        return None


bad = total = 0


def stop(p):
    subprocess.run(["taskkill", "/f", "/t", "/pid", str(p.pid)], capture_output=True)


def watch_size(p):
    """A command that reads what it writes would fill the disk: it is stopped at a few megabytes."""
    while p.poll() is None:
        size = 0
        for d, _, names in os.walk(BOX):
            for n in names:
                try:
                    size += os.stat(os.path.join(d, n)).st_size
                except OSError:
                    pass
        if size > 8 << 20:
            stop(p)
            return
        time.sleep(0.02)


def check(command, before, after=None, code=0, out=None, err=None, inp="", hold=None, lock=None, keyboard=True):
    """`after`: the folder afterwards, None when it must not have changed, or a function that says whether
    what is there is right (for names that chance picks). `out` may be a pattern. `code`: None for any but 0.
    `hold`: a file kept open meanwhile, that nobody may delete or move. `lock`: a file, and the place from
    which nobody may read or write it. `keyboard`: there is a console."""
    global bad, total
    if ONLY not in command:
        return
    total += 1
    wipe(BOX)
    os.makedirs(BOX)
    put(before)
    if after is None:
        after = look()
    elif not callable(after):
        after = {k: zip_text(v) if isinstance(v, bytes) else v for k, v in after.items()}
    held = open(os.path.join(BOX, hold or lock[0]), "rb") if hold or lock else None
    if lock:
        held.seek(lock[1])
        msvcrt.locking(held.fileno(), msvcrt.LK_NBLCK, 1 << 20)
    pipe = subprocess.PIPE
    flags = 0 if keyboard else subprocess.DETACHED_PROCESS
    p = subprocess.Popen(f'"{RS}" /BRIDGE /d /c {command}', cwd=BOX, env=env, stdin=pipe, stdout=pipe, stderr=pipe, creationflags=flags)
    threading.Thread(target=watch_size, args=(p,), daemon=True).start()
    try:
        o, e = p.communicate(inp if isinstance(inp, bytes) else inp.encode(), timeout=30)
        c = p.returncode
    except subprocess.TimeoutExpired:
        stop(p)
        p.communicate()
        o, e, c = b"", b"TIMEOUT", -999
    if held:
        if lock:
            held.seek(lock[1])
            msvcrt.locking(held.fileno(), msvcrt.LK_UNLCK, 1 << 20)
        held.close()
    o, e = (x.decode("utf-8", "replace").replace("\r\n", "\n") for x in (o, e))
    now = look()
    wrong = []
    if not after(now) if callable(after) else now != after:
        wrong.append(f"files: {now}\n   want: {'something else' if callable(after) else after}")
    if c == -999 or (c != code if code is not None else c == 0):
        wrong.append(f"exit:  {c}, want {'not 0' if code is None else code}")
    if out is not None and (not out.fullmatch(o) if isinstance(out, re.Pattern) else o != out):
        wrong.append(f"out:   {o!r}\n   want: {out!r}")
    if err is not None and err not in e:
        wrong.append(f"error: {e!r}\n   want: {err!r} in it")
    if wrong:
        bad += 1
        print(f"=== {command}" + "".join("\n   " + w for w in wrong) + (f"\n   said: {e.strip()}" if e.strip() and err is None else ""))


# ---- a name from find or xargs is one argument, to the letter --------------------------------------------

# every one of these is a file name in Windows; beside each there is what a careless reading would hit
NAMES = ["'x'.txt", "a,b.txt", "a;b.txt", "a=b.txt", "a b.txt", " lead.txt", "a&echo HIT.txt", "%OS%.txt", "!OS!.txt", "^a.txt",
         "a^b.txt", "(x).txt", "[ab].txt", "{a,b}.txt", "~", "-x.txt", "#@$+.txt", "n\u00e9\u4e2d.txt", "dot.", "trail "]
VICTIMS = {"x.txt": "v", "a": "v", "b.txt": "v", "a.txt": "v", "dot": "v", "trail": "v", "lead.txt": "v", "Windows_NT.txt": "v"}
for n in NAMES:
    one = {"d/" + n: "this", **{"d/" + k: v for k, v in VICTIMS.items()}}
    left = {k: v for k, v in one.items() if k != "d/" + n}
    sure = {"d/mark": "", **one}
    odd = n in ("dot.", "trail ")
    for tool in ("rm", "del"):
        # cmd's DEL has no way to say the odd ones
        after, code = (None, None) if odd and tool == "del" else (left, 0)
        check(f'find d -size 4c -exec {tool} {{}} ;', one, after, code=code)
        check(f'find d -size 4c -exec {tool} {{}} +', one, after, code=code)
        check(f'find d -size 4c -execdir {tool} {{}} ;', one, after, code=code)
        check(f'find d -size 4c -print0 | xargs -0 {tool}', one, after, code=code)
        check(f'find d -size 4c -print0 | xargs -0 -I@ {tool} @', one, after, code=code)
    check('find d -size 4c -delete', one, left)
    check('find d -size 4c -exec cat {} ;', one, out="this")
    check('find d -size 4c -exec cp {} out ;', one, {**one, "out": "this"})
    if n.isascii():
        check('find d -size 4c -exec echo {} ;', one, out=f"d\\{n}\n")
        check('find d -size 4c -exec echo [{}] ;', one, out=f"[d\\{n}]\n")
        check('find d -size 4c -print0 | xargs -0 echo', one, out=f"d\\{n}\n")
    # a batch file gets it whole: a name that cmd would read another way there is none of its business
    if not odd:
        bat = {**one, "say.bat": "@if exist %1 (echo found) else (echo not)\r\n"}
        check('find d -size 4c -exec say.bat {} ;', bat, out="found\n")
        check('find d -size 4c -print0 | xargs -0 say.bat', bat, out="found\n")
    # and so does a program
    check('find d -size 4c -exec findstr /m this {} ;', one, out=f"d\\{n}\n" if n.isascii() and not odd and "," not in n else None)

# quotes cannot be in a Windows name, but they can be in what xargs reads
check("xargs -d @ echo", {}, out='a "b" c\n', inp='a "b" c')
check("xargs -0 say.bat", {"say.bat": "@echo %1"}, code=126, out="", err="not given", inp='a" & echo HIT & "')
check("xargs -0 del", {"a": "1", "b": "2"}, code=126, inp='a" "b')
check("xargs -0 cmd /c type", {"a": "1"}, code=126, out="", inp="a&echo HIT")
check('xargs -0 -I{} cmd /c "type {}"', {"a": "1", "b": "2", "a b": "3"}, code=126, out="", inp="a b")
check('find . -name "*&*" -exec "echo {}" ;', {"a&echo HIT": "1"}, code=1, out="", err="No such file")
check("xargs -0 call say.bat", {"say.bat": "@echo [%1]"}, code=126, out="", inp="%OS%")

# a name that is a wildcard is a name
check("xargs rm", {"a.txt": "1", "b.txt": "2"}, code=123, inp="*.txt\n")
check("xargs del", {"a.txt": "1", "b.txt": "2"}, code=126, inp="*.txt\n")
check("xargs -I@ rm @", {"a.txt": "1", "b.txt": "2"}, code=123, inp="?.txt\n")
check("xargs echo", {"a.txt": "1"}, out="*.txt ~ a\n", inp="*.txt ~ a\n")
check("xargs rm", {"it's": "1", "a": "2"}, code=1, err="unmatched", inp="a it's\n")
check('xargs -d "\\n" rm', {"it's": "1", "a b": "2", "c": "3"}, {"c": "3"}, inp="it's\r\na b\r\n")

# xargs: how many at a time, and what it returns
check("xargs -n 2 echo", {}, out="1 2\n3 4\n5\n", inp="1 2 3\n4 5\n")
check("xargs -L 1 echo", {}, out="1 2\n3\n4 5\n", inp="1 2\n\n3\n4 \n5\n")
check("xargs -L 2 echo", {}, out="1 2 3\n4\n", inp="1 2\n3\n4\n")
check("xargs -I@ echo [@]", {}, out="[a b]\n[c]\n", inp="  a b\n\nc\n")
check("xargs -E stop echo", {}, out="a b\n", inp="a b\nstop\nc\n")
check("xargs -n 1 -I@ echo [@]", {}, out="[a b]\n", inp="a b\n")
check("xargs -s 19 echo", {}, out="aaaa bbbb\ncccc\n", inp="aaaa bbbb cccc\n")
check("xargs -0 -n1 echo", {}, out="a\n\nb\n", inp="a\0\0b\0")
check("xargs -r echo none", {}, out="", inp="")
check("xargs echo none", {}, out="none\n", inp="")
check("xargs nosuchcommand", {}, code=127, inp="a")
check("xargs -n 1 cmd /c exit", {}, code=123, inp="3 0")
check("xargs -n 1 cmd /c exit", {}, code=124, inp="255 0")
check("xargs -p rm", {"a": "1"}, inp="a", keyboard=False)
check("xargs --nosuch echo", {}, code=1, out="", inp="a")
check("xargs -a list echo", {"list": "x y"}, out="x y\n")
check("printf 'a b' | xargs time echo", {}, out="a b\n")

# ---- asking first ----------------------------------------------------------------------------------------

AB = {"a": "1", "b": "2"}
check("cp -i a b", AB, inp="n\n", err="overwrite")
check("cp -i a b", AB, inp="")
check("cp -i a b", AB, {"a": "1", "b": "1"}, inp="y\n")
check("cp -n a b", AB)
check("cp -fi a b", AB, inp="n\n")
check("mv -i a b", AB, inp="n\n")
check("mv -i a b", AB, inp="")
check("mv -i a b", AB, {"b": "1"}, inp="y\n")
check("mv -if a b", AB, {"b": "1"}, inp="n\n")
check("mv -fi a b", AB, inp="n\n")
check("rm -i a", AB, inp="")
check("rm --interactive=always a", AB, inp="n\n")
check("rm --interactive a", AB, inp="n\n")
check("rm --interactive=never a", AB, {"b": "2"}, inp="n\n")
check("rm --interactive=perhaps a", AB, code=1)
check("rm -fi a", AB, inp="n\n")
check("rm -if a", AB, {"b": "2"}, inp="n\n")
check("rm -I a b", AB, {}, inp="n\n")
check("rm -rI a", AB, inp="n\n")
check("rm --dry-run a", AB, code=1)
D = {"d/a": "1", "d/b": "2", "d/e/c": "3"}
check("rm -ri d", D, inp="y\nn\n")
check("rm -ri d", D, {"d/b": "2", "d/e/c": "3"}, inp="y\ny\nn\nn\n")
check("rm -ri d", D, {}, inp="y\n" * 9)
check("find d -type f -ok rm {} ;", D, {"d/b": "2", "d/e/c": "3"}, inp="y\nn\n")
check("find d -type f -ok rm {} ;", D, inp="")
check("ln -i a b", AB, inp="n\n")

# ---- cp and mv -------------------------------------------------------------------------------------------

TWO = {"x/f": "1", "y/f": "2", "d": FOLDER}
check("mv x/f y/f d", TWO, {"x": FOLDER, "y/f": "2", "d/f": "1"}, code=1, err="just-created")
check("cp x/f y/f d", TWO, {"x/f": "1", "y/f": "2", "d/f": "1"}, code=1, err="just-created")
check("mv a a", AB, code=1, err="same file")
check("mv a ./a", AB, code=1, err="same file")
check("mv a A", {"a": "1"}, {"A": "1"})
check("mv d D", {"d/a": "1"}, {"D/a": "1"})
check("cp a a", AB, code=1, err="same file")
check("mv a newdir/", AB, code=1, err="Not a directory")
check("cp a newdir/", AB, code=1, err="Not a directory")
check("mv a b/", AB, code=1)
check("mv d new/", {"d/a": "1"}, {"new/a": "1"})
check("cp -r d new/", {"d/a": "1"}, {"d/a": "1", "new/a": "1"})
check("mv -t nosuch a", AB, code=1)
check("mv -t d a b", {**AB, "d": FOLDER}, {"d/a": "1", "d/b": "2"})
check("mv -T a d", {"a": "1", "d/x": "2"}, code=1)
check("cp -T a d", {"a": "1", "d/x": "2"}, code=1)
check("cp -rT a d", {"a/y": "1", "d/x": "2"}, {"a/y": "1", "d/x": "2", "d/y": "1"})
check("mv a d", {"a/y": "1", "d/a/x": "2"}, code=1, err="not empty")
check("mv a d", {"a/y": "1", "d/a": FOLDER}, {"d/a/y": "1"})
check("mv a d", {"a/y": "1", "d": "2"}, code=1)
check("mv d d/e", {"d/x": "1"}, code=1)
check("mv d d", {"d/x": "1"}, code=1)
check("mv a b", {"a": "1", "ro:b": "2"}, code=1, err="read-only")
check("mv -f a b", {"a": "1", "ro:b": "2"}, {"b": "1"})
check("cp a b", {"a": "1", "ro:b": "2"}, code=1)
check("cp -f a b", {"a": "1", "ro:b": "2"}, {"a": "1", "b": "1"})
check("mv -b a b", AB, {"b": "1", "b~": "2"})
check("cp -b a b", AB, {"a": "1", "b": "1", "b~": "2"})
check("cp -b -S .old a b", AB, {"a": "1", "b": "1", "b.old": "2"})
check("cp --backup=numbered a b", {**AB, "b.~1~": "0"}, {"a": "1", "b": "1", "b.~1~": "0", "b.~2~": "2"})
check("cp --backup a b", {**AB, "b.~1~": "0"}, {"a": "1", "b": "1", "b.~1~": "0", "b.~2~": "2"})
check("cp -b a~ a", {"a~": "1", "a": "2"}, code=1, err="might destroy")
check("cp --backup=often a b", AB, code=1)
check("touch -d 2020-01-01 a && mv -u a b", AB)
check("touch -d 2020-01-01 a && cp -u a b", AB)
check("touch -d 2020-01-01 b && mv -u a b", AB, {"b": "1"})
check("mv --update=none a b", AB)
check("mv --nosuch a b", AB, code=1)
check("cp -r d d/e", {"d/x": "1"}, code=1)
check("cp -r d e", {"d/j": (JUNCTION, "t"), "t/x": "1"}, {"d/j": (JUNCTION, "t"), "t/x": "1", "e": FOLDER}, code=1)
check("cp -a d e", {"d/j": (JUNCTION, "t"), "t/x": "1"}, {"d/j": (JUNCTION, "t"), "t/x": "1", "e/j": (JUNCTION, "t")})
check("cp -rT d e", {"d/s/x": "new", "e/s": (JUNCTION, "t"), "t/x": "old"}, code=1)
# the one and the same file under two names: `cp` must not empty it
check("ln a b && cp a b", {"a": "1"}, {"a": "1", "b": "1"}, code=1, err="same file")

# in use, and links: nothing is copied away piece by piece
BUSY = {"d/a": "1", "d/b": "2", "d/z/c": "3", "t": FOLDER}
check("mv d t", BUSY, code=1, hold="d/b")
check("mv d e", BUSY, code=1, hold="d/b")
check("mv j k", {"j": (JUNCTION, "t"), "t/a": "1"}, {"k": (JUNCTION, "t"), "t/a": "1"})
check("mv j/ k", {"j": (JUNCTION, "t"), "t/a": "1"}, {"k": (JUNCTION, "t"), "t/a": "1"})

check("rm -r j", {"j": (JUNCTION, "t"), "t/a": "1"}, {"t/a": "1"})
check("rm -rf j/", {"j": (JUNCTION, "t"), "t/a": "1"}, {"t/a": "1"})
check("rm -rf d", {"d/j": (JUNCTION, "t"), "t/a": "1"}, {"t/a": "1"})
check("rm j", {"j": (JUNCTION, "t"), "t/a": "1"}, {"t/a": "1"})

# ---- ln --------------------------------------------------------------------------------------------------

check("ln -f a a", AB, code=1, err="same file")
check("ln -sf a a", AB, code=1, err="same file")
check("ln -f missing a", AB, code=1, err="failed to access")
check("ln a b", AB, code=1, err="exists")
check("ln -f a b", AB, {"a": "1", "b": "1"})
check("ln -f a b", {"a": "1", "b/x": "2"}, {"a": "1", "b/a": "1", "b/x": "2"})
check("ln -fT a b", {"a": "1", "b/x": "2"}, code=1)
check("ln a b d", {**AB, "d": FOLDER}, {**AB, "d/a": "1", "d/b": "2"})
check("ln a b c", AB, code=1)
check("ln -P a b", {"a": "1"}, code=1)

# ---- find ------------------------------------------------------------------------------------------------

check("find . -name d -prune -o -delete", {"d/keep": "1", "x": "2"}, code=1, err="-prune")
check("find . -depth -name d -prune -o -name x -delete", {"d/keep": "1", "x": "2"}, {"d/keep": "1"})
check('find . -name "foo." -delete', {"foo": "1", "foo.": "2"}, {"foo": "1"})
check('find . -name "foo " -exec rm {} ;', {"foo": "1", "foo ": "2"}, {"foo": "1"})
check("find . -name nul -delete", {"nul": "1", "a": "2"}, {"a": "2"})
check("rm *o*", {"foo": "1", "foo.": "2", "x": "3"}, {"x": "3"})
check("rm foo?", {"foo": "1", "foo.": "2"}, {"foo": "1"})
check("rm -r d", {"d/foo.": "2", "d/foo": "1", "d/sub./x": "3", "x": "3"}, {"x": "3"})
check("cp -r d e", {"d/foo.": "2", "d/foo": "1"}, {"d/foo.": "2", "d/foo": "1", "e/foo.": "2", "e/foo": "1"})
check("find . -delete", {"d/a": "1", "b": "2"}, {})
check("find j -delete", {"j": (JUNCTION, "t"), "t/a": "1"}, {"t/a": "1"})
check("find . -name j -prune -o -type f -exec rm {} +", {"j": (JUNCTION, "t"), "t/a": "1"}, {"j": (JUNCTION, "t"), "t": FOLDER})
check("find . -exec ;", {"a": "1"}, code=1)
check("find d -type f -execdir echo {} ;", {"d/e/c": "3"}, out=".\\c\n")
check("find . -name a -exec nosuchcommand {} ;", {"a": "1"}, code=1)
check('find . -type f -printf "%f %s\\n"', {"d/a": "123"}, out="a 3\n")
check('find d -printf "%P|%h|%d|%y\\n"', {"d/a": "1"}, out="|.|0|d\na|d|1|f\n")
check("find . -type f,d -name a", {"a": "1", "d/a": FOLDER}, out=".\\a\n.\\d\\a\n")
check('touch -d 2020-01-01 a && find . -type f -newermt 2021-01-01', AB, out=".\\b\n")
check("find . -type f -perm 444", {"a": "1", "ro:b": "2"}, out=".\\b\n")
check("find . -type f -perm -u+w", {"a": "1", "ro:b": "2"}, out=".\\a\n")
check("find . -nosuch -delete", AB, code=1)

# ---- the filters: an output that is the input, and what cannot be read or written ------------------------

LONG = "a line of text\n" * 10000
for filter in ("cat", "cat -n", "nl", "rev", "cut -c1-", "uniq"):
    check(f"{filter} a >>a", {"a": LONG}, code=1, err="input file is output file")
check("cat b a >>a", {"a": LONG, "b": "b\n"}, {"a": LONG + "b\n", "b": "b\n"}, code=1, err="input file is output file")
check("tr a b <a >>a", {"a": LONG}, code=1)
check("tee -a a <a", {"a": LONG}, code=1)
check("head -n 2 a >>a", {"a": "1\n2\n3\n"}, {"a": "1\n2\n3\n1\n2\n"})
check("tail -n 2 a >>a", {"a": "1\n2\n3\n"}, {"a": "1\n2\n3\n2\n3\n"})
check("sort a >>a", {"a": "2\n1\n"}, {"a": "2\n1\n1\n2\n"})
PART = {"a": LONG, "b": "b\n"}
for filter in ("cat", "cat -n", "head -n 9999", "head -c 140000", "head -n -1", "tail -n 9999", "tail -n +3", "tail -c 100000", "wc", "sort",
               "uniq", "cut -c1", "nl", "tac", "rev", "base64", "xxd", "hexdump", "md5sum", "cmp b", "comm b", "paste b", "tee <"):
    check(f"{filter} a", PART, code=None, lock=("a", 80000), err="locked")
check("sort -o a a", PART, code=2, lock=("a", 80000))
check("md5sum -c l", {"a": LONG, "l": "0" * 32 + "  a\n"}, code=1, lock=("a", 80000), out="a: FAILED open or read\n")
check("sort -o a b a", {"a": "2\n", "b": "1\n"}, {"a": "1\n2\n", "b": "1\n"})
check("sort -o a b nosuch", {"a": "2\n", "b": "1\n"}, code=2)
check("sort -o a b", {"ro:a": "2\n", "b": "1\n"}, code=2)
check("sort -o d b", {"d/x": "", "b": "1\n"}, code=2)
check("uniq b a", {"ro:a": "2\n", "b": "1\n"}, code=1)
check("echo new| tee -a a b", {"a": "a\n", "b": "b\n"}, {"a": "a\n", "b": "b\nnew\n"}, code=1, out="new\n", lock=("a", 0))
check("echo new| tee d b", {"d/x": "", "b": "b\n"}, {"d/x": "", "b": "new\n"}, code=1, out="new\n")
check("xxd a a", {"a": "AB"}, {"a": "00000000: 4142                                     AB\n"})
# sizes that are past all memory end in a message, not in a crash or a full disk
for command in ("printf %99999999999999s a", "xxd -c 99999999999 a", "nl -w 99999999999 a"):
    check(command, {"a": "x\n"}, code=1, out="")
check('printf "%.70000f" 1 | wc -c', {}, out="70002\n")
check("nl -w 70000 a | wc -c", {"a": "x\n"}, out="70003\n")
check("uniq -w 18446744073709551615 -s 1 a", {"a": "xa\nya\n"}, out="xa\n")
check("wc --total=always -l a", {"a": "x\n"}, out="1 a\n1 total\n")
check("wc --total=only -l a a", {"a": "x\n"}, out="2\n")


def followed(command, steps, out):
    """`tail -f` while things happen to the file; it ends with the process it is told to watch."""
    global bad, total
    if ONLY not in command:
        return
    total += 1
    wipe(BOX)
    os.makedirs(BOX)
    put({"log": "1\n2\n"})
    other = subprocess.Popen([f"{ROOT}\\System32\\ping.exe", "-n", "60", "127.0.0.1"], stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    p = subprocess.Popen(f'"{RS}" /BRIDGE /d /c {command} --pid={other.pid}', cwd=BOX, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    for step in steps:
        time.sleep(0.6)
        step()
    time.sleep(0.6)
    other.kill()
    other.wait()
    try:
        o = p.communicate(timeout=10)[0]
    except subprocess.TimeoutExpired:
        stop(p)
        o = p.communicate()[0] + b" and it did not end"
    if o.decode().replace("\r\n", "\n") != out:
        bad += 1
        print(f"=== {command}\n   out:   {o!r}\n   want: {out!r}")


def add(text, name="log", how="ab"):
    with open(os.path.join(BOX, name), how) as f:
        f.write(text.encode())


def begin_anew():
    os.rename(os.path.join(BOX, "log"), os.path.join(BOX, "log.1"))
    add("new\n")


followed("tail -n 1 -f log", [lambda: add("3\n"), lambda: add("4\n")], "2\n3\n4\n")
followed("tail -1f log", [begin_anew, lambda: add("old\n", "log.1")], "2\nold\n")
followed("tail -n 1 -F log", [begin_anew, lambda: add("more\n")], "2\nnew\nmore\n")
followed("tail -n 1 -F other", [lambda: add("x\n", "other")], "x\n")

# ---- names that Windows would take for other ones, in the commands that only look -----------------------

ODD = {"d/nul": "1", "d/end.": "22", "d/end": "4444", "d/100% !done!": "x"}
check("ls -1 d", ODD, out="100% !done!\nend\nend.\nnul\n")
check("ls -1R .", ODD, out=".:\nd\n\n.\\d:\n100% !done!\nend\nend.\nnul\n")
check("du -ab d", ODD, out="1\td\\100% !done!\n4\td\\end\n2\td\\end.\n1\td\\nul\n8\td\n")
check('find d -name "end*" | xargs stat -c %s', ODD, out="4\n2\n")
check("chmod -R a-w d & echo x>>d\\end", ODD, code=1, err="denied")
check('find d -name "end." | xargs chmod a-w & find d -name "end*" | xargs stat -c %a', ODD, out="644\n444\n")
check('find d -name "100*" -exec chmod -v 600 {} ;', ODD, out="mode of 'd\\100% !done!' retained as 0644 (rw-r--r--)\n")
# the file stays with whoever runs the command, whatever the variables say
check('set "USERDOMAIN=" & set "USERNAME=Guest" & chmod 600 f & type f', {"f": "mine"}, out="mine")
check('find d -name "100*" -exec file -b {} ;', ODD, out="ASCII text\n")

# ---- zip and unzip ---------------------------------------------------------------------------------------


def packed(files):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in files.items():
            z.writestr(name, text)
    return data.getvalue()


OLD = packed({"keep.txt": "k", "a.txt": "old"})
SRC = {"a.txt": "new", "d/b.txt": "b", "d/c.log": "c"}
check("zip a a.txt", {**SRC, "a.zip": OLD}, {**SRC, "a.zip": {"keep.txt": "k", "a.txt": "new"}})
check("zip -r new d", SRC, {**SRC, "new.zip": {"d/": "", "d/b.txt": "b", "d/c.log": "c"}})
check("zip a missing a.txt", {**SRC, "a.zip": OLD}, code=12)
check("zip -d a a.txt", {**SRC, "a.zip": OLD}, {**SRC, "a.zip": {"keep.txt": "k"}})
check("zip -d a nosuch", {**SRC, "a.zip": OLD}, code=12)
for option in ("-e", "-P word", "-m"):
    check(f"zip {option} a a.txt", {**SRC, "a.zip": OLD}, code=16)
check("zip a a.txt", {**SRC, "a.zip": "something else"}, code=15)
check('zip -r a . -x "*.log"', SRC, {**SRC, "a.zip": {"a.txt": "new", "d/": "", "d/b.txt": "b"}})
check("zip -rj a d", SRC, {**SRC, "a.zip": {"b.txt": "b", "c.log": "c"}})
check("zip a a.txt", {"a.txt": "new", "ro:a.zip": OLD}, code=15)
IN = {"a.zip": OLD, "a.txt": "mine"}
check("unzip a", IN, {**IN, "keep.txt": "k"}, code=1, err="replace")
check("unzip a", IN, {**IN, "keep.txt": "k"}, inp="n\n")
check("unzip a", IN, {**IN, "keep.txt": "k", "a.txt": "old"}, inp="y\n")
check("unzip -o a", IN, {**IN, "keep.txt": "k", "a.txt": "old"})
check("unzip -n a", IN, {**IN, "keep.txt": "k"})
check("unzip -p a a.txt", IN, out="old")
check("unzip -t a", IN)
check("unzip a keep.txt -d out", IN, {**IN, "out/keep.txt": "k"})
check("unzip a", {"a.zip": OLD[:60] + b"xxxx" + OLD[64:], "a.txt": "mine", "keep.txt": "mine"}, code=2)
check("unzip a", {"a.zip": packed({"../evil.txt": "e", "a.txt": "old"}), "a.txt": "mine"}, code=2)

# ---- processes -------------------------------------------------------------------------------------------


def signalled(command, ends, code=0, inp=""):
    """A process of our own, and whether it is still there after the command."""
    global bad
    if ONLY not in command:
        return
    name = "cmdrs-safety"
    wipe(BOX)
    os.makedirs(BOX)
    program = os.path.join(TOP, name + ".exe")
    if not os.path.exists(program):
        shutil.copy(f"{ROOT}\\System32\\ping.exe", program)
    p = subprocess.Popen([program, "-n", "60", "127.0.0.1"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    before = bad
    check(command.replace("NAME", name).replace("PID", str(p.pid)).replace("PARENT", str(os.getpid())), {}, code=code, inp=inp)
    time.sleep(0.2)
    ended = p.poll() is not None
    p.kill()
    p.wait()
    if ended != ends:
        print(f"=== {command}\n   the process {'has ended' if ended else 'is still there'}")
        bad += bad == before


signalled("kill -0 PID", False)
signalled("kill -STOP PID", False, code=1)
signalled("kill -19 PID", False, code=1)
signalled("kill -s KILL PID", True)
signalled("kill -kill PID", True)
signalled("kill --signal=9 PID", True)
signalled("kill --dry-run PID", False, code=1)
for tool in ("pkill", "killall"):
    signalled(f"{tool} -0 NAME", False)
    signalled(f"{tool} -s 0 NAME", False)
    signalled(f"{tool} -USR1 NAME", False, code=None)
    signalled(f"{tool} -CONT NAME", False, code=None)
    signalled(f"{tool} --dry-run NAME", False, code=None)
    signalled(f"{tool} -SIGKILL NAME", True)
    signalled(f"{tool} NAME", True)
signalled("pkill -P 4 NAME", False, code=1)
signalled("pkill -P PARENT NAME", True)
signalled("pkill -P nobody NAME", False, code=2)
signalled("killall -i NAME", False)
signalled("killall -i NAME", False, inp="n\n")
signalled("killall -i NAME", True, inp="y\n")

# ---- a day no calendar has, a variable for one command, an option nobody knows ---------------------------

for day in ("2024-02-31", "2023-02-29", "2100-02-29", "2024-04-31", "2024-02-30T10:00:00Z", "99999-01-01", "30828-01-01",
            "@99999999999999999", "@-11644473601", "999999999999 days", "9223372036854775807 days ago", "99999999 years"):
    check(f'date -u -d "{day}" +%F', {}, code=1, err="invalid date")
check("date -u -d 2024-02-29 +%F", {}, out="2024-02-29\n")
check('date -u -d "30827-12-31 23:59:59" +%F', {}, out="30827-12-31\n")
check("date -u -d @-11644473600 +%F", {}, out="1601-01-01\n")
check("date -u -d @0 --iso=sec", {}, out="1970-01-01T00:00:00+00:00\n")
check("date -u -d @0 +%F +%T", {}, code=1, err="extra operand")
check("date -u -d @0 -R +%F", {}, code=1, err="multiple output formats")
check("date -u -d @0 -r f", {"f": ""}, code=1, err="mutually exclusive")
check("date -x", {}, code=1, err="invalid option")
check("touch -d 2024-02-31 f", {}, code=1, err="invalid date")
check("touch -t 02310000 f", {}, code=1, err="invalid date")
check("find . -newermt 2024-02-31", {}, code=1, err="2024-02-31")

check("env nosuchcmd", {}, code=127)
check("env .", {}, code=126)
check("env A=1 say.bat", {"say.bat": "@exit /b 7\r\n"}, code=7)
check("env A=1 printenv A", {}, out="1\n")
for refused in ("-x", "-i set", "- set", "-C .. cd", "-0 A=1 cmd /c ver", "-u A=1 set"):
    check(f"env {refused}", {}, code=125)
check("printenv -0 OS", {}, out="Windows_NT\0")
check("printenv -x", {}, code=2)
check("export -n OS", {}, code=2)
check("unset -f OS & printenv OS", {}, out="Windows_NT\n")
check("unset OS=1", {}, code=1)
for refused in ("uname -x", "uname extra", "uptime -x", "uptime extra", "free -x", "free extra", "id -x", "id -n", "id -u -g",
                "nproc -x", "nproc extra", "nproc --ignore=x", "which -x cmd", "top -bn1 -x", "top -bn1 extra", "top -bn0"):
    check(refused, {}, code=1)
check("nproc --ignore=100000", {}, out="1\n")

# ---- the commands that came later ------------------------------------------------------------------------

BIN = {"b.bin": b"\x00\x01abc\x00hello\x00\x7fwxyz and more\n\x00ab\x00",
       "w.bin": "wide text".encode("utf-16-le") + b"\x00\x00\x01" + "hi".encode("utf-16-le") + b"\x07" + "odd".encode("utf-16-le")}
check("strings b.bin", BIN, out="hello\nwxyz and more\n")
check("strings < b.bin", BIN, out="hello\nwxyz and more\n")
check("strings -n 3 b.bin", BIN, out="abc\nhello\nwxyz and more\n")
check("strings -3 -t d b.bin", BIN, out="      2 abc\n      6 hello\n     13 wxyz and more\n")
check("strings -t x -n 5 b.bin", BIN, out="      6 hello\n      d wxyz and more\n")
check("strings -o -n 5 b.bin", BIN, out="      6 hello\n     15 wxyz and more\n")
check("strings -f b.bin", BIN, out="b.bin: hello\nb.bin: wxyz and more\n")
check("strings -w b.bin", BIN, out="hello\nwxyz and more\n\n")
check("strings -s , -n 5 b.bin", BIN, out="hello,wxyz and more,")
check("strings -e l w.bin", BIN, out="wide text\n")
check("strings -e l -n 2 w.bin", BIN, out="wide text\nhi\nodd\n")
# the same bytes read the other way round are text too, from one byte further on
check("strings -e b w.bin", BIN, out="ide text\n")
check("strings nosuch b.bin", BIN, code=1, out="hello\nwxyz and more\n")
for refused in ("-n 0", "-e x", "-t q", "-q"):
    check(f"strings {refused} b.bin", BIN, code=1, out="")
check("strings b.bin >> b.bin", BIN, code=1, err="input file is output file")
check("fold -w 2 f >> f", {"f": "abcd\n"}, code=1, err="input file is output file")
check("od -c f", {"f": "abcd\n"}, lock=("f", 0), code=1)

check("mktemp tXXXXXX", {}, lambda now: list(now.values()) == [""], out=re.compile(r"t\w{6}\n"))
check("mktemp -d dXXXXXX", {}, lambda now: list(now.values()) == [FOLDER], out=re.compile(r"d\w{6}\n"))
check("mktemp -p sub", {"sub/keep": "x"}, lambda now: len(now) == 2 and now["sub/keep"] == "x", out=re.compile(r"sub\\tmp\.\w{10}\n"))
check("mktemp --suffix=.txt aXXX", {}, lambda now: len(now) == 1, out=re.compile(r"a\w{3}\.txt\n"))
check("mktemp -u tXXXXXX", {"keep": "x"}, out=re.compile(r"t\w{6}\n"))
for refused in ("tXX", "nodir/tXXXXXX", "-d nodir/tXXXXXX", "a b", "--suffix=a/b tXXX", "--suffix=.x tXXXy", "-z"):
    check(f"mktemp {refused}", {"keep": "x"}, code=1)
check("mktemp -q nodir/tXXXXXX", {}, code=1, err="")

check("split -l 1 xaa", {"xaa": "1\n2\n"}, code=1, err="would overwrite input")
check("split -l 1 f f", {"faa": "old", "f": "1\n2\n"}, {"f": "1\n2\n", "faa": "1\n", "fab": "2\n"})
check("split -b 1 -a 1 -d f", {"f": "0123456789ab"}, lambda now: len(now) == 11 and now["f"] == "0123456789ab", code=1, err="suffixes exhausted")
check("split -n 3 f p", {"f": "abcdefgh"}, {"f": "abcdefgh", "paa": "ab", "pab": "cd", "pac": "efgh"})
check("split -l 2 f", {"f": "1\n2\n3\n"}, lock=("f", 0), code=1)
check("shuf -r -o f -e a", {"f": "old"}, code=1, err="never ends")
check("shuf -o f f", {"f": "1\n2\n3\n"}, lambda now: sorted(now["f"].split()) == ["1", "2", "3"] and len(now) == 1)
check("shuf -n 1 -e a -o f", {"f": "old"}, {"f": "a\n"})
check("truncate -s 2 d/end.", ODD, {**ODD, "d/end.": "22", "d/end": "4444"})
check("truncate -s 0 d/end.", ODD, {**ODD, "d/end.": ""})
check("truncate -s 2 d/end", ODD, {**ODD, "d/end": "44"})
check("truncate -c -s 5 nosuch", {"keep": "x"})
check("truncate -s 5 d", ODD, code=1)
check("truncate -s 1 f", {"f=": "abc"}, {"f=": "abc", "f": "\0"})
check('test -f d/end. && echo yes', ODD, out="yes\n")
check('test -s "d/100% !done!" && echo yes', ODD, out="yes\n")
check("test -d d/nul || echo no", ODD, out="no\n")
check("[ -e d/nosuch. ] || echo no", ODD, out="no\n")
check("[ -e d/end. || echo no", ODD, out="no\n", err="missing ']'")
check("test a = --help || echo no", {}, out="no\n")
# a program or a batch file of that name is what runs, as before
check("test -f nosuch", {"test.bat": "@echo mine %1\r\n"}, out="mine -f\n")
check("expr 1 + 1", {"expr.cmd": "@echo mine %1\r\n"}, out="mine 1\n")
check('expr --help : ".*"', {}, out="6\n")
check("expr 2 * 3", {"a": "", "b": ""}, out="6\n")

# a number without end, and brackets without end
check("split -n 99999999999999999999 f", {"f": "abc"}, code=1, err="the most is")
check("split -n l/18446744073709551615 f", {"f": "abc"}, code=1, err="the most is")
check("fold -99999999999999999999 f", {"f": "abc def\n"}, out="abc def\n")
check("find . " + "! " * 3000 + "-name f", {"f": "", "g": ""}, out=".\\f\n")
check("find . " + "! " * 3001 + "-name . ! -name f", {"f": "", "g": ""}, out=".\\g\n")
check("find . " + "-name f " * 600, {"f": "", "g": ""}, out=".\\f\n")
check("find . " + "-name x -o " * 500 + "-name f", {"f": "", "g": ""}, out=".\\f\n")
check("find . " + '"(" ' * 50 + "-name f" + ' ")"' * 50, {"f": "", "g": ""}, out=".\\f\n")
check("find . " + '"(" ' * 51 + "-name f" + ' ")"' * 51, {"f": "", "g": ""}, code=1, out="", err="brackets inside one another")
check("expr " + '"(" ' * 900 + "1" + ' ")"' * 900, {}, code=2, out="", err="inside one another")
check("expr " + "length " * 1100 + "abc", {}, code=2, out="", err="inside one another")
check("test " + '"(" ' * 900 + "a" + ' ")"' * 900, {}, code=2, err="brackets inside one another")
check("test " + "! " * 3001 + "a || echo no", {}, out="no\n")

# ---- wget, from a server in this program -----------------------------------------------------------------


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        found = self.path.startswith("/f")
        self.send_response(200 if found else 404)
        self.end_headers()
        self.wfile.write(b"new" if found else b"no such page")

    def log_message(self, *_):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
threading.Thread(target=server.serve_forever, daemon=True).start()
URL = f"http://127.0.0.1:{server.server_port}/"
check(f"wget -q {URL}f.txt", {}, {"f.txt": "new"})
check(f"wget -q {URL}f.txt", {"f.txt": "old"}, {"f.txt": "old", "f.txt.1": "new"})
check(f"wget -q -nc {URL}f.txt", {"f.txt": "old"})
check(f"wget -q -nc -P d {URL}f.txt", {"d/f.txt": "old"})
check(f"wget -q -O g {URL}f.txt", {"g": "old"}, {"g": "new"})
check(f"wget -q -O - {URL}f.txt", {}, out="new")
check(f"wget -q -O g {URL}missing", {"g": "old"}, code=8)
check(f"wget -q \"{URL}f.txt?a=1&b=[2]\"", {}, {"f.txt": "new"})
check(f"wget -r {URL}f.txt", {}, code=2)
server.shutdown()

wipe(BOX)
print(f"{total - bad} of {total} cases are as they should be")
sys.exit(1 if bad else 0)
