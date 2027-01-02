# A keyboard with a mouse that the kernel makes up (uinput), and a few presses on it.
import fcntl, os, struct, time

f = os.open("/dev/uinput", os.O_WRONLY)
fcntl.ioctl(f, 0x40045564, 1)  # It has keys,
for k in [*range(1, 128), 0x110, 0x111, 0x112]:
    fcntl.ioctl(f, 0x40045565, k)
fcntl.ioctl(f, 0x405C5503, struct.pack("<HHHH80sI", 3, 1, 1, 1, b"made up", 0))
fcntl.ioctl(f, 0x5501)
time.sleep(2)


def put(*keys):
    for down in (1, 0):
        for k in keys if down else keys[::-1]:
            for kind, code, value in ((1, k, down), (0, 0, 0)):
                os.write(f, struct.pack("<qqHHi", 0, 0, kind, code, value))
            time.sleep(0.05)


put(29, 42, 25)  # Ctrl+Shift+P
time.sleep(0.3)
put(0x110)
put(0x111)
put(59)  # F1
put(30)  # A letter: only where it is surely no password.
time.sleep(0.5)
