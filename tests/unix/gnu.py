"""The Unix commands against the real ones: each line of tests/unix/*.txt is run by cmd-rs and by the GNU
tools that come with Git for Windows, in two identical folders, and what they print and return is compared.

    python tests/unix/gnu.py                     every case file
    python tests/unix/gnu.py commands.txt grep   one file, only the lines that contain "grep"
    RS=path\\to\\cmd-rs.exe python ...             the build to test (default: target/debug)
    GNU=folder                                   where bash.exe and the tools are (default: Git's usr\\bin)

A case line:  [flags] command                    the same text for both
          or  [flags] cmd-rs text  ==>  bash text
flags, in square brackets: p = paths (backslashes count as slashes), s = sort the lines first,
  e = compare the exit code only, o = ignore the exit code, t = ignore blanks at line ends,
  x = a difference that is known and meant (the comment above the line says why)
"""
import glob, os, shutil, stat, subprocess, sys

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
RS = os.environ.get("RS", os.path.join(REPO, "target", "debug", "cmd-rs.exe"))
GNU = os.environ.get("GNU", os.path.join(os.environ.get("ProgramFiles", "C:/Program Files"), "Git", "usr", "bin"))
BASH = os.path.join(GNU, "bash.exe")
ROOT = os.environ.get("SYSTEMROOT", "C:/Windows").replace("/", chr(92))
BOX = os.path.join(REPO, "target", "tmp")


# an awk program in a file: comments, lines continued, statements over several lines
PROG = """# count and report
function label(n,   s) {
    s = n > 9 ? "many" : "few"
    return s
}
BEGIN { printf "%s %s""" + chr(92) + """n",
    "split over",
    "lines"
  total = 3
}
/an/ { hits++ }   # lines with an
FNR == 1 && NR > 1 { files++ }
$1 + 0 > 5 &&
  $1 + 0 < 50 { mid = mid " " $1 }
{
    if (length($0) > 8)
        long++
    else
        short++
}
END {
    print hits, files + 1, total, long, short
    print "mid:" mid; print label(NR)
    x = "a" """ + chr(92) + """
        "b"
    print x
}
"""


def writable(remove, path, _):
    """A case may leave a file read-only behind."""
    os.chmod(path, stat.S_IWRITE)
    remove(path)


def fixture(d):
    if os.path.lexists(d):
        shutil.rmtree(d, onerror=writable)
    os.makedirs(os.path.join(d, "sub", "deep"))
    def put(name, data):
        with open(os.path.join(d, name), "wb") as f:
            f.write(data)
    put("words.txt", b"apple\nBanana\ncherry\napple pie\nbanana split\nCherry tart\ndate\nelderberry\nfig\ngrape\napple\n")
    put("nums.txt", b"10\n9\n100\n1\n25\n3.5\n-2\n1e3\n007\n")
    put("data.csv", b"name,age,city\nann,30,Oslo\nbob,25,Rome\ncy,41,Lima\ndee,25,Oslo\n")
    put("tabs.txt", b"a\tb\tc\n1\t2\t3\nx\ty\n\n\nend\n")
    put("crlf.txt", b"one\r\ntwo\r\nthree\r\n")
    put("nonl.txt", b"first\nlast")
    put("empty.txt", b"")
    put("vers.txt", b"v1.10\nv1.2\nv1.9\nv2.0\nv1.2.1\n")
    put("sizes.txt", b"1K\n512\n2M\n1G\n10K\n")
    put("dups.txt", b"a\na\nb\nB\nb\nc\nc\nc\na\n")
    put("a.txt", b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n")
    put("b.txt", b"one\n2\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\n")
    put("utf8.txt", "caf\u00e9\nna\u00efve\n\u00fcber\nplain\n".encode("utf-8"))
    put("bin.dat", bytes(range(256)))
    put("prog.awk", PROG.encode("utf-8"))
    put(os.path.join("sub", "a.txt"), b"alpha\nbeta apple\n")
    put(os.path.join("sub", "deep", "b.log"), b"log apple line\nother\n")
    put(os.path.join("sub", "deep", "c.txt"), b"gamma\n")


def run(argv_or_line, d, env):
    try:
        p = subprocess.run(argv_or_line, cwd=d, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
        return p.stdout, p.stderr, p.returncode
    except subprocess.TimeoutExpired:
        return b"", b"TIMEOUT", -999


def norm(b, flags):
    s = b.decode("utf-8", "replace").replace("\r\n", "\n")
    if "p" in flags:
        s = s.replace("\\", "/")
    if "t" in flags:
        s = "\n".join(l.rstrip() for l in s.split("\n"))
    if "s" in flags:
        s = "\n".join(sorted(s.split("\n")))
    return s


def main():
    if not os.path.exists(BASH):
        print(f"no bash.exe in {GNU}: set GNU to the folder that holds the GNU tools")
        return 2
    args = sys.argv[1:]
    files = [os.path.join(HERE, args[0])] if args else sorted(glob.glob(os.path.join(HERE, "*.txt")))
    only = args[1] if len(args) > 1 else ""
    drop = {"NO_COLOR", "PROMPT", "NODEFAULTCURRENTDIRECTORYINEXEPATH", "CLAUDECODE", "CMDRS_BRIDGE", "LANG", "LC_COLLATE"}
    base = {k: v for k, v in os.environ.items() if k.upper() not in drop}
    env_rs = dict(base, PATH=ROOT + "\\system32;" + ROOT, LC_ALL="C")
    env_gnu = dict(base, PATH=GNU + ";" + ROOT + "\\system32", LC_ALL="C", TZ="UTC", MSYS="winsymlinks:nativestrict")
    d1, d2 = os.path.join(BOX, "unix-rs"), os.path.join(BOX, "unix-gnu")
    bad = total = known = 0
    for path in files:
        for line in open(path, encoding="utf-8"):
            line = line.rstrip("\n")
            if not line.strip() or line.startswith("#"):
                continue
            flags = ""
            if line.startswith("["):
                flags, line = line[1:].split("]", 1)
                line = line.strip()
            if only and only not in line:
                continue
            rs_text, gnu_text = line.split("  ==>  ", 1) if "  ==>  " in line else (line, line)
            fixture(d1)
            fixture(d2)
            o1, e1, c1 = run(f'"{RS}" /BRIDGE /d /c {rs_text}', d1, env_rs)
            o2, e2, c2 = run([BASH, "--norc", "-c", gnu_text], d2, env_gnu)
            same = ("e" in flags or norm(o1, flags) == norm(o2, flags)) and ("o" in flags or c1 == c2)
            if "x" in flags:
                known += 1
                if same:
                    print(f"=== no longer differs, take the x away: {rs_text}")
                continue
            total += 1
            if same:
                continue
            bad += 1
            print(f"=== {rs_text}" + (f"   (bash: {gnu_text})" if gnu_text != rs_text else ""))
            print(f"--- cmd-rs (exit {c1})")
            print(norm(o1, flags).replace("\t", "\u2192"), end="")
            if e1.strip():
                print("  [stderr] " + e1.decode("utf-8", "replace").strip())
            print(f"--- gnu (exit {c2})")
            print(norm(o2, flags).replace("\t", "\u2192"), end="")
            if e2.strip():
                print("  [stderr] " + e2.decode("utf-8", "replace").strip())
            print()
    print(f"{total - bad} of {total} match the GNU tools" + (f" ({known} known difference{'s' if known != 1 else ''} left out)" if known else ""))
    return 1 if bad else 0


sys.exit(main())
