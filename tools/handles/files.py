"""File access the way Syncia needs it, for the tests in this folder. Windows (NTFS) and Linux."""
import collections, mmap, os, struct
WINDOWS = os.name == 'nt'
Sig = collections.namedtuple('Sig', 'size mtime ctime id')               # ctime: Windows' change time, not the creation time

if WINDOWS:
    import ctypes, msvcrt
    from ctypes import wintypes as w
    k = ctypes.WinDLL('kernel32', use_last_error=True); BAD = ctypes.c_void_p(-1).value
    k.CreateFileW.restype = w.HANDLE; k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID, w.DWORD, w.DWORD, w.HANDLE]
    k.GetFileInformationByHandleEx.argtypes = [w.HANDLE, ctypes.c_int, w.LPVOID, w.DWORD]; k.CloseHandle.argtypes = [w.HANDLE]
    READ, WRITE, DELETE = 0x80000000, 0x40000000, 0x10000; S_READ, S_WRITE, S_DELETE = 1, 2, 4
    def handle(path, access, share=7, make=3):
        h = k.CreateFileW(path, access, share, None, make, 0x02000080, None)
        if h in (None, BAD): raise ctypes.WinError(ctypes.get_last_error())
        return h
    def info(h):
        a = ctypes.create_string_buffer(40); b = ctypes.create_string_buffer(24); c = ctypes.create_string_buffer(8)
        k.GetFileInformationByHandleEx(h, 0, a, 40); k.GetFileInformationByHandleEx(h, 1, b, 24)
        i = ctypes.create_string_buffer(24); k.GetFileInformationByHandleEx(h, 18, i, 24)
        t = struct.unpack('<4q', a.raw[:32]); return Sig(struct.unpack('<q', b.raw[8:16])[0], t[2] * 100, t[3] * 100, struct.unpack('<Q', i.raw[8:16])[0])
    def sig(path):
        h = handle(path, 0x80)
        try: return info(h)
        finally: k.CloseHandle(h)
    def shared(path, write):                                             # as node, git and Rust open files: others may read, write, rename
        h = handle(path, READ | (WRITE if write else 0)); return os.fdopen(msvcrt.open_osfhandle(h, os.O_RDWR if write else os.O_RDONLY), 'r+b' if write else 'rb', buffering=0)
    def alone(path):
        """Opens for reading only if nobody has the file open for writing; else None."""
        try: h = handle(path, READ, S_READ | S_DELETE)
        except OSError as e:
            if e.winerror == 32: return None
            raise
        return os.fdopen(msvcrt.open_osfhandle(h, os.O_RDONLY), 'rb', buffering=0)
    def listed(folder):
        h = handle(folder, 1); b = ctypes.create_string_buffer(65536); out = {}; at = 0
        if k.GetFileInformationByHandleEx(h, 11, b, 65536):
            while True:
                step = struct.unpack_from('<I', b, at)[0]; t = struct.unpack_from('<4q', b, at + 8); size = struct.unpack_from('<q', b, at + 40)[0]; n = struct.unpack_from('<I', b, at + 60)[0]
                out[b.raw[at + 104:at + 104 + n].decode('utf-16-le')] = Sig(size, t[2] * 100, t[3] * 100, struct.unpack_from('<Q', b, at + 96)[0])
                if not step: break
                at += step
        k.CloseHandle(h); return out
else:
    import fcntl
    def sig(path): s = os.stat(path); return Sig(s.st_size, s.st_mtime_ns, s.st_ctime_ns, s.st_ino)
    def shared(path, write): return open(path, 'r+b' if write else 'rb', buffering=0)
    def alone(path):
        f = open(path, 'rb', buffering=0)
        try: fcntl.fcntl(f, fcntl.F_SETLEASE, fcntl.F_RDLCK); return f    # refused while anybody has it open for writing
        except OSError: f.close(); return None
    def listed(folder): return {n: sig(f'{folder}/{n}') for n in os.listdir(folder)}
class View:
    """A mapping as a C program makes it: every handle is closed, only the view is left."""
    def __init__(self, path, size):
        self.size = size
        if not WINDOWS: self.m = mapped(path, size); return
        k.CreateFileMappingW.restype = w.HANDLE; k.CreateFileMappingW.argtypes = [w.HANDLE, w.LPVOID, w.DWORD, w.DWORD, w.DWORD, w.LPCWSTR]
        k.MapViewOfFile.restype = ctypes.c_void_p; k.MapViewOfFile.argtypes = [w.HANDLE, w.DWORD, w.DWORD, w.DWORD, ctypes.c_size_t]; k.UnmapViewOfFile.argtypes = [ctypes.c_void_p]
        h = handle(path, READ | WRITE); s = k.CreateFileMappingW(h, None, 4, 0, 0, None); self.at = k.MapViewOfFile(s, 2, 0, 0, size); assert self.at; k.CloseHandle(s); k.CloseHandle(h)
    def write(self, b):
        if WINDOWS: ctypes.memmove(self.at, b, len(b))
        else: self.m[:len(b)] = b
    def close(self):
        if WINDOWS: k.UnmapViewOfFile(self.at)
        else: self.m.close()
def content(f): f.seek(0); return f.read()
def mapped(path, size):
    """A writable mapping. Python keeps a handle of its own open for it."""
    f = shared(path, True); m = mmap.mmap(f.fileno(), size); f.close(); return m
