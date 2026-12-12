"""Disposable Windows Sandbox fixture only. Requires an isolated guest-only share."""

import ctypes as ct
import http.server
import json
import os
import socket
import subprocess as sp
import sys
import threading
from pathlib import Path

if (
    os.environ.get("CMDRS_VM_LOOPBACK") != "isolated-test"
    or not Path(r"C:\LocalFixture\sample.txt").is_file()
):
    raise SystemExit("Run only within the isolated test guest")
if Path.cwd() != Path(r"C:\TestLab") or not Path(r"C:\Results\guestonly.txt").exists():
    raise SystemExit("Missing disposable guest workspace")
sp.run(
    [
        "powershell.exe",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        """
$ErrorActionPreference='Stop'
$nics=@(Get-NetAdapter)
if($nics.Count -ne 1 -or $nics[0].InterfaceDescription -ne 'Microsoft KM-TEST Loopback Adapter' -or
   (Get-NetRoute | Where-Object DestinationPrefix -in '0.0.0.0/0','::/0')) { throw 'Unexpected guest connectivity' }
""",
    ],
    check=True,
)
native = r"C:\Windows\System32\cmd.exe"
candidate = sys.argv[1]
base = r"\\localhost\CmdRsFixture"
root = Path(r"C:\LocalFixture")
py = sys.executable
test = Path("test.cmd").absolute()


def drives():
    mask = ct.windll.kernel32.GetLogicalDrives()
    return "".join(chr(i + 65) for i in range(26) if mask & (1 << i))


def invoke(shell, script, ext="on", cwd=None):
    test.write_bytes(
        ("@echo off\n" + script + "\n").replace("\n", "\r\n").encode("ascii")
    )
    before = drives()
    env = dict(os.environ, CMDRS_BRIDGE="0", ComSpec=native)
    try:
        p = sp.run(
            [shell, "/d", "/e:" + ext, "/c", str(test)],
            env=env,
            capture_output=True,
            timeout=20,
            input=b"",
            cwd=cwd,
        )
        result = [p.returncode, ascii(p.stdout), ascii(p.stderr)]
    except sp.TimeoutExpired:
        result = ["timeout"]
    if drives() != before:
        raise RuntimeError((shell, script, before, drives()))
    return result


results = {}


def check(group, script, ext="on", cwd=None):
    key = f"{group}-{sum(k.startswith(group + '-') for k in results) + 1:03}"
    outputs = []
    for shell in [native, candidate]:
        data = invoke(shell, script, ext, cwd)
        files = {}
        for name in ["out.txt", "copied.txt", "moved.txt"]:
            file = root / name
            if file.exists():
                files[name] = file.read_bytes().hex()
                file.unlink()
        outputs.append(data + [files])
    different = outputs[0] != outputs[1] or outputs[0][0] == "timeout"
    results[key] = dict(
        script=script,
        ext=ext,
        cwd=cwd,
        reference=outputs[0],
        candidate=outputs[1],
        different=different,
    )
    if different:
        print(key, repr(script)[:70], str(outputs[0])[:120], str(outputs[1])[:120])


for host in ["localhost", "127.0.0.1", socket.gethostname()]:
    unc = "\\\\" + host + "\\CmdRsFixture"
    if (Path(unc) / "sample.txt").read_bytes() != b"guest-only\r\n":
        raise RuntimeError(host)
    for suffix in [
        "",
        "\\",
        "\\space dir",
        "\\space dir\\inner",
        "\\space dir\\..",
        "\\missing",
        "\\sample.txt",
    ]:
        for ext in ["on", "off"]:
            check(
                "push",
                'pushd "'
                + unc
                + suffix
                + '"\necho el=%errorlevel%\ncd\npushd\npopd\ncd',
                ext,
            )
    for script in [
        r"cd @",
        r"cd /d @",
        r"type @\sample.txt",
        r'type "@\space dir\other.txt"',
        r"dir /b @",
        r"dir /b /s @",
        r"if exist @\sample.txt echo yes",
        r"if exist @\missing echo BAD",
        r"for %%a in (@\*.txt) do echo [%%~fa]",
        r'for /f "delims=" %%i in (@\sample.txt) do echo %%i',
        r"echo guest>@\out.txt",
        r"copy /y @\sample.txt @\copied.txt",
        r"copy /y @\sample.txt @\copied.txt && move /y @\copied.txt @\moved.txt",
        r"type @\missing",
        r"echo hello | findstr hello >@\out.txt",
    ]:
        check("unc", script.replace("@", unc))
    for script in ["cd", "echo %CD%", "echo ok"]:
        check("startup", script, cwd=unc)
for cmd in [
    "pushd @\ncd\nexit /b 9",
    "pushd @\ncd\npushd @\ncd\npopd\ncd\npopd\ncd",
    "pushd @\npushd .\ncd\npopd\npopd\ncd",
    "pushd @\ncd\npushd @\\space dir\ncd\npushd\npopd\ncd\npopd\ncd",
    "pushd @\nif exist Z:\\sample.txt echo mapped\npopd\nif exist Z:\\ echo leaked",
    "pushd @ && (type sample.txt & popd)",
    "pushd @\ncd /d C:\\TestLab\npopd\ncd",
    "pushd @\nsetlocal disableextensions\npopd\ncd\nendlocal\ncd",
    'pushd @\nsetlocal\ncd "space dir"\nendlocal\ncd\npopd',
    "pushd @\npushd @\\unknown\ncd\npopd\ncd",
    "pushd @\nnet use Z: | findstr /i CmdRsFixture\npopd",
    "pushd @\ncd\npushd @\\space dir\ncd\nexit /b 5",
]:
    check("stack", cmd.replace("@", base))
check(
    "absent",
    r"pushd \\localhost\CmdRsFixtureMissing" + "\necho status=%errorlevel%\ncd",
)
if "Z" not in drives():
    sp.run(["subst", "Z:", r"C:\LocalFixture"], check=True)
    try:
        check(
            "owned",
            "pushd " + base + "\ncd\npopd\nif exist Z:\\sample.txt echo preserved",
        )
        if not Path("Z:/sample.txt").exists():
            raise RuntimeError("lost fixture")
    finally:
        sp.run(["subst", "Z:", "/D"], check=True)

if "Z" not in drives():
    sp.run(["net.exe", "use", "Z:", base, "/persistent:no"], check=True)
    try:
        for suffix in ["", r"\space dir", r"\missing"]:
            check("owned", "pushd " + base + suffix + "\ncd\npopd\ntype Z:\\sample.txt")
            if Path("Z:/sample.txt").read_bytes() != b"guest-only\r\n":
                raise RuntimeError("existing network drive lost")
    finally:
        sp.run(["net.exe", "use", "Z:", "/delete", "/y"], check=True)

for ext in ["on", "off"]:
    for command in [
        "type " + base + r"\sample.txt",
        "if exist " + base + r"\sample.txt echo exists",
        "dir /b " + base,
        r"copy /y " + base + "\\sample.txt " + base + "\\copied.txt",
    ]:
        check("extensions", command + "\necho result=%errorlevel%", ext)
for command in [
    "pushd " + base + "\ncd\npopd\n",
    "pushd " + base + "\\space dir\ncd\npopd\n",
]:
    check("repeat", command * 8 + "cd")
for depth in [3, 6, 10]:
    check(
        "nested",
        ("pushd " + base + "\ncd\n") * depth + "pushd\n" + "popd\ncd\n" * depth,
    )
    check("exit", ("pushd " + base + "\ncd\n") * depth + "exit /b 7")


def expect(group, script, token):
    check(group, script)
    row = list(results.values())[-1]
    if token not in row["reference"][1] or row["reference"][0] != 0:
        raise RuntimeError((script, row["reference"]))


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        status = {"/missing": 404, "/redirect": 302}.get(self.path, 200)
        self.send_response(status)
        if status == 302:
            self.send_header("Location", "/hello")
        self.end_headers()
        self.wfile.write(b"guest-http\r\n")

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(data)


with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        url = "http://127.0.0.1:" + str(server.server_port)
        curl = 'curl.exe -q --noproxy "*" --max-time 4 -s '
        for args in [
            "/hello",
            "/hello | findstr guest",
            "/redirect",
            "/hello >http.txt\ntype http.txt",
        ]:
            expect(
                "http",
                curl + ("-L " if args == "/redirect" else "") + url + args,
                "guest-http",
            )
        expect("http", "echo posted|" + curl + "--data-binary @- " + url, "posted")
        expect("http", curl + "-f " + url + "/missing || echo missing", "missing")
        expect(
            "http",
            curl + "-f " + url + "/missing\necho status=%errorlevel%",
            "status=22",
        )
        expect(
            "http",
            curl + url + " >" + base + "\\out.txt\ntype " + base + "\\out.txt",
            "guest-http",
        )
    finally:
        server.shutdown()
        thread.join()

# Use a single local echo endpoint per family and protocol.
client = Path("local_client.py")
client.write_text("""
import socket,sys
af,kind,port=map(int,sys.argv[1:])
with socket.socket(af,kind) as sock:
    sock.settimeout(4)
    sock.connect(('127.0.0.1' if af==socket.AF_INET else '::1',port))
    msg=sys.stdin.buffer.read()
    sock.sendall(msg)
    if kind==socket.SOCK_STREAM:
        sock.shutdown(socket.SHUT_WR)
        with sock.makefile('rb') as f:
            result=f.read()
    else:
        result=sock.recv(4096)
    assert msg==result
    sys.stdout.buffer.write(result)
""")


def echo(sock, stop):
    while not stop.is_set():
        try:
            if sock.type == socket.SOCK_DGRAM:
                data, addr = sock.recvfrom(4096)
                sock.sendto(data, addr)
            else:
                conn, _ = sock.accept()
                with conn, conn.makefile("rb") as f:
                    conn.settimeout(4)
                    conn.sendall(f.read())
        except socket.timeout:
            continue


for version, af, addr in [
    (4, socket.AF_INET, "127.0.0.1"),
    (6, socket.AF_INET6, "::1"),
]:
    for dest in (addr, "localhost"):
        expect(
            "ping",
            f"ping.exe -{version} -n 1 {dest} >nul\necho status=%errorlevel%",
            "status=0",
        )
    for kind, label in [(socket.SOCK_STREAM, "tcp"), (socket.SOCK_DGRAM, "udp")]:
        with socket.socket(af, kind) as sock:
            sock.bind((addr, 0))
            sock.settimeout(0.25)
            if kind == socket.SOCK_STREAM:
                sock.listen()
            stop = threading.Event()
            thread = threading.Thread(target=echo, args=(sock, stop), daemon=True)
            thread.start()
            try:
                cmd = f"{py} {client} {int(af)} {int(kind)} {sock.getsockname()[1]}"
                for script in [
                    "echo packet|" + cmd,
                    "echo packet|" + cmd + "|findstr packet",
                    "echo packet>send.txt\n"
                    + cmd
                    + " <send.txt >reply.txt\ntype reply.txt",
                    "echo packet|"
                    + cmd
                    + " >"
                    + base
                    + "\\out.txt\ntype "
                    + base
                    + "\\out.txt",
                ]:
                    expect(label + str(version), script, "packet")
            finally:
                stop.set()
                thread.join()
expect("adapter", "ipconfig.exe | findstr 192.0.2.9", "192.0.2.9")

Path(sys.argv[2]).write_text(json.dumps(results, indent=2))
failed = sum(v["different"] for v in results.values())
print(len(results), "cases", failed, "differences")
sys.exit(int(failed > 0))
