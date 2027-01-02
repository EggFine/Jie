"""Packs what the build workflow made into the files of a release, and looks at each one first:
release.py GOT OUT NOTES, where GOT holds one folder for each artifact."""
import os, plistlib, re, struct, sys, tarfile, zipfile

got, out, notes = sys.argv[1:4]
here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
version = re.search(r'^version = "(.*)"', open(f"{here}/Cargo.toml").read(), re.M)[1]
words = open(notes, encoding="utf-8").read()
PAPERS = ["LICENSE", "NOTICE", "THIRD-PARTY.txt"]
wrong = []
os.makedirs(out)


def check(right, what):
    print("  " if right else "! ", what)
    if not right:
        wrong.append(what)


def find(name, file):
    """An artifact keeps the folders above its files."""
    for top, _, files in os.walk(f"{got}/{name}"):
        if file in files:
            return os.path.join(top, file)
    sys.exit(f"{name} has no {file}")


def papers(name):
    for p in PAPERS:
        path = find(name, p)
        check(open(path, "rb").read().replace(b"\r", b"") == open(f"{here}/{p}", "rb").read(), f"{p} is the one of this commit")
        yield path, p


def size(file, bytes):
    line = next((l for l in words.splitlines() if f"| {file} |" in l), "")
    said = re.search(r"([\d.]+) MB", line)
    check(said and abs(float(said[1]) - bytes / 1e6) < 0.0051, f"{bytes / 1e6:.2f} MB, and the page says {said and said[0]}")


for name, machine in ("windows-x64", 0x8664), ("windows-arm64", 0xAA64):
    file = f"jie-{name}.zip"
    print(file)
    exe = find(name, "jie.exe")
    b = open(exe, "rb").read()
    check(struct.unpack_from("<H", b, struct.unpack_from("<I", b, 60)[0] + 4)[0] == machine, "for the right chip")
    # Not every Windows has the runtime of Visual C++: without it the program would not start.
    need = sorted({x.decode() for x in re.findall(rb"(?i)(?:vcruntime|msvcp)\d+\w*\.dll", b)})
    check(not need, f"needs no runtime that has to be installed {need}")
    check(f"{version}.0".encode("utf-16le") in b or version.encode("utf-16le") in b, f"says {version}")
    size(file, len(b))
    with zipfile.ZipFile(f"{out}/{file}", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.write(exe, "jie.exe")
        for path, p in papers(name):
            z.write(path, p)

for name, machine in ("linux-x64", 62), ("linux-arm64", 183):
    file = f"jie-{name}.tar.gz"
    print(file)
    exe = find(name, "jie")
    b = open(exe, "rb").read()
    check(struct.unpack_from("<H", b, 18)[0] == machine, "for the right chip")
    c = max(tuple(map(int, x.split(b"."))) for x in re.findall(rb"GLIBC_(\d+\.\d+)", b))
    check(c <= (2, 35), f"runs from glibc {c[0]}.{c[1]} on; Ubuntu 22.04 has 2.35")
    size(file, len(b))

    def plain(t):
        t.uid = t.gid = 0
        t.uname = t.gname = "root"
        # Artifacts forget that a program may be run.
        t.mode = 0o755 if t.name.endswith("/jie") else 0o644
        return t

    with tarfile.open(f"{out}/{file}", "w:gz") as t:
        t.add(exe, f"jie-{name}/jie", filter=plain)
        for path, p in papers(name):
            t.add(path, f"jie-{name}/{p}", filter=plain)

print("jie-mac.zip")
mac = find("mac", "Jie.zip")
z = zipfile.ZipFile(mac)
app = z.getinfo("Jie.app/Contents/MacOS/jie")
check(app.external_attr >> 16 & 0o111, "may be run")
b = z.read(app)
chips = [struct.unpack_from(">I", b, 8 + 20 * i)[0] for i in range(struct.unpack_from(">I", b, 4)[0])]
check(sorted(chips) == [0x01000007, 0x0100000C], "for both chips")
info = plistlib.loads(z.read("Jie.app/Contents/Info.plist"))
check(info["CFBundleShortVersionString"] == version, f"says {version}")
check(info["LSMinimumSystemVersion"] == "12.0", "from macOS 12 on")
check("Jie.app/Contents/_CodeSignature/CodeResources" in z.namelist(), "is sealed")
side = [i.file_size for i in z.infolist() if i.filename.startswith("Jie.app/Contents/Frameworks/") and not i.is_dir()]
check(side, "has the small file that asks the system to translate")
size("jie-mac.zip", len(b) + sum(side))
for p in PAPERS:
    check(z.read(f"Jie.app/Contents/Resources/{p}") == open(f"{here}/{p}", "rb").read(), f"{p} is the one of this commit")
open(f"{out}/jie-mac.zip", "wb").write(open(mac, "rb").read())

print()
for f in sorted(os.listdir(out)):
    check(f in words, f"{f}, {os.path.getsize(f'{out}/{f}') / 1e6:.2f} MB to download, is on the page")
check(set(re.findall(r"jie-[\w-]+\.(?:zip|tar\.gz)", words)) == set(os.listdir(out)), "the page names no other file")
if wrong:
    sys.exit(f"{len(wrong)} wrong")
