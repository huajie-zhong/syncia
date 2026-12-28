"""One laptop's side of the connection test: finds the other one and keeps one connection, as design/spec/net.md says.

  peer.py <lower|higher> <host:port or unix path of the test> [plain]

No encryption and no real folders; timers and rules are net.md's (numbers in comments).
`plain` leaves out what this test added to the design. Everything that happens is reported
to the test, which also sends the commands: trigger, bulk, open, quit.
"""
import ctypes, hashlib, hmac, json, os, select, socket, struct, subprocess, sys, threading, time

WINDOWS = os.name == 'nt'; PORT = 47653; KEY = b'test'; MAGIC = b'SYN1'; CHUNK = 65536
HELLO, USE, PING, PONG, DATA, GOT, URGENT, ECHO, BULK = range(9)
now = time.perf_counter if WINDOWS else time.monotonic                     # Python 3.12's monotonic() stands still for 15.6 ms on Windows: an answer looked as old as its question

if WINDOWS:
    class Row(ctypes.Structure): _fields_ = [('addr', ctypes.c_uint32), ('index', ctypes.c_uint32), ('mask', ctypes.c_uint32), ('bcast', ctypes.c_uint32), ('reasm', ctypes.c_uint32), ('unused', ctypes.c_ushort), ('type', ctypes.c_ushort)]
    ip = ctypes.WinDLL('iphlpapi')
    def interfaces():
        size = ctypes.c_uint32(0); ip.GetIpAddrTable(None, ctypes.byref(size), 0); b = ctypes.create_string_buffer(size.value + 1024); size.value += 1024
        if ip.GetIpAddrTable(b, ctypes.byref(size), 0): return []
        n = struct.unpack('I', b[:4])[0]; rows = (Row * n).from_buffer(b, 4)
        return [(struct.pack('I', r.addr), struct.pack('I', r.mask)) for r in rows]
    def wait_change(): ip.NotifyAddrChange(None, None)
    def no_reset(s):                                                        # SIO_UDP_CONNRESET off: an unreachable host must not break the socket. Python's own ioctl() refuses it
        f = ctypes.WinDLL('ws2_32').WSAIoctl; f.argtypes = [ctypes.c_size_t, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
        if f(s.fileno(), 0x9800000C, ctypes.byref(ctypes.c_int(0)), 4, None, 0, ctypes.byref(ctypes.c_uint32()), None, None): raise OSError('SIO_UDP_CONNRESET')
else:
    def interfaces():
        r = json.loads(subprocess.run(['ip', '-j', '-4', 'addr', 'show', 'up'], capture_output=True, text=True).stdout or '[]')
        return [(socket.inet_aton(a['local']), struct.pack('>I', 0xffffffff << 32 - a['prefixlen'] & 0xffffffff)) for i in r if 'LOWER_UP' in i.get('flags', ()) for a in i['addr_info']]
    def wait_change():
        a = interfaces()
        while interfaces() == a: time.sleep(.3)

def networks():
    """[(own address, broadcast address)] without loopback and the test's own network"""
    out = []
    for a, m in interfaces():
        if a[0] in (0, 127) or a[:3] == b'\x0a\0\x02' or m == b'\xff' * 4: continue
        out.append((socket.inet_ntoa(a), socket.inet_ntoa(bytes(x | ~y & 255 for x, y in zip(a, m)))))
    return out

class Conn:
    def __init__(self, s, dialled): self.s, self.dialled, self.inp, self.out = s, dialled, bytearray(), bytearray(); self.heard = self.since = now(); self.open = not dialled; self.peer = None; self.asked = None; self.addr = None
    def fileno(self): return self.s.fileno()
    def send(self, kind, body=b''): self.out += struct.pack('>IB', len(body), kind) + body

class Peer:
    def __init__(self, lower, control, plain):
        self.lower, self.plain = lower, plain; self.run = time.time_ns() & 0xffffffffffff
        self.control = socket.socket(socket.AF_UNIX) if control[0] == '/' else socket.socket()
        self.control.connect(control if control[0] == '/' else (control.rsplit(':', 1)[0], int(control.rsplit(':', 1)[1]))); self.said = bytearray()
        self.tcp = socket.socket(); self.tcp.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE if WINDOWS else socket.SO_REUSEADDR, 1); self.tcp.bind(('0.0.0.0', PORT)); self.tcp.listen(4)
        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); self.udp.bind(('0.0.0.0', PORT)); self.udp.setblocking(False); self.tcp.setblocking(False)
        if WINDOWS: no_reset(self.udp)
        self.asking = []                                                    # (until, socket): beacons go out here and answers come back, even past a firewall without a rule
        self.conns = []; self.use = None; self.known = []; self.beacons = []; self.dials = []; self.last_dial = {}; self.idle = now(); self.alone = 300 if plain else 60; self.tick = now(); self.window_open = False
        self.changed = threading.Event(); threading.Thread(target=self.watch, daemon=True).start()
        self.total = 0; self.next = 0; self.credited = 0; self.have = 0; self.rate = 5e6; self.sent_at = {}; self.delay = 0; self.mark = None; self.rtts = []; self.urgent = 0; self.twice = 0; self.top = 0; self.hash = hashlib.sha256(); self.want = 0
        self.say('start', nets=networks()); self.trigger('start')
    def watch(self):
        while True: wait_change(); self.changed.set(); time.sleep(.2)
    def say(self, what, **k): self.control.sendall((json.dumps({'what': what, **k}) + '\n').encode())

    # Finding: net.md 2-5
    def trigger(self, why):
        t = now(); self.beacons = [t, t + 1, t + 4]; self.dials = [t + x for x in ((0, 1, 2, *range(5, 121, 5)) if why == 'down' else (0, 1, 2, 5, 10, *range(30, 121, 20)))]; self.idle = t + self.alone; self.say('trigger', why=why)
        if self.use: self.use.asked = (t, 1); self.use.send(PING)
    def packet(self, answer=0): b = MAGIC + os.urandom(16) + struct.pack('>HH', PORT, self.lower | answer); return b + hmac.new(KEY, b, 'sha256').digest()[:16]
    def beacon(self):
        for own, everyone in networks():
            try:
                s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.setblocking(False); s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1); s.bind((own, 0))
                if WINDOWS: no_reset(s)
                s.sendto(self.packet(), (everyone, PORT)); self.asking.append((now() + 5, s))
            except OSError as e: self.say('beacon failed', error=str(e))
    def dial(self, addr, why):
        if now() - self.last_dial.get(addr, -9) < (2 if why == 'heard' else .5) or any(c.dialled and not c.open and c.addr == addr for c in self.conns): return
        self.last_dial[addr] = now(); s = socket.socket(); s.setblocking(False)
        try: s.connect_ex((addr, PORT))
        except OSError: s.close(); return
        c = Conn(s, True); c.addr = addr; self.conns.append(c)
    def hear(self, s):
        try: b, a = s.recvfrom(200)
        except OSError: return
        if len(b) != 40 or b[:4] != MAGIC or not hmac.compare_digest(hmac.new(KEY, b[:24], 'sha256').digest()[:16], b[24:]): return
        flags = struct.unpack('>H', b[22:24])[0]
        if flags & 1 == self.lower: return
        self.say('answered' if flags & 2 else 'heard', addr=a[0])
        if not flags & 2 and not self.plain:                                # added by this test: a side whose firewall lets nothing in can still dial out
            try: self.udp.sendto(self.packet(2), a)
            except OSError: pass
        # Added by this test: whoever sends beacons has no connection, so ours is probably dead even if nothing told us.
        if not self.use or not self.plain: self.dial(a[0], 'heard')

    # One connection: 12-14
    def opened(self, c): c.open = True; c.heard = now(); c.s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1); self.plain or c.s.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 4 << 20); c.send(HELLO, struct.pack('>BQ', self.lower, self.run))
    def drop(self, c, why):
        if c in self.conns: self.conns.remove(c)
        c.s.close()
        if c is self.use:
            self.use = None; self.say('down', why=why, silent=round(now() - c.heard, 1))
            if not self.plain: self.trigger('down')                         # added by this test: a cut inside the network changes nothing here
    def keep(self, c):
        old = self.use; self.use = c
        for o in [x for x in self.conns if x is not c and x.open]: self.conns.remove(o); o.s.close()
        a = c.s.getpeername()[0]; self.known = [a] + [x for x in self.known if x != a][:3]; self.dials = []; self.beacons = []
        self.say('replaced' if old else 'up', addr=a, dialled=c.dialled); c.send(BULK, struct.pack('>II', 0, self.have)); self.mark = (now(), self.credited)
    def frame(self, c, kind, body):
        if kind == HELLO:
            side, run = struct.unpack('>BQ', body); c.peer = run
            if side == self.lower: return self.drop(c, 'own echo')
            if self.lower:
                u = self.use
                if u and now() - u.heard < 2 and u.peer == run: return self.drop(c, 'not needed')
                c.send(USE); self.keep(c)
        elif kind == USE: self.keep(c)
        elif kind == PING: c.send(PONG)
        elif kind == URGENT: c.send(ECHO, body)
        elif kind == ECHO: self.rtts.append((now() - struct.unpack('>d', body)[0]) * 1000)
        elif kind == BULK:                                                  # total to come, and how much the sender of this frame already has
            total, have = struct.unpack('>II', body)
            if total: self.want = total; self.mark_in = now()
            else:
                if self.total and have < self.total: self.twice += max(0, self.top - have); self.say('continue', at=have, twice=(self.top - have) * CHUNK)
                self.next = self.credited = have if self.total else 0
                if self.total: c.send(BULK, struct.pack('>II', self.total, 0))
        elif kind == DATA:
            n = struct.unpack('>I', body[:4])[0]
            if n == self.have: self.hash.update(body); self.have += 1
            elif n > self.have: self.say('gap', n=n, have=self.have)
            c.send(GOT, struct.pack('>I', self.have))
            if self.want and self.have == self.want: self.say('received', hash=self.hash.hexdigest(), chunks=self.have); self.want = self.have = 0; self.hash = hashlib.sha256()
        elif kind == GOT:
            self.credited = max(self.credited, struct.unpack('>I', body)[0]); t = now()
            if s := self.sent_at.pop(self.credited - 1, None): self.delay = min(self.delay or 9, t - s)      # the shortest answer time: without our own queue
            if t - self.mark[0] > .25: self.rate = .5 * self.rate + .5 * (self.credited - self.mark[1]) * CHUNK / (t - self.mark[0]); self.mark = (t, self.credited)
            if self.total and self.credited >= self.total:
                h = hashlib.sha256(); [h.update(self.chunk(i)) for i in range(self.total)]; r = sorted(self.rtts) or [0]
                self.say('sent', seconds=round(t - self.began, 2), mb_s=round(self.total * CHUNK / 1e6 / (t - self.began), 1), hash=h.hexdigest(), urgent_ms=[round(r[len(r) // 2]), round(r[int(len(r) * .95)]), round(r[-1])], count=len(r), twice=self.twice * CHUNK); self.total = 0
    def chunk(self, i): return struct.pack('>I', i) + hashlib.sha256(b'%d' % i).digest() * 2047 + bytes(28)

    def step(self):
        t = now()
        if t - self.tick > 5: self.trigger('timer late')                    # the laptop slept
        self.tick = t
        if self.changed.is_set():
            self.changed.clear(); nets = networks(); self.say('networks', nets=nets)
            if self.use and not self.plain and self.use.s.getsockname()[0] not in [x for x, _ in nets]: self.drop(self.use, 'address gone')      # added by this test
            self.trigger('network')
        if self.beacons and t >= self.beacons[0]: self.beacons.pop(0); self.use or self.beacon()
        if self.dials and t >= self.dials[0]:
            self.dials.pop(0)
            if not self.use: [self.dial(a, 'known') for a in self.known]
        if not self.use and t >= self.idle: self.idle = t + self.alone; self.beacon(); [self.dial(a, 'known') for a in self.known[:1]]
        for c in list(self.conns):
            if not c.open and t - c.since > 3: self.drop(c, 'no answer')
            elif c.open and c is not self.use and t - c.since > 10: self.drop(c, 'no hello')
        c = self.use
        if c:
            waiting = self.window_open or self.total or c.out or self.want and not self.plain
            if c.asked and c.heard > c.asked[0]: c.asked = None
            if c.asked and t - c.asked[0] > c.asked[1]: self.drop(c, 'silent')
            elif not c.asked and t - c.heard > (2 if waiting else 30): c.asked = (t, 3); c.send(PING)
            elif self.total:
                if t > self.urgent: self.urgent = t + .1; c.send(URGENT, struct.pack('>d', t))
                window = min(4 << 20, max(256 << 10, self.rate * (.05 + (0 if self.plain else self.delay))))      # 27: content under way
                while self.next < self.total and (self.next - self.credited) * CHUNK < window: c.send(DATA, self.chunk(self.next)); self.sent_at[self.next] = t; self.next += 1; self.top = max(self.top, self.next)
        [s.close() for u, s in self.asking if u < t]; self.asking = [x for x in self.asking if x[0] >= t]; asking = [s for _, s in self.asking]
        r, w, x = select.select([self.control, self.tcp, self.udp, *asking, *[c for c in self.conns if c.open]], [c for c in self.conns if c.out or not c.open], [c for c in self.conns if not c.open], .02)
        for c in x: self.drop(c, 'refused')
        for c in w:
            if c not in self.conns: continue
            if not c.open:
                if c.s.getsockopt(socket.SOL_SOCKET, socket.SO_ERROR): self.drop(c, 'refused'); continue
                self.opened(c)
            try: del c.out[:c.s.send(memoryview(c.out)[:1 << 18].tobytes())]
            except BlockingIOError: pass
            except OSError as e: self.drop(c, f'send: {e.errno}')
        for c in r:
            if c is self.control: self.command()
            elif c is self.udp or c in asking: self.hear(c)
            elif c is self.tcp:
                try: s, a = self.tcp.accept()
                except OSError: continue
                s.setblocking(False); n = Conn(s, False); self.conns.append(n); self.opened(n)
            elif c in self.conns:
                try: b = c.s.recv(1 << 18)
                except BlockingIOError: continue
                except OSError as e: self.drop(c, f'receive: {e.errno}'); continue
                if not b: self.drop(c, 'closed'); continue
                c.inp += b; c.heard = now()
                while len(c.inp) >= 5 and c in self.conns:
                    n, kind = struct.unpack('>IB', c.inp[:5])
                    if len(c.inp) < 5 + n: break
                    body = bytes(c.inp[5:5 + n]); del c.inp[:5 + n]; self.frame(c, kind, body)
    def command(self):
        b = self.control.recv(4096)
        if not b: sys.exit()
        self.said += b
        while b'\n' in self.said:
            line, _, rest = bytes(self.said).partition(b'\n'); self.said = bytearray(rest); m = json.loads(line)
            if m['do'] == 'trigger': self.trigger('Sync now')
            elif m['do'] == 'open': self.window_open = m['on']
            elif m['do'] == 'quit': sys.exit()
            elif m['do'] == 'bulk':
                self.total = m['mb'] * 16; self.next = self.credited = self.top = self.twice = 0; self.rtts = []; self.sent_at = {}; self.delay = 0; self.began = now(); self.mark = (now(), 0); self.use and self.use.send(BULK, struct.pack('>II', self.total, 0))

if __name__ == '__main__':
    p = Peer(int(sys.argv[1] == 'lower'), sys.argv[2], 'plain' in sys.argv)
    while True: p.step()
