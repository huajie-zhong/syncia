"""One laptop of the test: runs Syncia and plays the person at work.   agent.py <host:port> <number> <program> <folder>

The host decides; this reports each save before and after it, so that the host knows what must survive.
"""
import json, os, queue, random, shutil, socket, subprocess, sys, threading, time, zlib

sys.path += [os.path.dirname(os.path.abspath(__file__)), os.path.dirname(os.path.abspath(__file__)) + '/../compare']
from compare import cost

host, me, exe, top = sys.argv[1], sys.argv[2], sys.argv[3], os.path.abspath(sys.argv[4])
root, env = top + '/Work', dict(os.environ, SYNCIA_HOME=top + '/home'); os.makedirs(root, exist_ok=True)
h, p = host.rsplit(':', 1); wire = socket.create_connection((h, int(p))); lines = wire.makefile('r', encoding='utf-8'); lock = threading.Lock(); acks = queue.Queue()
busy = threading.Event(); idle = threading.Lock(); program = None; rng = random.Random()

def send(**x):
    with lock: wire.sendall((json.dumps(x) + '\n').encode())
def full(token): return (token + ' ' * [0, 50, 900, 20000, 300000][zlib.crc32(token.encode()) % 5] + '.').encode()
def token(body):
    t = body[:40].split(b' ')[0].split(b'.')[0].decode('latin1'); return t if full(t) == body else f'damaged {len(body)} {t[:20]!r}'
def read(at):
    for _ in range(100):
        try:
            with open(at, 'rb') as f: return token(f.read())
        except FileNotFoundError: return None
        except PermissionError: time.sleep(.02)                  # Syncia puts a new version there right now
def tree(top): return {os.path.relpath(os.path.join(d, f), top).replace('\\', '/'): read(os.path.join(d, f)) for d, _, fs in os.walk(top) for f in fs}

def one(n):
    path = f'{rng.randrange(4)}/{rng.randrange(8)}.txt'; at = f'{root}/{path}'; kind = rng.randrange(8); new = f'{me}-{n}'
    send(ev='over', token=read(at)); acks.get()
    if kind == 0:
        if os.path.exists(at): os.remove(at)
        return
    os.makedirs(os.path.dirname(at), exist_ok=True)
    where = at if kind < 5 else at + '.tmp~'                         # programs write in place, or beside and then rename
    try:
        with open(where, 'wb') as f: f.write(full(new)); f.flush(); os.fsync(f.fileno())
    except OSError as e:
        if e.errno == 28: os.remove(where)                       # the disk is full: programs do not leave half a file
        raise
    if where != at:
        send(ev='over', token=read(at)); acks.get(); os.replace(where, at)
    send(ev='saved', token=new); acks.get()
def work():
    n = time.time_ns() // 1000
    while True:
        busy.wait(); time.sleep(rng.random() ** 3)
        with idle:
            if busy.is_set():
                n += 1
                try: one(n)
                except OSError as e:
                    if e.errno not in (2, 13, 22, 28): raise             # another program has it: a person would try again
threading.Thread(target=work, daemon=True).start()

send(ev='hello', me=int(me))
for line in lines:
    x = json.loads(line); do = x['do']
    if do == 'ack': acks.put(1); continue
    out = None
    if do == 'start' and (program is None or program.poll() is not None): program = subprocess.Popen([exe, 'run'], env=env, stdout=open(top + '/log', 'a'), stderr=subprocess.STDOUT)
    if do == 'kill' and program: program.kill(); program.wait(); program = None
    if do == 'go': busy.set()
    if do == 'pause':
        busy.clear()
        threading.Thread(target=lambda: (idle.acquire(), idle.release(), send(ev='out', out=None)), daemon=True).start(); continue
    if do == 'say':
        r = subprocess.run([exe, *x['args']], env=env, capture_output=True, text=True); out = [r.returncode, r.stdout + r.stderr]
    if do == 'show':                                                 # `pair` waits for the other laptop: the code comes at once
        q = subprocess.Popen([exe, *x['args']], env=env, stdout=subprocess.PIPE, text=True); out = q.stdout.readline()
    if do == 'put':
        for i in range(x['files']):
            at = f'{root}/many/{i % 50}/{i}'; os.makedirs(os.path.dirname(at), exist_ok=True); open(at, 'wb').write(full(f'many-{i}'))
    if do == 'cpu': out = cost(program.pid)[0]
    # The person stops working for these; `pause` came before.
    if do == 'away': os.rename(root, root + '.away'); time.sleep(x['seconds']); os.rename(root + '.away', root)
    if do == 'side':                                                 # Syncia's own folder is removed, and with it history
        here = set(tree(root).values())
        for d in ('history', 'work'):
            for t in tree(f'{top}/.syncia/Work/{d}').values():
                if t not in here: send(ev='drop', token=t)
        shutil.rmtree(top + '/.syncia', ignore_errors=True)
    if do in ('wipe', 'most'):
        for path, t in tree(root).items():
            if do == 'wipe' or rng.random() < .97: send(ev='drop', token=t); os.remove(f'{root}/{path}')
        if do == 'wipe': shutil.rmtree(root, ignore_errors=True)
    if do == 'count': out = sum(len(f) for _, _, f in os.walk(root + '/many'))
    if do == 'dump':
        side = f'{top}/.syncia/Work'; out = {'files': tree(root), 'kept': [t for d in ('history', 'work') for t in tree(f'{side}/{d}').values()], 'log': open(top + '/log').read()[-1500:]}
    send(ev='out', out=out)
