"""A simulated Wi-Fi between two machines: an Ethernet switch in one process that can be slow, lossy or cut."""
import heapq, random, socket, struct, threading, time

class Port:
    """One machine's network card. `s` carries frames with a 4-byte length (QEMU's `-netdev socket`)."""
    def __init__(self, s): self.s = s; self.buf = b''
    def recv(self):
        while len(self.buf) < 4 or len(self.buf) < 4 + struct.unpack('>I', self.buf[:4])[0]:
            b = self.s.recv(1 << 18)
            if not b: raise EOFError
            self.buf += b
        n = struct.unpack('>I', self.buf[:4])[0]; f = self.buf[4:4 + n]; self.buf = self.buf[4 + n:]; return f
    def send(self, f): self.s.sendall(struct.pack('>I', len(f)) + f)

class Wifi:
    def __init__(self, ports):
        self.ports = ports; self.rng = random.Random(1); self.queue = []; self.cv = threading.Condition(); self.free = 0; self.n = 0; self.set()
        for i in (0, 1): threading.Thread(target=self.take, args=(i,), daemon=True).start()
        threading.Thread(target=self.give, daemon=True).start()
    def set(self, mb_s=30, delay=.002, jitter=.001, loss=0, on=True, broadcast=True):
        """on=False: nothing passes, but the machines still see their Wi-Fi as connected (isolation, or a bad spot)."""
        self.mb_s, self.delay, self.jitter, self.loss, self.on, self.broadcast = mb_s, delay, jitter, loss, on, broadcast
    def take(self, i):
        while True:
            try: f = self.ports[i].recv()
            except (OSError, EOFError): return
            arp = f[12:14] == b'\x08\x06'
            if not self.on or self.rng.random() < self.loss or (not self.broadcast and f[0] & 1 and not arp): continue
            with self.cv:
                t = time.monotonic(); self.free = max(self.free, t)
                if self.free - t > .1: continue                             # the access point's buffer is full
                self.free += len(f) / self.mb_s / 1e6; self.n += 1
                due = max(self.free + self.delay + self.rng.random() * self.jitter, getattr(self.ports[i], 'last', 0)); self.ports[i].last = due      # no reordering
                heapq.heappush(self.queue, (due, self.n, 1 - i, f)); self.cv.notify()
    def give(self):
        while True:
            with self.cv:
                while not self.queue or self.queue[0][0] > time.monotonic(): self.cv.wait(max(.0002, self.queue[0][0] - time.monotonic()) if self.queue else None)
                _, _, to, f = heapq.heappop(self.queue)
            if self.on:
                try: self.ports[to].send(f)
                except OSError: pass
