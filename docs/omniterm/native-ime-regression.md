# Fcitx 4 switches to English after Space / Enter

On Ubuntu X11 with Fcitx 4.2.9.8 and Google Pinyin, a focused terminal treated an unmodified Space or Enter as a pointer click. egui deliberately synthesizes `Response::clicked()` for those keys on clickable widgets. The terminal requested focus again; egui marks even a request for the current focus as an IME interruption. Its window integration disables/re-enables the input method, resetting Fcitx to English.

The terminal now distinguishes a real primary pointer click from keyboard activation. Clicking or dragging can still focus another pane, while an already focused pane keeps its input context. Keyboard activation also no longer clears the selection or attempts to open a hyperlink as a mouse click. Ordinary text and terminal key encoding are unchanged.

Two egui regression tests inspect the final platform output after the frame ends: Space, Enter and repeated presses must retain IME without interrupting composition; a pointer click must still restore terminal focus. Checking the output inside the app callback is insufficient: egui adds the interruption flag at the end of the pass.

`test-fcitx-ime.py` uses the actual installed Fcitx 4 binary in a private D-Bus/Xvfb desktop and a temporary HOME/configuration. It verifies English and Chinese spaces, candidate confirmation, Enter, the intentional Ctrl+Space toggle, and exact PTY bytes (`ten spaces + 你 + CR + a`). Its raw reader is started through the external CLI; subsequent manual keys intentionally cause the tracked operation to report `takenOver`.

```bash
dbus-run-session -- python3 omniterm-native/scripts/test-fcitx-ime.py \
  --binary /path/to/omniterm-app --xvfb /path/to/Xvfb \
  --wm /path/to/openbox --wm-config /path/to/openbox/rc.xml \
  --output /tmp/omniterm-ime-check
```

Before the fix, the Chinese state changed `2 → 1` on the first Space. Afterward it stays `2` across repeated spaces; English stays `1`. The fixture never opens a real asset or changes the user's input method settings. The fix is also backported onto installed PR21 source `463ae8fcd4e60abd6e24bed4b42f71e822d61a61` so that installation can receive the input fix without a UI/theme migration.
