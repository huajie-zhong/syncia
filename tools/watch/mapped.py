"""Windows: do programs change files without changing their times (writes through a memory mapping)?   mapped.py <folder> ...

Reads NTFS' change journal, without admin rights, and compares each file's last content change there with the file's own
change time. Read only. Prints counts and file endings, no names. First checks with a file of its own that it would find one,
and whether the normal change events report it.
"""
import collections, ctypes, mmap, os, shutil, struct, sys, tempfile, threading, time
from ctypes import wintypes as w
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'handles'))
from files import handle, info, k, shared, sig
k.DeviceIoControl.argtypes = [w.HANDLE, w.DWORD, w.LPVOID, w.DWORD, w.LPVOID, w.DWORD, w.LPVOID, w.LPVOID]
class Id(ctypes.Structure): _fields_ = [('size', w.DWORD), ('type', w.DWORD), ('id', ctypes.c_ulonglong), ('rest', ctypes.c_ulonglong)]
k.OpenFileById.restype = w.HANDLE; k.OpenFileById.argtypes = [w.HANDLE, w.LPVOID, w.DWORD, w.DWORD, w.LPVOID, w.DWORD]
k.GetFinalPathNameByHandleW.argtypes = [w.HANDLE, w.LPWSTR, w.DWORD, w.DWORD]
k.ReadDirectoryChangesW.argtypes = [w.HANDLE, w.LPVOID, w.DWORD, w.BOOL, w.DWORD, w.LPVOID, w.LPVOID, w.LPVOID]
IGNORED = {'node_modules', 'target', '.venv', '__pycache__', '.next', '.gradle', '.git', '.mypy_cache', '.pytest_cache', '.ruff_cache', '.turbo'}

def journal(drive):
    """{file number: time of the last record that says the content changed}"""
    v = handle(f'\\\\.\\{drive}\\', 0x80000000); out = ctypes.create_string_buffer(1 << 20); n = w.DWORD(); last = {}
    if not k.DeviceIoControl(v, 0x900f4, None, 0, out, 80, ctypes.byref(n), None): raise ctypes.WinError(ctypes.get_last_error())
    number, at = struct.unpack_from('<Qq', out); records = 0
    while True:
        ask = struct.pack('<qIIQQQ', at, 0xffffffff, 0, 0, 0, number)
        if not k.DeviceIoControl(v, 0x903ab, ask, 40, out, 1 << 20, ctypes.byref(n), None) or n.value <= 8: break
        at = struct.unpack_from('<q', out)[0]; p = 8
        while p < n.value:
            size = struct.unpack_from('<I', out, p)[0]; ref = struct.unpack_from('<Q', out, p + 8)[0]; when, why = struct.unpack_from('<qI', out, p + 32); records += 1; p += size
            if why & 7: last[ref] = max(last.get(ref, 0), when)              # overwritten, extended, truncated
    k.CloseHandle(v); return last, records
def look(drive, last, roots):
    r = handle(drive + '\\', 0x80); seen = collections.Counter(); kinds = collections.Counter(); path = ctypes.create_unicode_buffer(2000); own = []
    for ref, when in last.items():
        one = Id(24, 0, ref, 0); h = k.OpenFileById(r, ctypes.byref(one), 0x80, 7, None, 0x02000000)
        if h in (None, ctypes.c_void_p(-1).value): seen['gone or closed to me'] += 1; continue
        n = k.GetFinalPathNameByHandleW(h, path, 2000, 0); name = path.value[4:].replace('\\', '/') if n else ''; s = info(h); k.CloseHandle(h)
        root = next((x for x in roots if name.lower().startswith(x)), None)
        if root is None: seen['outside the folders'] += 1; continue
        seen['in the folders'] += 1
        if s.ctime / 100 < when - 2e7:                                       # more than 2 s older than the journal says
            place = 'git' if '/.git/' in name else 'ignored' if IGNORED & set(name.split('/')) else 'would sync'; own.append(name)
            seen['content changed, times not'] += 1; kinds[place, os.path.splitext(name)[1] or 'no ending'] += 1
    k.CloseHandle(r); return seen, kinds, own

def events(folder, act):
    h = handle(folder, 1); b = ctypes.create_string_buffer(65536); n = w.DWORD(); got = []
    def wait():
        while k.ReadDirectoryChangesW(h, b, 65536, True, 0x15f, ctypes.byref(n), None, None) and n.value:
            p = 0
            while True:
                step, why, size = struct.unpack_from('<III', b, p); got.append((why, b.raw[p + 12:p + 12 + size].decode('utf-16-le')))
                if not step: break
                p += step
    t = threading.Thread(target=wait, daemon=True); t.start(); time.sleep(.5); act(); time.sleep(6); return [x for x in got if x[1] == 'm']
def main(roots):
    folder = tempfile.mkdtemp(prefix='syncia-mapped-'); p = folder + '/m'
    try:
        with open(p, 'wb') as f: f.write(b'0' * 5000)
        time.sleep(3)
        def write(): f = shared(p, True); m = mmap.mmap(f.fileno(), 5000); f.close(); m[:] = b'1' * 5000; m.flush(); m.close()
        print('change events for a write through a mapping, within 6 s:', events(folder, write) or 'none')
        drive = os.path.splitdrive(p)[0]; last, _ = journal(drive); _, _, own = look(drive, last, [os.path.realpath(folder).replace('\\', '/').lower() + '/']); print('this script finds its own test file:', len(own) == 1)
    finally: shutil.rmtree(folder, ignore_errors=True)
    for drive in sorted({os.path.splitdrive(os.path.abspath(r))[0] for r in roots}):
        last, n = journal(drive); seen, kinds, _ = look(drive, last, [os.path.realpath(r).replace('\\', '/').lower().rstrip('/') + '/' for r in roots]); print(f'{drive} {n} records, {len(last)} files with new content:', dict(seen)); print('  changed without new times:', {' '.join(a): b for a, b in kinds.most_common(30)} or 'none')
main(sys.argv[1:])
