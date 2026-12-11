# macOS menu bar host

The app starts and stops **its own bundled** `atv-cli` process. The menu shows
whether that child is running and, once the receiver reports it, the four-digit
PIN for this launch. It does not claim that an iPhone has paired or that LAN
discovery works merely because the process is alive.

Open the menu to see the PIN. The host does not put it in command-line
arguments, a system notification, the menu bar title, or a persistent log.
This version does not write the receiver's raw stdout or stderr to disk.
Existing log files written by older versions are not read, modified or deleted.
Stop/restart never looks up an external CLI by name. Quit asks only the owned
child to terminate.

The GUI does not start the old HTTP diagnostics/control servers. Settings,
live phone details and web log actions that depended on those endpoints are
not offered by this host. To use a nondefault trackpad mode separately, the
standalone CLI supports e.g. `--target mac --mode direction --no-ui`. Stop
the bundled receiver before separately running a standalone receiver.
For actual input control, grant macOS Accessibility permission deliberately.
Use the menu's permissions entry to review this.

Run `mac-app/tests/run.sh` on macOS to test local lifecycle, ownership and
transient PIN parsing. The tests use short-lived dummy processes only: no TV,
iPhone, network listener, real receiver or system setting is touched. These
tests don't establish end-to-end remote control.
