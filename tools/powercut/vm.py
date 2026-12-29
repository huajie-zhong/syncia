#!/usr/bin/env python3
"""The Windows test VM.  Runs as root in the WSL distribution syncia-test.

  vm.py install <windows.iso> <python-embed.zip>   unattended install, about 20 minutes
  vm.py run <name> <seed> <batches> [variant]      write batches while every disk write is recorded
  vm.py cuts <name> <count>                        build disks as they were at random cuts, let Windows recover them
  vm.py again <name> <count> <first images> [variant]  recover some of those disks, cut the power again meanwhile, then check
  vm.py look <name> <count> <image>                show what recovery found on one of those disks
  vm.py pieces <name> <count> <image>              lose each unflushed write of that cut on its own

Variant `syncia` runs Syncia itself instead of crash.py: two folders on the recorded disk, by `cut_write` and `cut_check` in
local/tests/two_folders.rs. EXE names that test program, built for Windows. `syncia:<flush>` leaves out one kind of flush.

DISK=sata (default) or scsi chooses the recorded disk of `run`.
Everything stays in /vm. The VM listens only on this machine.
"""
import collections, json, os, secrets, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__)); VM = os.environ.get('VMDIR', '/vm'); SIZE = 512
SSH = ['-i', VM + '/key', '-o', 'StrictHostKeyChecking=no', '-o', 'UserKnownHostsFile=/dev/null', '-o', 'LogLevel=ERROR', '-o', 'ConnectTimeout=5']
OVMF = '/usr/share/OVMF/OVMF_CODE_4M.fd'
DISKS = {'sata': ['-device', 'ide-hd,drive=w,bus=ide.1,write-cache=on'],                      # Windows sends it no FUA: harsher than a real disk
         'scsi': ['-device', 'mptsas1068,id=s', '-device', 'scsi-hd,drive=w,bus=s.0,dpofua=on,write-cache=on']}   # QEMU flushes everything at each FUA write: milder

def sh(*a, **k): return subprocess.run(a, check=True, **k)
def ssh(command, check=True, timeout=1800):
    r = subprocess.run(['ssh', *SSH, '-p', '2222', 'Administrator@127.0.0.1', command], capture_output=True, text=True, timeout=timeout)
    if check and r.returncode: raise RuntimeError(f'{command}: {r.returncode}\n{r.stdout[-2000:]}{r.stderr[-2000:]}')
    return r.stdout
def copy(*files):
    ssh('attrib -R C:\\syncia\\*.*')                             # files from the config disc arrive read-only
    sh('scp', *SSH, '-P', '2222', *files, 'Administrator@127.0.0.1:C:/syncia/')

def copy_test(variant):
    if variant.startswith('syncia'): shutil.copy(os.environ['EXE'], VM + '/cut.exe'); copy(VM + '/cut.exe')

def start(system, *more, memory=3072):                         # cache=none: do not fill the laptop's memory with file cache
    return subprocess.Popen(['qemu-system-x86_64', '-machine', 'q35,accel=' + os.environ.get('ACCEL', 'kvm'), '-cpu', os.environ.get('CPU', 'host'), '-smp', '4', '-m', str(memory),
        '-drive', f'if=pflash,format=raw,readonly=on,file={OVMF}', '-drive', f'if=pflash,format=raw,file={VM}/vars.fd',
        '-drive', f'if=none,id=sys,file={system},format=qcow2,discard=unmap,cache=none', '-device', 'ide-hd,drive=sys,bus=ide.0,bootindex=1',
        '-netdev', 'user,id=n,hostfwd=tcp:127.0.0.1:2222-:22', '-device', 'e1000e,netdev=n',
        '-display', 'none', '-vga', 'std', '-monitor', f'unix:{VM}/monitor,server,nowait', *more], stdout=open(VM + '/qemu.log', 'w'), stderr=subprocess.STDOUT)
def monitor(command):
    import socket
    s = socket.socket(socket.AF_UNIX); s.connect(VM + '/monitor'); s.settimeout(3); s.recv(4096); s.sendall(command.encode() + b'\n'); time.sleep(.3); s.close()
def wait_ssh(q, minutes):
    end = time.time() + minutes * 60
    while time.time() < end:
        if q.poll() is not None: raise RuntimeError('VM ended: ' + open(VM + '/qemu.log').read()[-1500:])
        try:
            if 'ready' in ssh('echo ready', check=False, timeout=15): return
        except subprocess.TimeoutExpired: pass
        time.sleep(3)
    monitor(f'screendump {VM}/screen.ppm'); raise RuntimeError(f'VM did not answer; its screen is in {VM}/screen.ppm')
def stop(q):
    ssh('shutdown /s /t 0', check=False)
    try: q.wait(180)
    except subprocess.TimeoutExpired: q.kill(); q.wait()

def install(iso, python):
    os.makedirs(VM + '/config', exist_ok=True); os.chmod(VM, 0o700)
    if not os.path.exists(VM + '/key'): sh('ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', VM + '/key')
    text = open(HERE + '/autounattend.xml').read().replace('@PASSWORD@', secrets.token_urlsafe(18) + 'aA1!')
    open(VM + '/config/autounattend.xml', 'w').write(text)
    for f in ('setup.ps1', 'disks.ps1', 'crash.py'): shutil.copy(f'{HERE}/{f}', VM + '/config')
    shutil.copy(VM + '/key.pub', VM + '/config'); shutil.copy(python, VM + '/config/python.zip')
    sh('genisoimage', '-quiet', '-J', '-r', '-V', 'CONFIG', '-o', VM + '/config.iso', VM + '/config')
    shutil.copy('/usr/share/OVMF/OVMF_VARS_4M.fd', VM + '/vars.fd'); sh('qemu-img', 'create', '-q', '-f', 'qcow2', VM + '/windows.qcow2', '40G')
    q = start(VM + '/windows.qcow2', '-drive', f'if=none,id=cd,media=cdrom,readonly=on,cache=none,file={iso}', '-device', 'ide-cd,drive=cd,bus=ide.1,bootindex=0',
              '-drive', f'if=none,id=cfg,media=cdrom,readonly=on,file={VM}/config.iso', '-device', 'ide-cd,drive=cfg,bus=ide.2')
    try:
        for _ in range(25):                                    # "Press any key to boot from CD"
            time.sleep(1)
            try: monitor('sendkey ret')
            except OSError: pass
        wait_ssh(q, 60); print(ssh('ver')); print(ssh('type C:\\syncia\\setup.log'))
    except Exception: q.kill(); raise
    stop(q); os.remove(VM + '/config.iso'); shutil.rmtree(VM + '/config'); print('installed')

def overlay():
    if os.path.exists(VM + '/run.qcow2'): os.remove(VM + '/run.qcow2')
    sh('qemu-img', 'create', '-q', '-f', 'qcow2', '-b', VM + '/windows.qcow2', '-F', 'qcow2', VM + '/run.qcow2'); return VM + '/run.qcow2'

def run(name, seed, batches, variant=''):
    d = f'{VM}/{name}'; shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
    open(d + '/data', 'wb').truncate(SIZE << 20); open(d + '/log', 'wb').close()
    q = start(overlay(), '-blockdev', f'driver=file,filename={d}/data,node-name=d,discard=unmap', '-blockdev', f'driver=file,filename={d}/log,node-name=l',
              '-blockdev', 'driver=blklogwrites,file=d,log=l,node-name=w,discard=unmap', *DISKS[os.environ.get('DISK', 'sata')])
    l = None
    try:
        wait_ssh(q, 10); copy(HERE + '/crash.py', HERE + '/disks.ps1'); print(ssh('powershell -NoProfile -File C:\\syncia\\disks.ps1 new'))
        l = subprocess.Popen([sys.executable, HERE + '/cut.py', 'listen', '7100', d + '/log', d + '/acks.json']); time.sleep(1); t = time.time()
        copy_test(variant)
        if variant.startswith('syncia'): print(ssh(f'powershell -NoProfile -File C:\\syncia\\disks.ps1 write {seed} {batches} {variant} 10.0.2.2:7100')[-600:])
        else: ssh(f'C:\\syncia\\python\\python.exe C:\\syncia\\crash.py run T:/ {seed} {batches} 10.0.2.2:7100 {variant}')
        l.wait(30)
        print(f'{batches} batches in {time.time() - t:.0f} s')
    finally:
        q.kill(); q.wait()
        if l: l.kill()
    json.dump({'seed': seed, 'batches': batches, 'variant': variant}, open(d + '/run.json', 'w'))

def look(name, count, k):
    d = f'{VM}/{name}'; r = json.load(open(d + '/run.json')); shutil.rmtree(d + '/img', ignore_errors=True)
    sh(sys.executable, HERE + '/cut.py', 'images', d + '/log', d + '/acks.json', str(SIZE), d + '/img', str(count), str(r['seed']))
    x = json.load(open(d + '/img/plan.json'))[k]; print(x); shutil.copy(x['image'], d + f'/look{k}.img')
    q = start(overlay(), '-drive', f"if=none,id=c,file={x['image']},format=raw,cache=none", '-device', 'nvme,drive=c,serial=look')
    try:
        wait_ssh(q, 10); copy(HERE + '/crash.py', HERE + '/look.py', HERE + '/disks.ps1', d + '/img/plan.json')
        print(ssh(f"powershell -NoProfile -File C:\\syncia\\disks.ps1 look {r['seed']} {r['batches']} {r['variant']}"))
    finally: q.kill(); q.wait()

def again(name, count, first, variant=None):
    d = f'{VM}/{name}'; r = json.load(open(d + '/run.json')); variant = r['variant'] if variant is None else variant; sums = collections.Counter(); shutil.rmtree(d + '/one', ignore_errors=True)
    sh(sys.executable, HERE + '/cut.py', 'images', d + '/log', d + '/acks.json', str(SIZE), d + '/one', str(first), str(r['seed'] + 5000)); plan = json.load(open(d + '/one/plan.json'))
    for k, x in enumerate(plan):
        e = f'{VM}/{name}-again'; shutil.rmtree(e, ignore_errors=True); os.makedirs(e); shutil.copy(x['image'], e + '/data'); open(e + '/log', 'wb').close()
        q = start(overlay(), '-blockdev', f'driver=file,filename={e}/data,node-name=d,discard=unmap', '-blockdev', f'driver=file,filename={e}/log,node-name=l',
                  '-blockdev', 'driver=blklogwrites,file=d,log=l,node-name=w,discard=unmap', *DISKS[os.environ.get('DISK', 'sata')])
        try:
            wait_ssh(q, 10); copy(HERE + '/crash.py', HERE + '/disks.ps1', d + '/one/plan.json')
            l = subprocess.Popen([sys.executable, HERE + '/cut.py', 'listen', '7100', e + '/log', e + '/acks.json']); time.sleep(1)
            out = ssh(f"powershell -NoProfile -File C:\\syncia\\disks.ps1 recover {r['seed']} {r['batches']} 10.0.2.2:7100 {variant}")
            try: l.wait(20)
            except subprocess.TimeoutExpired: l.kill(); l.wait(); print(f'first image {k} did not finish recovery: {out[-600:]}'); continue
        finally: q.kill(); q.wait()
        print(f"first image {k}, acked {x['acked']}:", out.strip()[-200:]); json.dump({**r, 'variant': variant}, open(e + '/run.json', 'w'))
        sums += cuts(f'{name}-again', count, first=(x['image'], x['acked'])); print('so far', dict(sums), flush=True); os.remove(x['image'])

def cuts(name, count, each=12, only=None, first=None):
    d = f'{VM}/{name}'; r = json.load(open(d + '/run.json')); total = collections.Counter(); user = collections.Counter(); bad = []
    shutil.rmtree(d + '/img', ignore_errors=True)
    sh(sys.executable, HERE + '/cut.py', 'images' if only is None else 'pieces', d + '/log', d + '/acks.json', str(SIZE), d + '/img', str(count), str(r['seed']), *([] if only is None else [str(only)]), *(map(str, first) if first else [])); plan = json.load(open(d + '/img/plan.json'))
    for at in range(0, len(plan), each):
        part = plan[at:at + each]; disks = []
        for i, x in enumerate(part): disks += ['-drive', f"if=none,id=c{i},file={x['image']},format=raw,cache=none", '-device', f'nvme,drive=c{i},serial=cut{at + i}']
        q = start(overlay(), *disks)
        try:
            wait_ssh(q, 10); copy(HERE + '/crash.py', HERE + '/disks.ps1', d + '/img/plan.json', d + '/acks.json'); copy_test(r['variant'])
            out = ssh(f"powershell -NoProfile -File C:\\syncia\\disks.ps1 check {r['seed']} {r['batches']} {r['variant']}")
        finally: q.kill(); q.wait()
        seen = 0
        for line in out.splitlines():
            if not line.startswith('RESULT '): continue
            _, k, text = line.split(' ', 2); seen += 1
            try: j = json.loads(text)
            except ValueError: j = {'ok': False, 'bad': [text[:400]]}
            total['ok' if j['ok'] else 'BAD'] += 1; user.update(j.get('user', {}))
            for f in ('packs', 'repaired', 'released', 'invalid', 'undone', 'folders', 'stopped', 'asked', 'held'): total[f] += j.get(f, 0)
            if only is not None: print('  lost:', plan[int(k)]['partial'], '->', 'ok' if j['ok'] else 'BAD', 'packs', j.get('packs'), 'invalid', j.get('invalid'), 'at', j.get('at'))
            if j.get('stuck'): print('  stopped, disk damaged at', j['stuck'], 'image', k)
            if not j['ok']: bad.append((int(k), plan[int(k)]['acked'], plan[int(k)]['partial'], j['bad'][:2]))
        if seen != len(part): print(f'only {seen} of {len(part)} disks answered:\n{out[-1500:]}')
        print(f'{at + len(part)}/{len(plan)}', dict(total), flush=True)
        for x in part: os.remove(x['image'])
    print('variant', r['variant'] or 'correct', dict(total)); print('files of other programs that came back wrong:', dict(user))
    for b in bad[:8]: print('  BAD', b)
    return total

if __name__ == '__main__':
    kind, *a = sys.argv[1:]
    if kind == 'install': install(*a)
    elif kind == 'run': run(a[0], int(a[1]), int(a[2]), *a[3:])
    elif kind == 'cuts': cuts(a[0], int(a[1]))
    elif kind == 'again': again(a[0], int(a[1]), int(a[2]), *a[3:])
    elif kind == 'look': look(a[0], int(a[1]), int(a[2]))
    elif kind == 'pieces': cuts(a[0], int(a[1]), only=int(a[2]))
    else: sys.exit(__doc__)
