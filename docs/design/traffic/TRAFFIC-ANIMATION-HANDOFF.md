# Gatehouse: menu bar traffic animation handoff

While requests pass through Gatehouse, a stream of chevrons scrolls through the doorway of the menu bar icon. **Reads** scroll right to left (out of the gate, towards Claude). **Writes** scroll left to right (in through the gate). This file is self-contained; it builds on the icon and door animation in `docs/design/icon/ICON-HANDOFF.md` and changes nothing else.

Reference: the canvas board "Menu bar icon: traffic animation" at https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4 (owner only). Source markup in `design-source/`.

---

## 1. Files

| Path | What |
|---|---|
| `frames/reads/traffic-reads-0..6.{svg,png,@2x.png}` | The 7 frames for reads, in order. Black on transparent. |
| `frames/writes/traffic-writes-0..6.{svg,png,@2x.png}` | The 7 frames for writes, in order. |
| `frames/idle-open-door.{svg,@2x.png}` | The plain open-door icon the animation starts from and returns to. |
| `preview/reads-8x.gif`, `preview/writes-8x.gif` | 8× previews at real speed, for checking timing by eye. Not for shipping. |

Use the frame files as they are. They are the exact pixels the design was judged on: don't redraw them, don't animate with a live drawing, and don't interpolate between them.

## 2. Geometry (for reference; the frames already encode it)

All in the icon's 18 × 18 viewBox. The icon body is the open-door mark from `ICON-HANDOFF.md`.

- **Writes chevron** (points right): `M0 8.5H1.5L5.5 12.5L1.5 16.5H0L4 12.5Z`
- **Reads chevron** (points left): `M5.5 8.5H4L0 12.5L4 16.5H5.5L1.5 12.5Z`
- Each chevron is the full height of the doorway (8.5 to 16.5) and 1.5 units thick.
- Chevrons repeat every **3.5 units** as one continuous stream.
- The stream is clipped to the doorway, `M6.5 16.5V11a2.5 2.5 0 0 1 5 0v5.5Z`. It never appears outside the door opening, and the arch trims the chevrons' tips. The tower outline never changes.
- Frame *n* shifts the stream by 0.5 units (one Retina pixel): writes from −1 rightwards, reads from 2.5 leftwards. Frame 6 to frame 0 is seamless.

## 3. Timing

- **86 ms per frame**: 7 frames per loop, one loop every 0.6 s (about 12 frames a second).
- Frames advance in order and loop: 0, 1, … 6, 0, 1, …

## 4. When it plays

- **Only while a session is live** (door open), and **only while allowed requests are in flight**.
  - Start on the first request that Gatehouse lets through.
  - Keep playing until about **1 second after the last response**, then **finish the current loop** and return to `idle-open-door`. Never stop mid-loop.
- **Blocked requests never animate.** Nothing passed through the gate. They're signalled the same way as before (activity line, Activity view), not by the icon.
- **Never** with the door shut, and **never** during the door's open or close animation. If a session ends while traffic is flowing, stop the traffic animation at once and play the door closing.
- **Reduce Motion** (macOS accessibility setting): no animation at all. The icon stays as the plain open door. Check the setting live, not only at launch.
- The **"needs you" dot** from `ICON-HANDOFF.md` is drawn on top of every frame when it applies. The animation never replaces or hides it, and never signals an error or a block itself.

## 5. Direction

- **Reads** (right to left): any tool call that only fetches: Drive search, list, get file, export; Jira search, get issue, get comments.
- **Writes** (left to right): any tool call that changes something: Drive edit file; Jira add comment, add labels. Add any future write tool here.
- Classify by **tool**, in Gatehouse's own tool table, not by HTTP method.
- **Writes win.** If any write is in flight at a loop boundary, the next loop plays writes. Otherwise it plays reads.
- **Direction changes only at a loop boundary** (after frame 6). Never switch mid-loop, so the icon can't jitter when Claude interleaves reads and writes.
- Because most traffic is reads, the icon will nearly always run right to left. A reversal means "Claude is changing something right now". That is the point of the feature: don't add any other meaning to direction.

## 6. Implementation notes (Tauri on macOS)

- Load all 15 images once at startup (7 reads, 7 writes, 1 idle). Use the `@2x` PNGs, or the SVGs rasterised once to 36 × 36.
- Mark every tray image as a **template image** (`set_icon_as_template(true)` in Tauri 2), so macOS tints it for light, dark and highlighted menu bars. Re-assert template mode after every `set_icon` call if your Tauri version resets it.
- Drive frames from a single timer in the core (not the webview), ticking every 86 ms only while animating. Stop the timer when idle: no ticking, no wake-ups, when nothing is flowing.
- The request counter that drives this is the same one that feeds the live card's activity line: count in-flight allowed requests, split into reads and writes.
- The menu bar popup's appearance is unaffected.

## 7. Acceptance

1. With a live session and Claude reading files, the icon plays the reads frames, right to left, at the preview's speed, and returns to the open door about a second after Claude stops.
2. Trigger a write (Add comments on, ask Claude to comment). Within one loop the direction flips to left to right, then flips back once only reads remain.
3. A burst of interleaved reads and writes never changes direction mid-loop.
4. A blocked request on its own doesn't animate the icon.
5. With Reduce Motion on, the icon never animates.
6. The "needs you" dot stays visible throughout.
7. At rest, the app's CPU wake-ups don't increase (the timer is stopped).
8. Compare the real menu bar, light and dark, against `preview/*.gif` by eye: same shapes, same speed, crisp edges at 100%.

---

## Builder's notes

- **Frames** live in `src-tauri/icons/tray/traffic/`, made by
  `scripts/tray-traffic-frames.py` from this handoff's `frames/`. It copies
  them as they are, and makes the open-door icon the idle frame (ours drew
  the arch's edge pixels slightly differently, which would flicker at the
  start and end of a loop). The "needs you" versions take the doorway
  from each frame and the rest from the dot icon; the two don't overlap.
- **"Let through"** is known when a call finishes, so a loop starts on the
  first call Gatehouse let through *finishing*. Calls still in flight keep
  a running animation going. A call that ends refused never starts one.
  Writes count once let through, so a change waiting for Allow never runs
  the icon backwards.
