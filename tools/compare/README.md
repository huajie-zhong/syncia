# Beside Syncthing

`compare.py` runs two copies on one machine with the same 20,000 files (101 MB) and default settings. Linux, four cores, Syncthing 2.2.0, 29 December 2026, both copies together:

| | Syncia | Syncthing |
|---|---|---|
| First copy | 3.3 s, 3.1 s CPU | 71 s, 167 s CPU |
| One save arrives after | 2.0 s | 11–16 s |
| 2,000 files at once | 3.4 s, 0.6 s CPU | 19 s, 14 s CPU |
| 30 s without changes | 0.00 s CPU | 0.04 s CPU |

Both wait on purpose until files are quiet: Syncia 2 s, Syncthing 10 s. One run each; not yet measured on Windows or over Wi-Fi.
