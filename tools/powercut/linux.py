#!/usr/bin/env python3
"""Syncia itself on ext4, and the power fails.  Runs as root on any Linux with qemu-storage-daemon, without a VM.

  linux.py <test program> <folder> <seed> <steps> <cuts> [mistake]

The disk is a file, and qemu-storage-daemon records every write and flush to it in order. On it two folders are synced
(`cut_write` in local/tests/two_folders.rs). Then `cut.py` builds the disk as it was at random moments, the kernel repairs
its file system, and `cut_check` looks whether every version that was safe is still there.
`mistake`: one kind of flush that Syncia leaves out (see `flushes!` in that file). That must be found, or a clean result
means nothing."""
import json, os, pathlib, subprocess, sys, time

import cut

HERE = pathlib.Path(__file__).resolve().parent
SIZE, PORT = 256, 7100


def sh(*a, **k): return subprocess.run([str(x) for x in a], check=True, text=True, **k)


class Mounted:
    """A disk image, mounted."""
    def __init__(self, image, at): self.image, self.at = image, at
    def __enter__(self):
        self.at.mkdir(exist_ok=True)
        self.loop = sh('losetup', '-f', '--show', self.image, stdout=subprocess.PIPE).stdout.strip()
        sh('mount', '-t', 'ext4', self.loop, self.at)
        return self.at
    def __exit__(self, *_):
        for again in range(20):
            if subprocess.run(['umount', self.at], stderr=subprocess.DEVNULL).returncode == 0: break
            time.sleep(.2)
        sh('losetup', '-d', self.loop)


def write(program, d, seed, steps):
    (d / 'data').open('wb').truncate(SIZE << 20); (d / 'log').touch(); disk = d / 'disk'; disk.touch()
    q = subprocess.Popen(['qemu-storage-daemon', '--blockdev', f'driver=file,filename={d}/data,node-name=d,discard=unmap', '--blockdev', f'driver=file,filename={d}/log,node-name=l',
                          '--blockdev', 'driver=blklogwrites,file=d,log=l,node-name=w,discard=unmap', '--export', f'type=fuse,id=e,node-name=w,mountpoint={disk},writable=on'])
    listen = None
    try:
        while disk.stat().st_size != SIZE << 20:
            assert q.poll() is None, 'qemu-storage-daemon ended'
            time.sleep(.1)
        sh('mkfs.ext4', '-q', '-F', disk)
        with Mounted(disk, d / 'mnt') as at:
            listen = subprocess.Popen([sys.executable, HERE / 'cut.py', 'listen', str(PORT), d / 'log', d / 'acks.json']); time.sleep(1)
            r = subprocess.run([program, '--ignored', '--exact', 'cut_write', '--nocapture'], capture_output=True, text=True,
                               env={**os.environ, 'CUT_DIR': str(at), 'CUT_SEED': seed, 'CUT_STEPS': steps, 'CUT_HOST': f'127.0.0.1:{PORT}'})
            assert r.returncode == 0, r.stdout[-2000:] + r.stderr[-2000:]
            listen.wait(30)
    finally:
        q.terminate(); q.wait()
        if listen: listen.kill()


def same(d):
    """Whether the record gives the disk. (With several writes at the same time, QEMU's FUSE export mixes them up: so without direct I/O.)"""
    disk = bytearray(SIZE << 20)
    with open(d / 'log', 'rb') as log:
        for _, at, count, flags, data in cut.entries(d / 'log'):
            log.seek(data); disk[at:at + count] = bytes(count) if flags & cut.DISCARD else b'' if flags & cut.FLUSH else log.read(count)
    return disk == (d / 'data').read_bytes()


def main(program, d, seed, steps, cuts, mistake=''):
    d = pathlib.Path(d).resolve(); d.mkdir(); start = time.time()
    if mistake: os.environ['CUT_MISTAKE'] = mistake
    write(program, d, seed, steps)
    assert same(d), 'the record of the writes is not what is on the disk'
    sh(sys.executable, HERE / 'cut.py', 'images', d / 'log', d / 'acks.json', SIZE, d / 'img', cuts, seed)
    plan, bad, held = json.load(open(d / 'img/plan.json')), 0, 0
    for k, x in enumerate(plan):
        try:
            with Mounted(x['image'], d / 'mnt') as at:
                r = subprocess.run([program, '--ignored', '--exact', 'cut_check', '--nocapture'], capture_output=True, text=True,
                                   env={**os.environ, 'CUT_DIR': str(at), 'CUT_ACKED': str(x['acked']), 'CUT_ACKS': str(d / 'acks.json')})
            j = next((json.loads(l[l.index('{'):]) for l in r.stdout.splitlines() if '"acked"' in l), {'ok': False, 'bad': [(r.stdout + r.stderr)[-800:]]})
        except subprocess.CalledProcessError as e: j = {'ok': False, 'bad': [str(e)]}
        held += j.get('held', 0)
        if not j['ok']: bad += 1; print(f"BAD cut {k}, after report {x['acked']}, partial {x['partial']}: {j['bad'][:3]}", flush=True)
        if j['ok']: os.remove(x['image'])
    print(f'{len(plan)} power cuts, {bad} went wrong; {held} versions looked for; {time.time() - start:.0f} s')
    return (bad == 0) if mistake else (bad != 0)


if __name__ == '__main__':
    if len(sys.argv) < 6: sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
