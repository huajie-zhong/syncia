# Connection test

Two machines on a simulated Wi-Fi: do they find each other, and again after every disturbance?

- `peer.py` finds the other machine and keeps one connection, following the design's rules and timers. No encryption, no files.
- `wifi.py` is the Wi-Fi: speed, delay, loss, cuts, blocked broadcasts.
- `pair.py` runs the scenarios with two Windows VMs (`vm`) or two Linux network spaces (`linux`). With `plain` it runs the first version of the design, which reconnects too slowly.

It cannot show how real Wi-Fi, a campus network or a closing lid behave.
