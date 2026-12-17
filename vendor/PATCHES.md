# Vendored crates

## eframe 0.31.1 (patched)

`src/native/run.rs`, `check_redraw_requests`:

On Windows, eframe switched the event loop to `ControlFlow::Poll` whenever it asked for a
redraw, and only returned to waiting once the redraw happened. Windows never sends
`WM_PAINT` to a hidden (tray) or minimized window, so the redraw never came and the loop
spun one CPU thread at 100% (about 6% on a 16-thread CPU).

The patch (search for `GAMMA BOOSTER PATCH`):
1. Doesn't force `Poll` on Windows. Windows wakes the loop for the redraw on its own.
2. Sets `ControlFlow::Wait` when nothing is scheduled, so a deadline that already passed
   can't cause the same zero-timeout spin.

Other platforms are unchanged.
