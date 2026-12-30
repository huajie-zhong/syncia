# Power-cut test

Checks that one flush per batch is enough on Windows' file system, before Syncia is built on it.

- `crash.py` writes batches as the design describes, and checks a disk after a cut.
- `cut.py` rebuilds the disk as it was at a random moment, from QEMU's record of every write.
- Variant `big` adds files over 1 MiB, which are flushed as new files instead of going into the pack; `bignoflush` must be found.
- `rollback.py` checks the recovery without a VM: seconds on Linux, minutes on Windows.
- `vm.py again` cuts the power a second time, while recovery runs. It found that recovery reused names left by the cut one and stopped.
- Variant `syncia` runs Syncia itself on the recorded disk (if NTFS itself is damaged, Syncia must stop, and the check must pass after `chkdsk`): random saves, deletions, rounds and ended programs in two folders. After each cut, every version that was safe must still be there and finished files must be right.
- `vm.py` installs and drives the Windows VM. `disks.ps1`, `setup.ps1` and `autounattend.xml` run inside it.

Run `vm.py` without arguments for its commands. The planted bugs (`noflush`, `early`, `novoid`, and `newfile` on NTFS) must be found, or a clean result means nothing.

**Linux needs no VM:** `linux.py` records the writes of a loop device on ext4 and checks Syncia itself on 40 cuts in 15 seconds. GitHub runs it on every push. `flush` and `flush_packs` left out are found; `harden` and `flush_records` are not on ext4, where any flush also writes the renames before it.
