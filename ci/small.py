"""Small is a promise: measures the built program and how much it takes while it waits, and
fails above the limits. small.py PROGRAM linux|windows|mac"""
import os, platform, re, subprocess, sys, time

# MB of the file, and MB in memory once it waits in the background.
LIMITS = {"linux": (3.5, 8.0), "windows": (3.0, 11.5), "mac": (5.0, 14.0)}

exe, what = os.path.abspath(sys.argv[1]), sys.argv[2]
if what == "windows" and platform.machine() == "ARM64":
    # The same parts of Windows are larger there, those that every program has.
    LIMITS[what] = (3.0, 14.0)
size = os.path.getsize(exe) / 1e6
# The translator of macOS is opened from a small library beside the program.
beside = os.path.join(os.path.dirname(exe), "../Frameworks")
if what == "mac" and os.path.isdir(beside):
    size += sum(os.path.getsize(os.path.join(beside, f)) for f in os.listdir(beside)) / 1e6


def waiting(pid):
    if what == "linux":
        return int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{pid}/status").read())[1]) / 1e3
    if what == "windows":
        ask = ["powershell", "-NoProfile", "-Command", f"(Get-Process -Id {pid}).WorkingSet64"]
        return int(subprocess.check_output(ask)) / 1e6
    # What Activity Monitor shows; the rest is shared with every other program.
    text = subprocess.check_output(["footprint", str(pid)], text=True)
    n, unit = re.search(r"phys_footprint:\s+([\d.]+)\s*(KB|MB)", text).groups()
    return float(n) / (1e3 if unit == "KB" else 1)


# Past the greeting of the first start.
home = {"linux": "~/.config", "windows": os.environ.get("APPDATA", ""), "mac": "~/Library/Application Support"}[what]
conf = os.path.join(os.path.expanduser(home), "jie", "jie.conf")
os.makedirs(os.path.dirname(conf), exist_ok=True)
if not os.path.exists(conf):
    open(conf, "w").write("guided = yes\n")
p = subprocess.Popen([exe])
time.sleep(4)
if p.poll() is not None:
    sys.exit("it does not stay")
memory = waiting(p.pid)
subprocess.run([exe, "quit"])
p.wait(10)
print(f"SMALL {what}: program {size:.2f} MB of {LIMITS[what][0]}, waiting {memory:.1f} MB of {LIMITS[what][1]}")
sys.exit(size > LIMITS[what][0] or memory > LIMITS[what][1])
