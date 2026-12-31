#!/usr/bin/env python3
"""Two laptops as Syncia meets them: both save files all the time, while the connection drops, programs die, the
laptops sleep and lose power. Each time it is quiet again, both must hold the same and no saved version may be gone.

  two.py local <syncia> [seconds] [seed]        two copies on this Linux machine. TMPDIR on a small disk also fills it
  two.py vm <syncia.exe> [seconds] [seed]       two Windows machines on one network, made by ../powercut/vm.py; run as root in /vm's WSL
KINDS="side kill" allows only these disturbances.
"""
import collections, json, os, queue, random, shutil, signal, socket, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE + '/../powercut')

class Laptop:
    """What the host knows of one laptop."""
    def __init__(self, i): self.i, self.must, self.out, self.wire = i, set(), queue.Queue(), None; self.here = threading.Event(); people[i] = self
    def listen(self, wire, lines):
        self.wire = wire; self.out = out = queue.Queue(); self.here.set()
        try:
            for line in lines:
                x = json.loads(line)
                if x['ev'] in ('over', 'drop'): self.must.discard(x['token'])
                if x['ev'] == 'saved': self.must.add(x['token']); saves[0] += 1
                if x['ev'] == 'out': out.put(x['out'])
                elif x['ev'] != 'drop': self.tell('ack')
        except (OSError, ValueError): pass
    def tell(self, do, **x):
        try: self.wire.sendall((json.dumps(dict(x, do=do)) + '\n').encode())
        except OSError: pass
    def ask(self, do, limit=120, **x): self.tell(do, **x); return self.out.get(timeout=limit)
    def quiet(self, do, **x): self.ask('pause'); self.ask(do, **x); self.ask('go')
    def away(self, seconds): self.quiet('away', seconds=min(seconds, 12))     # the folder is renamed and comes back
    def most(self, _): self.quiet('most')                                 # nearly all files are deleted
    def side(self, _): self.quiet('side')
    def wipe(self, seconds):                                              # the folder is removed; later a person connects the new one
        other = laptops[1 - self.i]; other.ask('pause'); self.ask('pause'); time.sleep(4); had = other.ask('dump')['files']      # what is on its way arrives first
        self.ask('wipe'); time.sleep(3 + min(seconds, 12)); error = self.say('status')[1]
        for _ in range(15):                                               # another error may have come first: it looks again after 10 s
            if 'is not there' in error: break
            time.sleep(1); error = self.say('status')[1]
        gone = set(had) - set(other.ask('dump')['files']); other.ask('go')
        if gone: problems.append(f'laptop {self.i} lost its folder, and {len(gone)} of {len(had)} files are gone from the other')
        if 'is not there' not in error: problems.append(f'laptop {self.i} has no folder and says: {error}')
        self.ask('kill'); self.say('remove', 'Work'); self.say('add', 'Work', self.root); self.ask('start'); self.ask('go')
    def say(self, *args): return self.ask('say', args=args)

class Local(Laptop):
    kinds = ['kill', 'sleep', 'away', 'wipe', 'most', 'side', 'full']; host = '127.0.0.1'
    def __init__(self, i, exe): super().__init__(i); self.exe, self.top = exe, f'{TOP}/{i}'; self.address = '127.0.0.1'; self.port = 47311 + i + 10 * int(os.environ.get('PORTS', 0)); self.root = self.top + '/Work'; self.agent()
    def agent(self):
        self.here.clear(); wrap = f'{TOP}/run{self.i}'; open(wrap, 'w').write(f'#!/bin/sh\n[ "$1" = run ] && set -- run --port {self.port}\nexec {self.exe} "$@"\n'); os.chmod(wrap, 0o700)
        self.p = subprocess.Popen([sys.executable, HERE + '/agent.py', f'127.0.0.1:{port}', str(self.i), wrap, self.top]); self.here.wait(20)
    def sleep(self, seconds):
        pid = [int(p) for p in os.listdir('/proc') if p.isdigit() and self.child(p)]
        for p in pid: os.kill(p, signal.SIGSTOP)
        time.sleep(seconds)
        for p in pid: os.kill(p, signal.SIGCONT)
    def full(self, seconds):                                              # only if TMPDIR is a small disk
        if shutil.disk_usage(TOP).total > 1 << 30: return
        with open(TOP + '/filler', 'wb', buffering=0) as f:
            try:
                while f.write(bytes(1 << 16)): pass
            except OSError: pass
            time.sleep(seconds)
        os.remove(TOP + '/filler')
    def child(self, p):
        try: return int(open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split()[1]) == self.p.pid
        except OSError: return False
    def end(self): self.tell('kill'); time.sleep(.5); self.p.kill(); self.p.wait()

class Machine(Laptop):
    kinds = ['kill', 'sleep', 'net', 'net', 'power', 'away', 'wipe', 'most', 'side']; host = '10.0.2.2'
    def __init__(self, i, exe):
        super().__init__(i); self.dir = f'{vm.VM}/two{i}'; self.address = f'10.9.0.{i + 1}'; self.port = 47653; self.root = 'C:/two/Work'; shutil.rmtree(self.dir, ignore_errors=True); os.makedirs(self.dir)
        shutil.copy(vm.VM + '/vars.fd', self.dir + '/vars.fd'); vm.sh('qemu-img', 'create', '-q', '-f', 'qcow2', '-b', vm.VM + '/windows.qcow2', '-F', 'qcow2', self.dir + '/disk.qcow2')
        self.boot(); self.ssh('attrib -R C:\\syncia\\*.*'); vm.sh('scp', *vm.SSH, '-P', str(2230 + i), exe, HERE + '/agent.py', HERE + '/../compare/compare.py', 'Administrator@127.0.0.1:C:/syncia/')
        if os.path.basename(exe) != 'syncia.exe': raise SystemExit('the program must be named syncia.exe')
        self.ssh(f"powershell -NoProfile -Command \"$a = Get-NetAdapter | Where-Object MacAddress -eq '52-54-00-09-00-0{i + 1}'; New-NetIPAddress -InterfaceIndex $a.ifIndex -IPAddress {self.address} -PrefixLength 24 | Out-Null\""); self.ssh('C:\\syncia\\syncia.exe setup'); self.agent()
    def boot(self):
        self.q = subprocess.Popen(['qemu-system-x86_64', '-machine', 'q35,accel=kvm', '-cpu', 'host', '-smp', '2', '-m', '1536', '-drive', f'if=pflash,format=raw,readonly=on,file={vm.OVMF}', '-drive', f'if=pflash,format=raw,file={self.dir}/vars.fd',
            '-drive', f'if=none,id=sys,file={self.dir}/disk.qcow2,format=qcow2,discard=unmap,cache=none', '-device', 'ide-hd,drive=sys,bus=ide.0,bootindex=1',
            '-netdev', f'user,id=n,hostfwd=tcp:127.0.0.1:{2230 + self.i}-:22', '-device', 'e1000e,netdev=n,mac=52:54:00:08:00:0' + str(self.i + 1),
            '-netdev', 'socket,id=lan,mcast=230.0.0.9:12390,localaddr=127.0.0.1', '-device', f'e1000e,id=wifi,netdev=lan,mac=52:54:00:09:00:0{self.i + 1}',
            '-display', 'none', '-vga', 'std', '-monitor', f'unix:{self.dir}/monitor,server,nowait'], stdout=open(self.dir + '/qemu.log', 'w'), stderr=subprocess.STDOUT)
        end = time.time() + 600
        while time.time() < end:
            if self.q.poll() is not None: raise RuntimeError(open(self.dir + '/qemu.log').read()[-800:])
            try:
                if 'ready' in self.ssh('echo ready', False, 15): return
            except subprocess.TimeoutExpired: pass
            time.sleep(2)
        raise RuntimeError('Windows did not answer')
    def ssh(self, command, check=True, limit=300):
        r = subprocess.run(['ssh', *vm.SSH, '-p', str(2230 + self.i), 'Administrator@127.0.0.1', command], capture_output=True, text=True, timeout=limit)
        if check and r.returncode: raise RuntimeError(f'{command}\n{r.stdout[-800:]}{r.stderr[-800:]}')
        return r.stdout
    def agent(self):
        self.here.clear(); command = f'C:\\syncia\\python\\python.exe C:\\syncia\\agent.py {self.host}:{port} {self.i} C:\\syncia\\syncia.exe C:\\two'
        self.p = subprocess.Popen(['ssh', *vm.SSH, '-p', str(2230 + self.i), 'Administrator@127.0.0.1', command]); assert self.here.wait(60), 'no agent'
    def monitor(self, command):
        s = socket.socket(socket.AF_UNIX); s.connect(self.dir + '/monitor'); s.settimeout(3); s.recv(4096); s.sendall(command.encode() + b'\n'); time.sleep(.2); s.close()
    def sleep(self, seconds): self.monitor('stop'); time.sleep(seconds); self.monitor('cont')
    def net(self, seconds): self.monitor('set_link wifi off'); time.sleep(seconds); self.monitor('set_link wifi on')
    def power(self, seconds): self.q.kill(); self.q.wait(); self.p.wait(); time.sleep(seconds / 4); self.boot(); self.agent(); self.tell('start'); self.out.get(timeout=60); self.tell('go'); self.out.get(timeout=60)
    def end(self): self.q.kill(); self.q.wait()

def settle(laptops):
    """Quiet, every question answered, and then everything compared."""
    for l in laptops: l.ask('pause')
    for l in laptops: l.ask('start')
    t = time.time(); asked = 0; slow = iter([30, 90, 150, 1e9]); tell = next(slow)
    while True:
        code, text = laptops[0].say('status')
        if time.time() - t > tell: print(f'   not quiet after {tell} s:', text, laptops[1].say('status')[1]); tell = next(slow)
        if code != 11: code, text = laptops[0].say('now')
        if code == 0: break
        if code == 13: laptops[0].say('answer', '1', rng.choice(['here', 'there'])); asked += 1
        else: time.sleep(.3)
        if time.time() - t > 180: print(text, laptops[1].say('status')[1], *(l.ask('dump')['log'] for l in laptops)); return False
    dumps = [l.ask('dump') for l in laptops]; bad = list(problems)
    for _ in range(5):                                                    # what landed is made durable 3 s after the last round, once
        before = [l.ask('cpu') for l in laptops]; time.sleep(2); used = [l.ask('cpu') - b for l, b in zip(laptops, before)]
        if max(used) <= .2: break
        print('   CPU time in 2 s', used)
    else: bad.append(('CPU time in 2 s without changes', used))
    if dumps[0]['files'] != dumps[1]['files']: bad.append(('different', [sorted(set(a['files'].items()) - set(b['files'].items()))[:4] for a, b in (dumps, dumps[::-1])]))
    for l, d in zip(laptops, dumps):
        there = {*d['files'].values(), *d['kept']}; lost = l.must - there
        if lost: bad.append((f'gone from laptop {l.i}', sorted(lost)[:4], 'still on the other', [x in {*dumps[1 - l.i]['files'].values(), *dumps[1 - l.i]['kept']} for x in sorted(lost)[:4]]))
        bad += [(f'laptop {l.i}', p, t) for p, t in d['files'].items() if t and t.startswith('damaged')]
    print(f'quiet after {time.time() - t:5.1f} s, {asked} questions, {saves[0]} saves, {sum(len(l.must) for l in laptops)} versions looked for, {dict(done)}', 'BAD' if bad else 'ok', flush=True)
    for b in bad: print('  ', b)
    if bad: print(*(d['log'] for d in dumps))
    return not bad

def main(kind, exe, seconds='60', seed='1'):
    global TOP, port, vm, rng, laptops
    rng = random.Random(int(seed)); s = socket.socket(); s.bind(('127.0.0.1', 0)); s.listen(4); port = s.getsockname()[1]
    TOP = tempfile.mkdtemp(prefix='two-') if kind == 'local' else None
    if kind == 'vm': import vm
    def accept():
        while True:
            wire, _ = s.accept(); lines = wire.makefile('r', encoding='utf-8')
            threading.Thread(target=people[json.loads(lines.readline())['me']].listen, args=(wire, lines), daemon=True).start()
    threading.Thread(target=accept, daemon=True).start(); make = Local if kind == 'local' else Machine
    pairing = 47001 + int(os.environ.get('PORTS', 0))
    try:
        ts = [threading.Thread(target=make, args=(i, os.path.abspath(exe))) for i in (0, 1)]; [t.start() for t in ts]; [t.join() for t in ts]
        laptops = [people[0], people[1]]; assert all(l.here.is_set() for l in laptops)
        code = laptops[0].ask('show', args=['pair', '--port', str(pairing)]).split()[-1]; at = [f'{laptops[0].address}:{pairing}'] if kind == 'local' else []
        print(laptops[1].say('pair', code, *at)[1].strip())            # on the network of the machines it finds the other by itself
        for l in laptops:
            if kind == 'local': print(l.say('at', f'127.0.0.1:{laptops[1 - l.i].port}')[1].strip())
            print(l.say('add', 'Work', l.root)[1].strip())
        laptops[0].ask('put', files=3000); t = time.time()
        for l in laptops: l.ask('start')
        while laptops[1].ask('count') < 3000 and time.time() - t < 170: time.sleep(.2)
        print(f'3,000 files in {time.time() - t:.1f} s', flush=True)
        ok = settle(laptops); end = time.time() + float(seconds)
        while ok and time.time() < end:
            for l in laptops: l.ask('go')
            for _ in range(rng.randrange(1, 5)):
                time.sleep(rng.random() * 6); l = rng.choice(laptops); what = rng.choice(os.environ['KINDS'].split() if 'KINDS' in os.environ else l.kinds); done[what] += 1
                if what == 'kill': l.ask('kill'); time.sleep(rng.random() * 2); l.ask('start')
                else: getattr(l, what)(rng.random() ** 2 * 40 if kind == 'vm' else rng.random() * 3)
            ok = settle(laptops)
        return 0 if ok else 1
    finally:
        for l in people.values():
            try: l.end()
            except Exception as e: print(e)
        if TOP: shutil.rmtree(TOP, ignore_errors=True)

problems, laptops = [], []
saves, done, people = [0], collections.Counter(), {}
if __name__ == '__main__': sys.exit(main(*sys.argv[1:]) if len(sys.argv) > 2 else __doc__)
