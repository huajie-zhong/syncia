#!/usr/bin/env python3
"""Two machines on a simulated Wi-Fi: do they find each other, and again after every disturbance?

  pair.py vm [plain] [only]     two Windows VMs (run as root in syncia-test, after powercut/vm.py install)
  pair.py linux [plain] [only]  the same with two Linux network spaces, to try the test itself (root)

`plain` runs the first version of the design, `only` picks scenarios whose name contains it.
"""
import fcntl, json, os, shutil, socket, struct, subprocess, sys, threading, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path[:0] = [HERE, HERE + '/../powercut']
import wifi

class Machine:
    """What both kinds share: the peer program and its reports, stamped with this computer's clock."""
    def __init__(self, i): self.i = i; self.events = []; self.cv = threading.Condition(); self.line = None
    def listen(self, server):
        def f():
            c, _ = server.accept(); self.line = c
            for l in c.makefile():
                with self.cv: self.events.append((time.monotonic(), json.loads(l))); self.cv.notify_all()
        threading.Thread(target=f, daemon=True).start()
    def do(self, **k): self.line.sendall((json.dumps(k) + '\n').encode())
    def wait(self, what, since, seconds):
        """The first report `what` after `since`, or None"""
        end = time.monotonic() + seconds
        with self.cv:
            while True:
                for t, e in self.events:
                    if t >= since and e['what'] in what: return t, e
                if (left := end - time.monotonic()) <= 0: return None
                self.cv.wait(left)
    def up(self):
        with self.cv: s = [e['what'] for _, e in self.events if e['what'] in ('up', 'down')]
        return bool(s) and s[-1] == 'up'

class Linux(Machine):
    def __init__(self, i, plain):
        super().__init__(i); self.ns = f'laptop{i}'; self.plain = plain; subprocess.run(['ip', 'netns', 'del', self.ns], capture_output=True); self.ip('netns', 'add', self.ns, ns=False)
        home = os.open('/proc/self/ns/net', os.O_RDONLY); there = os.open(f'/var/run/netns/{self.ns}', os.O_RDONLY); os.setns(there)
        self.tap = os.open('/dev/net/tun', os.O_RDWR); fcntl.ioctl(self.tap, 0x400454ca, struct.pack('16sH22x', b'w0', 0x1002)); os.setns(home); self.address(f'192.168.7.{10 + i}'); self.port = self
    def ip(self, *a, ns=True): subprocess.run(['ip', *(['-n', self.ns] if ns else []), *a], check=True)
    def recv(self): return os.read(self.tap, 65536)
    def send(self, f): os.write(self.tap, f)
    def address(self, a): self.ip('addr', 'flush', 'dev', 'w0'); self.ip('addr', 'add', a + '/24', 'brd', '+', 'dev', 'w0'); self.ip('link', 'set', 'w0', 'up')
    def begin(self):
        path = f'/tmp/laptop{self.i}.sock'
        if os.path.exists(path): os.remove(path)
        s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen(1); self.listen(s)
        self.p = subprocess.Popen(['ip', 'netns', 'exec', self.ns, sys.executable, HERE + '/peer.py', ('lower', 'higher')[self.i], path, *self.plain])
    def link(self, on): self.ip('link', 'set', 'w0', 'up' if on else 'down')
    def freeze(self, on): subprocess.run(['kill', '-STOP' if on else '-CONT', str(self.p.pid)])
    def firewall(self, rule): return False
    def kill(self): self.p.kill(); self.p.wait()
    def end(self): self.kill(); subprocess.run(['ip', 'netns', 'del', self.ns])

class Windows(Machine):
    def __init__(self, i, plain):
        import vm; super().__init__(i); self.vm = vm; self.plain = plain; d = self.d = f'{vm.VM}/pair{i}'; shutil.rmtree(d, ignore_errors=True); os.makedirs(d); self.ssh_port = 2222 + i; self.mac = f'52:54:00:00:07:{10 + i}'
        shutil.copy(vm.VM + '/vars.fd', d + '/vars.fd'); subprocess.run(['qemu-img', 'create', '-q', '-f', 'qcow2', '-b', vm.VM + '/windows.qcow2', '-F', 'qcow2', d + '/disk.qcow2'], check=True)
        s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1', 7200 + i)); s.listen(1)
        self.q = subprocess.Popen(['qemu-system-x86_64', '-machine', 'q35,accel=kvm', '-cpu', 'host', '-smp', '2', '-m', os.environ.get('MEMORY', '2048'),
            '-drive', f'if=pflash,format=raw,readonly=on,file={vm.OVMF}', '-drive', f'if=pflash,format=raw,file={d}/vars.fd',
            '-drive', f'if=none,id=sys,file={d}/disk.qcow2,format=qcow2,discard=unmap,cache=none', '-device', 'ide-hd,drive=sys,bus=ide.0,bootindex=1',
            '-netdev', f'user,id=n,hostfwd=tcp:127.0.0.1:{self.ssh_port}-:22', '-device', 'e1000e,netdev=n',
            '-netdev', f'socket,id=w,connect=127.0.0.1:{7200 + i}', '-device', f'e1000e,netdev=w,id=wifi,mac={self.mac}',
            '-display', 'none', '-vga', 'std', '-monitor', f'unix:{d}/monitor,server,nowait'], stdout=open(d + '/qemu.log', 'w'), stderr=subprocess.STDOUT)
        self.port = wifi.Port(s.accept()[0])
    def ssh(self, command, check=True, timeout=120):
        r = subprocess.run(['ssh', *self.vm.SSH, '-p', str(self.ssh_port), 'Administrator@127.0.0.1', command], capture_output=True, text=True, timeout=timeout)
        if check and r.returncode: raise RuntimeError(f'{command}: {r.stdout[-800:]}{r.stderr[-800:]}')
        return r.stdout
    def shell(self, text): import base64; return self.ssh('powershell -NoProfile -EncodedCommand ' + base64.b64encode(("$ProgressPreference='SilentlyContinue'; $ErrorActionPreference='Stop'; " + text).encode('utf-16le')).decode())
    def ready(self):
        end = time.time() + 600
        while time.time() < end:
            if self.q.poll() is not None: raise RuntimeError(open(self.d + '/qemu.log').read()[-800:])
            try:
                if 'ready' in self.ssh('echo ready', False, 15): break
            except subprocess.TimeoutExpired: pass
            time.sleep(3)
        else: raise RuntimeError('VM did not answer')
        subprocess.run(['scp', *self.vm.SSH, '-P', str(self.ssh_port), HERE + '/peer.py', 'Administrator@127.0.0.1:C:/syncia/'], check=True)
        self.shell("New-NetFirewallRule -DisplayName test-ssh -Direction Inbound -Protocol TCP -LocalPort 22 -Profile Any | Out-Null"); self.address(f'192.168.7.{10 + self.i}')
    def address(self, a):
        self.shell(f"$n=(Get-NetAdapter | ? MacAddress -eq '{self.mac.replace(':', '-').upper()}').ifIndex; Get-NetIPAddress -InterfaceIndex $n -AddressFamily IPv4 -ErrorAction SilentlyContinue | Remove-NetIPAddress -Confirm:$false; New-NetIPAddress -InterfaceIndex $n -IPAddress {a} -PrefixLength 24 | Out-Null")
    def begin(self):
        s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1', 7300 + self.i)); s.listen(1); self.listen(s)
        self.p = subprocess.Popen(['ssh', *self.vm.SSH, '-p', str(self.ssh_port), 'Administrator@127.0.0.1', f"C:\\syncia\\python\\python.exe C:\\syncia\\peer.py {('lower', 'higher')[self.i]} 10.0.2.2:{7300 + self.i} {' '.join(self.plain)}"], stderr=open(self.d + '/peer.log', 'a'))
    def monitor(self, command):
        s = socket.socket(socket.AF_UNIX); s.connect(self.d + '/monitor'); s.settimeout(3); s.recv(4096); s.sendall(command.encode() + b'\n'); time.sleep(.2); s.close()
    def link(self, on): self.monitor(f"set_link wifi {'on' if on else 'off'}")
    def freeze(self, on): self.monitor('stop' if on else 'cont')
    def firewall(self, rule):
        """None: off. False: on, as Windows comes. True: on, with the rules Syncia's setup adds."""
        self.shell("Get-NetFirewallRule -DisplayName syncia -ErrorAction SilentlyContinue | Remove-NetFirewallRule; " + ("".join(f"New-NetFirewallRule -DisplayName syncia -Direction Inbound -Protocol {p} -LocalPort 47653 -Profile Any -RemoteAddress LocalSubnet,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10 -Program C:\\syncia\\python\\python.exe | Out-Null; " for p in ('TCP', 'UDP')) if rule else '') + f"Set-NetFirewallProfile -All -Enabled {'False' if rule is None else 'True'}"); return True
    def kill(self): self.ssh('taskkill /f /im python.exe', False); self.p.wait()
    def end(self): self.q.kill(); self.q.wait(); shutil.rmtree(self.d, ignore_errors=True)

def scenarios(a, b, net):
    """Yields (name, limit in seconds, what happened). a is the lower side."""
    def connected(since, limit): x, y = a.wait(('up', 'replaced'), since, limit), b.wait(('up', 'replaced'), since, limit); return round(max(x[0], y[0]) - since, 1) if x and y else None
    def calm(): net.set(); time.sleep(1); [m.do(do='trigger') for m in (a, b) if not (a.up() and b.up())]; end = time.time() + 30; wait_up(end)
    def wait_up(end):
        while not (a.up() and b.up()) and time.time() < end: time.sleep(.1)
    def lost(since, limit): x, y = a.wait(('down',), since, limit), b.wait(('down',), since, limit); return [round(z[0] - since, 1) if z else None for z in (x, y)]
    def bulk(mb, limit, disturb=lambda: None):
        t = time.monotonic(); a.do(do='bulk', mb=mb); disturb(); s = a.wait(('sent',), t, limit); r = b.wait(('received',), t, 5)
        if not s or not r: return {'finished': False}
        e = s[1]; return {'finished': True, 'same': e['hash'] == r[1]['hash'], 'seconds': e['seconds'], 'mb_s': e['mb_s'], 'urgent ms (median, p95, worst)': e['urgent_ms'], 'mb twice': round(e['twice'] / 1e6, 1)}

    yield 'first contact', 5, lambda: {'after': connected(T0[0], 30)}
    for name, kw in (('good Wi-Fi', {}), ('fast but far', dict(mb_s=60, delay=.04)), ('weak Wi-Fi', dict(mb_s=4, delay=.015, jitter=.03, loss=.005)), ('crowded Wi-Fi', dict(mb_s=10, delay=.01, jitter=.02, loss=.02))):
        def f(kw=kw): calm(); net.set(**kw); return bulk(40 if 'loss' in kw else 200, 240)
        yield f'transfer, {name}', None, f
    def cut(seconds):
        calm(); back = [0]
        def d(): time.sleep(1.5); net.set(on=False); time.sleep(seconds); net.set(); back[0] = time.monotonic()
        t = time.monotonic(); r = bulk(150, 240, d); u = [e for x in (a, b) for tt, e in x.events if tt > t and e['what'] == 'down']
        wait = connected(back[0], 1) if u else 0
        return {**r, 'connection lost': bool(u), 'after': next((round(max(0, x[0] - back[0]), 1) for x in [a.wait(('up',), t, 0)] if x), 0)}
    yield 'cut for 3 s during a transfer', 5, lambda: cut(3)
    yield 'cut for 20 s during a transfer', 8, lambda: cut(20)
    def quiet_cut():
        calm(); t = time.monotonic(); net.set(on=False); d = lost(t, 45); net.set(); back = time.monotonic(); return {'noticed after': d, 'after': connected(back, 330)}
    yield "cut while nothing is being sent", 25, quiet_cut
    def replug():
        calm(); t = time.monotonic(); b.link(False); time.sleep(8); b.link(True); back = time.monotonic(); r = a.wait(('up', 'replaced'), back, 90); s = a.wait(('down',), t, 0); return {'other side lost it': bool(s), 'after': round(r[0] - back, 1) if r else (0 if a.up() and b.up() else None)}
    yield "one laptop's Wi-Fi off for 8 s", 10, replug
    def move(both, **kw):
        calm(); net.set(**kw); t = time.monotonic(); new = '192.168.7.77' if not both else '10.3.4.21'; b.address(new)
        if both: a.address('10.3.4.20')
        t2 = time.monotonic(); r = connected(t, 60); return {'after': None if r is None else round(max(0, r - (t2 - t)), 1)}
    yield 'one address changes', 10, lambda: move(False)
    yield 'both move to another Wi-Fi', 10, lambda: move(True)
    def home(): a.address('192.168.7.10'); b.address('192.168.7.11'); time.sleep(2); calm(); return a.up() and b.up()
    def restart(broadcast, fresh=False):
        assert home(), 'did not come home'; net.set(broadcast=broadcast); b.kill(); time.sleep(1); t = time.monotonic(); b.begin(); r = connected(t, 60); return {'after': r}
    yield 'app restarted on one side', 8, lambda: restart(True)
    yield 'app restarted, broadcasts blocked', 25, lambda: restart(False)
    def freeze():
        calm(); t = time.monotonic(); b.freeze(True); d = a.wait(('down',), t, 45); time.sleep(20); back = time.monotonic(); b.freeze(False); r = a.wait(('up', 'replaced'), back, 60); return {'noticed after': round(d[0] - t, 1) if d else None, 'after': round(r[0] - back, 1) if r else None}
    yield 'one laptop frozen for a while', 10, freeze
    def isolated():
        calm(); net.set(on=False); lost(time.monotonic(), 45); time.sleep(130); net.set(); t = time.monotonic(); r = connected(t, 15); time.sleep(.5)
        if r is None: a.do(do='trigger')
        t2 = time.monotonic(); return {'by itself within 15 s': r is not None, 'after': r if r is not None else connected(t2, 30)}
    yield 'network keeps devices apart for 2 min, then Sync now', 8, isolated
    def wall(rule, both):
        calm()
        if not a.firewall(rule) or both and not b.firewall(rule): return None
        b.kill(); a.kill(); time.sleep(1); t = time.monotonic(); a.begin(); b.begin(); r = connected(t, 40); a.firewall(None); b.firewall(None); return {'after': r}
    yield 'Windows firewall on, no rule, one side', 10, lambda: wall(False, False)
    yield 'Windows firewall on, no rule, both sides', None, lambda: wall(False, True)
    yield "Windows firewall on, setup's rules, both sides", 8, lambda: wall(True, True)

if __name__ == '__main__':
    kind, *rest = sys.argv[1:]; plain = ['plain'] if 'plain' in rest else []; only = ' '.join(x for x in rest if x != 'plain')
    machines = []; bad = 0; T0 = [0]
    try:
        for i in (0, 1): machines.append((Linux if kind == 'linux' else Windows)(i, plain))
        a, b = machines; net = wifi.Wifi([a.port, b.port])
        if kind == 'vm': [m.ready() for m in machines]
        T0[0] = time.monotonic(); a.begin(); b.begin()
        for name, limit, f in scenarios(a, b, net):
            if only and only not in name and name != 'first contact': continue
            at = time.monotonic()
            try: r = f()
            except Exception as e: r = {'error': f'{type(e).__name__}: {e}'}
            if r is None: continue
            ok = 'error' not in r and r.get('finished', True) and r.get('same', True) and (limit is None or r.get('after') is not None and r['after'] <= limit)
            bad += not ok; print('ok ' if ok else 'BAD', f'{name}:', json.dumps(r), flush=True)
            if not ok:
                for m in machines: print('     ', ('lower', 'higher')[m.i], [(round(t - at, 1), e['what'], e.get('why', e.get('addr', ''))) for t, e in m.events if t >= at][-14:])
                if name == 'first contact': break
    finally: [m.end() for m in machines]
    print(f'{bad} bad'); sys.exit(bool(bad))
