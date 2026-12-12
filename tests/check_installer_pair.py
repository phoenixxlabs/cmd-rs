"""Check two offline lab reports, including their actual outcomes and package hashes."""
import csv
import json
from pathlib import Path
import re
import sys


def check(condition, description):
    if not condition:
        raise ValueError(description)


def manifest(path):
    with path.open(encoding="utf-8-sig", newline="") as f:
        rows = list(csv.DictReader(f))
    by_name = {r["file"]: r["Hash"] for r in rows}
    check(len(by_name) == len(rows) and all(re.fullmatch("[A-F0-9]{64}", h)
          for h in by_name.values()), path)
    return by_name


def outcomes(path, keys):
    rows = [json.loads(s) for s in path.read_text(encoding="utf-8-sig").splitlines()]
    result = {tuple(r[k] for k in keys): r for r in rows}
    check(len(result) == len(rows), f"duplicate trial in {path}")
    for r in rows:
        check(r["ok"] is True, r)
    return result


def desktop(path):
    text = path.read_text(encoding="utf-8-sig")
    result = {}
    for product in ("ArtCraft", "T3 Code", "Cascadeur"):
        check(f"{product} install exit=0 registered=True" in text, product)
        check(f"{product} uninstall exit=0 registered=False binaries=0 uninstaller=False" in text, product)
        counts = re.findall(re.escape(product) + r" executableCount=(\d+)", text)
        check(len(counts) == 1 and int(counts[0]) > 0, product)
        result[product] = int(counts[0])
    return result


def verify(folder):
    source = manifest(folder / "source.csv")
    packages = {Path(f).stem for f in source if f.lower().endswith(".msi")}
    check(len(packages) == 16 and len(source) == 19, "incomplete package inventory")
    results = []
    for mode in ("Native", "Candidate"):
        check(manifest(folder / f"{mode}-packages.csv") == source, f"{mode} package hashes")
        msi = outcomes(folder / f"{mode}-msi.jsonl", ("name", "phase"))
        for package in packages:
            for phase, state in [("install", 5), ("repair", 5), ("remove", -1), ("audit", -1)]:
                row = msi[package, phase]
                check(row["exit"] == 0 and row["state"] == state, row)
        for version in ("6.0.36-win-x64", "7.0.20-win-x64", "7.0.5-win-x86"):
            row = msi[version, "runtimes"]
            check(row["exit"] == 0 and row["state"] == 2, row)
        failures = outcomes(folder / f"{mode}-errors.jsonl", ("shell", "test", "method"))
        for arch in ("System32", "SysWOW64"):
            for test in ("missing", "repair", "absent"):
                for method in ("direct", "call", "chain"):
                    row = failures[arch, test, method]
                    code = 0 if method == "chain" else (1619 if test == "missing" else 1605)
                    check(row["exit"] == code and not row["stderr"] and row["stdoutHash"], row)
        check(len(msi) == 67 and len(failures) == 18, "unexpected trial count")
        results.append((msi, failures, desktop(folder / f"{mode}-apps.txt")))
    for native, candidate in zip(*results):
        check(native == candidate, [k for k in native if native[k] != candidate.get(k)])
    print("19 identical packages, 67 matching MSI/runtime checks, 18 matching error cases, 3 desktop cycles")


if __name__ == "__main__":
    verify(Path(sys.argv[1]))
