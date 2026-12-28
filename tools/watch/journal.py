"""Windows: what can Syncia learn about changes without watching, and without admin rights?

  journal.py        temporary folder only; opens the volume for reading its change journal

1. Can a normal user read NTFS' change journal (USN)?
2. Does an edit that keeps the size and restores the old time show up in the journal, in the
   change time (ctime) and in a directory listing?
"""
import ctypes, os, shutil, struct, sys, tempfile, time
from ctypes import wintypes as w
k = ctypes.WinDLL('kernel32', use_last_error=True)
k.CreateFileW.restype = w.HANDLE; k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID, w.DWORD, w.DWORD, w.HANDLE]
k.DeviceIoControl.argtypes = [w.HANDLE, w.DWORD, w.LPVOID, w.DWORD, w.LPVOID, w.DWORD, w.LPVOID, w.LPVOID]
k.GetFileInformationByHandleEx.argtypes = [w.HANDLE, ctypes.c_int, w.LPVOID, w.DWORD]; k.CloseHandle.argtypes = [w.HANDLE]
QUERY, READ, UNPRIVILEGED = 0x900f4, 0x900bb, 0x903ab

def opened(path, access):
    h = k.CreateFileW(path, access, 7, None, 3, 0x02000000, None)
    return None if h in (None, ctypes.c_void_p(-1).value) else h
def control(h, code, data, size=65536):
    out = ctypes.create_string_buffer(size); n = w.DWORD()
    if not k.DeviceIoControl(h, code, data, len(data), out, size, ctypes.byref(n), None): return None, ctypes.get_last_error()
    return out.raw[:n.value], 0
def times(path):
    h = opened(path, 0x80); b = ctypes.create_string_buffer(40); k.GetFileInformationByHandleEx(h, 0, b, 40); k.CloseHandle(h)
    return struct.unpack('<4q', b.raw[:32])                               # created, read, written, changed
def listing(folder):
    h = opened(folder, 1); b = ctypes.create_string_buffer(65536); out = {}
    if k.GetFileInformationByHandleEx(h, 11, b, 65536):                   # FileIdBothDirectoryRestartInfo
        at = 0
        while True:
            step, _, *t = struct.unpack_from('<II4q', b, at); size = struct.unpack_from('<I', b, at + 60)[0]
            out[b.raw[at + 104:at + 104 + size].decode('utf-16-le')] = t[3]
            if not step: break
            at += step
    k.CloseHandle(h); return out

def main():
    print('admin rights:', bool(ctypes.windll.shell32.IsUserAnAdmin()))
    folder = tempfile.mkdtemp(prefix='syncia-journal-'); drive = os.path.splitdrive(folder)[0]
    try:
        way = None
        for path in ('\\\\.\\' + drive, '\\\\.\\' + drive + '\\'):
            for access, name in ((0x80000000, 'read'), (0x100020, 'traverse'), (0x100000, 'synchronize'), (0x80, 'attributes')):
                h = opened(path, access)
                if h is None: print(f'open {path} for {name}: error {ctypes.get_last_error()}'); continue
                info, e = control(h, QUERY, b''); print(f'open {path} for {name}: ok; query', 'ok' if info else f'error {e}')
                if info:
                    number, first, nxt, *_ = struct.unpack_from('<Qqq', info); biggest = struct.unpack_from('<Q', info, 40)[0]
                    for code, n2 in ((READ, 'normal'), (UNPRIVILEGED, 'unprivileged')):
                        got, e = control(h, code, struct.pack('<qIIQQQ', nxt, 0xffffffff, 0, 0, 0, number)); print(f'   {n2} read:', 'ok' if got is not None else f'error {e}')
                        if got is not None and way is None: way = (h, code, number, first, biggest)
        name = folder + '/a.ts'
        with open(name, 'wb') as f: f.write(b'return true;')
        if way: nxt = struct.unpack_from('<Qqq', control(way[0], QUERY, b'')[0])[2]
        s = os.stat(name); before, before_list = times(name), listing(folder); time.sleep(.1)
        with open(name, 'r+b') as f: f.write(b'return null;')
        os.utime(name, ns=(s.st_atime_ns, s.st_mtime_ns)); t = os.stat(name); after, after_list = times(name), listing(folder)
        print('same size and time after the edit:', (s.st_size, s.st_mtime_ns) == (t.st_size, t.st_mtime_ns))
        print('change time differs, asked by file:', before[3] != after[3], ' in the listing:', before_list['a.ts'] != after_list['a.ts'])
        if not way: return
        h, code, number, first, biggest = way; begin = time.perf_counter(); seen = 0; hit = []; at = nxt; blank = 0
        while True:
            got, e = control(h, code, struct.pack('<qIIQQQ', at, 0xffffffff, 0, 0, 0, number))
            if got is None or len(got) <= 8: break
            at = struct.unpack_from('<q', got)[0]; p = 8
            while p < len(got):
                size, major = struct.unpack_from('<IH', got, p); n, o = struct.unpack_from('<HH', got, p + 56); text = got[p + o:p + o + n].decode('utf-16-le'); seen += 1; blank += not text; ref, parent = struct.unpack_from('<QQ', got, p + 8)
                if text == 'a.ts' or ref == s.st_ino: hit.append(hex(struct.unpack_from('<I', got, p + 40)[0]))      # without admin rights names are blank: match the file number
                p += size
        print(f'journal since the edit: {seen} records, {blank} without a name, a.ts: {hit}')
        begin = time.perf_counter(); at = first; seen = 0; oldest = None
        while time.perf_counter() - begin < 60:
            got, e = control(h, code, struct.pack('<qIIQQQ', at, 0xffffffff, 0, 0, 0, number), 1 << 20)
            if got is None or len(got) <= 8: break
            at = struct.unpack_from('<q', got)[0]; p = 8
            while p < len(got):
                if oldest is None: oldest = struct.unpack_from('<q', got, p + 32)[0]
                p += struct.unpack_from('<I', got, p)[0]; seen += 1
        print(f'whole journal: {seen} records in {time.perf_counter() - begin:.1f} s, maximum size {biggest >> 20} MB, reaches back', None if oldest is None else f'{(time.time() - (oldest / 1e7 - 11644473600)) / 3600:.1f} h')
    finally: shutil.rmtree(folder, ignore_errors=True)
main()
