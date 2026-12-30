#!/usr/bin/env python3
"""Mistakes put into the code that is proved with Verus, one at a time. The proof must fail for each.
broken.py VERIFY...: the command that runs the proof, in `verify/proof/local` or `verify/proof/app`."""
import os, pathlib, shutil, subprocess, sys, tempfile

top = pathlib.Path(__file__).resolve().parents[2]
LINUX = 'local/src/files/linux.rs'
FRAMES = 'app/src/frames.rs'
#: What it is, the file, the code, and what stands there instead.
MISTAKES = [
    ('a version written by an earlier run was lost: only what this run wrote is flushed after a move (30 December)', LINUX,
     '                self.files.drop(from);\n                tree.files.add(to);', '                if self.files.had(from) {\n                    tree.files.add(to);\n                }'),
    ('the same within one folder', LINUX,
     '                self.files.drop(from);\n                // Also one that an earlier run wrote and nobody flushed: that is not known here.\n                self.files.add(to);', '                if self.files.had(from) {\n                    self.files.add(to);\n                }'),
    ('the folder that got the file is not flushed', LINUX, '                tree.dirs.add(to_dir);\n', ''),
    ('the folder that the file left is not flushed', LINUX, '        self.dirs.add(from_dir);\n', ''),
    ('a new folder is not flushed', LINUX, '                        self.dirs.add(&path[..done])\n', ''),
    ('a removed file may come back', LINUX, '        self.dirs.add(folder);\n        self.disk.unlink(', '        self.disk.unlink('),
    ('a write that failed half way is forgotten', LINUX, '        self.files.add(path);\n        self.disk.write(&dir, name, bytes, if matches!(kind, Kind::Program) { 0o777 } else { 0o666 })', '        self.disk.write(&dir, name, bytes, if matches!(kind, Kind::Program) { 0o777 } else { 0o666 })?;\n        self.files.add(path);\n        Ok(())'),
    ('the rights of a file are not flushed', LINUX, '            self.files.add(path);\n            self.disk.set_mode', '            self.disk.set_mode'),
    ('files are not flushed, only folders', LINUX, 'self.disk.flush_file(&file)?', '{}'),
    ('any error counts as flushed', LINUX, 'Err(e) if e.one_file => self.disk.flush_all(),\n            r => r,', 'Err(e) if e.one_file => self.disk.flush_all(),\n            _ => Ok(()),'),
    ('a file that cannot be opened counts as flushed', LINUX, 'Err(e) if e.one_file => self.disk.flush_all(),', 'Err(e) if e.one_file => Ok(()),'),
    ('a byte is missing between two frames', FRAMES, '        first.at = end;', '        first.at = end + 1;'),
    ('the second frame starts from the beginning again', FRAMES, '        first.at = end;\n', ''),
    ('the rest of a message goes behind the others', FRAMES, 'queue.push_front(first)', 'queue.push_back(first)'),
    ('a message that just fills its frame waits for another one', FRAMES, 'if left <= FRAME - HEAD', 'if left < FRAME - HEAD'),
    ('the last frame is not marked', FRAMES, 'if last { LAST } else { 0 }', '0'),
    ('compressing forgets the mark of the last frame', FRAMES, 'if frame[1] == LAST { LAST + PACKED } else { PACKED }', 'PACKED'),
    ('folders from 256 on are mixed up', FRAMES, 'frame[2] as u16 + frame[3] as u16 * 256', 'frame[2] as u16'),
    ('the parts of a message stay for the next one', FRAMES, 'Ok(Some(std::mem::take(part)))', 'Ok(Some(part.clone()))'),
    ('a frame that is too large for Noise', FRAMES, '(false, FRAME - HEAD)', '(false, FRAME)'),
    ('an endless message fills the memory', FRAMES, '    if part.len() > LONGEST || bytes.len() > LONGEST - part.len() {\n        return Err(());\n    }\n', ''),
]
HAD = '''    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures r == names(*old(self)).contains(name@), names(*final(self)) == names(*old(self)).remove(name@)))]
    fn had(&mut self, name: &[u8]) -> bool {
        self.0.remove(name)
    }
    /// All of them.'''

def fails(at, command, package):
    r = subprocess.run(command, env={**os.environ, 'CARGO_TARGET_DIR': f'{at}-target'}, cwd=at / 'verify/proof' / package, capture_output=True, text=True)
    out = r.stdout + r.stderr
    found = [l for l in out.splitlines() if l.startswith('verification results::')]
    if r.returncode == 0 or not found or found[-1].endswith(' 0 errors'):
        return None if r.returncode == 0 else f'did not even compile:\n{out[-3000:]}'
    return found[-1]

bad = 0
at = pathlib.Path(tempfile.gettempdir()) / 'syncia-broken' # always the same, or Verus checks its own library every time
shutil.rmtree(at, ignore_errors=True)
for part in ['app', 'core', 'local', 'verify/proof']:
    shutil.copytree(top / part, at / part, ignore=shutil.ignore_patterns('target'))
for what, file, code, instead in MISTAKES:
    right = (at / file).read_text()
    assert right.count(code) == 1, f'{what}: this code is there {right.count(code)} times'
    (at / file).write_text(right.replace(code, instead).replace('    /// All of them.', HAD, 1))
    r = fails(at, sys.argv[1:], file.split('/')[0])
    print('noticed' if r and r.startswith('verification') else 'NOT NOTICED', what, '' if r and r.startswith('verification') else r, flush=True)
    bad += not (r and r.startswith('verification'))
    (at / file).write_text(right)
shutil.rmtree(at)
sys.exit(bad > 0)
