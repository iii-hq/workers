"""Runs a program of Python in a network of its own, where this machine has an address of the public web and no way out."""
import ctypes, fcntl, os, socket, struct, sys
if ctypes.CDLL(None, use_errno=True).unshare(0x40000000): sys.exit("this needs the right to make a network: root") # CLONE_NEWNET
PUBLIC = "93.184.215.14"; s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
def address(a): return struct.pack("HH4s8x", socket.AF_INET, 0, socket.inet_aton(a))
def tell(what, name, value): fcntl.ioctl(s, what, struct.pack("16s24s", name, value))
tell(0x8914, b"lo", struct.pack("H", 0x49)) # SIOCSIFFLAGS: up, loopback, running
tell(0x8916, b"lo:1", address(PUBLIC)); tell(0x891c, b"lo:1", address("255.255.255.255")) # SIOCSIFADDR, SIOCSIFNETMASK
name = ctypes.create_string_buffer(b"lo") # SIOCADDRT: everything goes there
fcntl.ioctl(s, 0x890b, struct.pack("L16s16s16sHhLLhP", 0, address("0.0.0.0"), address("0.0.0.0"), address("0.0.0.0"), 1, 0, 0, 0, 0, ctypes.addressof(name)) + bytes(64))
os.execv(sys.executable, [sys.executable, *sys.argv[1:]])
