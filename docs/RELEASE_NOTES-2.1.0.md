# SLOCTOP 2.1.0

*2026-08-30*

**EchoLink talks now.** The Voice rail’s EchoLink cockpit logs into the directory,
lists live nodes and conferences, and connects over real GSM audio on your headset.
Connect waits for the node to answer on UDP 5198/5199 before it says Linked — seeing
the list is not the same as being on the air. EchoTest is silent until you hold PTT
and talk; then you should hear yourself and the receive bar should move.

If Connect fails with a UDP message, allow SLOCTOP through Windows Firewall for
UDP 5198–5199, and forward those ports on the router if you are behind NAT.

**Olive** is a new theme that matches the crest (green and orange). **Ham** (black
and red) is still the default. Pick either under Settings ▸ Appearance ▸ Workspace.

The installer is a separate Windows product from the 1.7.x tester line: Start Menu
**SLOCTOP**, settings in `%APPDATA%\tempo-v2`. Your 1.7 logbook is still shared.
