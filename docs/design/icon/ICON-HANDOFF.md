# Gatehouse: icon handoff

> In this repo: the screens and `mark.svg` are in this folder; the tray
> SVGs and @2x PNGs are in `src-tauri/icons/tray/`, the app icon source is
> `src-tauri/icons/source.svg`, and the generated app icons are in
> `src-tauri/icons/`. Built as described below, except where
> `docs/progress.md` ("New icon") says otherwise.

This replaces the padlock everywhere with the **gatehouse** glyph: the menu bar (tray) icon, the in-app mark, and the app icon. It updates sections 9.1 and 9.5 of `HANDOFF.md`. Nothing else in the main handoff changes.

Look at `screens/icon-preview.png` first. It shows the three tray states at actual size on light and dark menu bars, plus the app icon.

---

## 1. The glyph

A gatehouse: a solid block with three battlements and an arched doorway, drawn on an 18 × 18 grid. The doorway shows the state:

| State | Doorway | File |
|---|---|---|
| **No session** (Claude can't reach Drive) | Door shut: the doorway is filled, with a thin gap around it | `tray-closed` |
| **Live** (a profile is active) | Door open: the doorway is cut out | `tray-live` |
| **Needs you** | Door shut, plus a dot top right | `tray-needs-you` |

The concept board also showed an earlier "No session" version with two thin bars in the doorway. It was dropped because 1pt bars nearly disappear at actual size. It's kept in `icons/svg/alternates/` for reference only; don't use it.

## 2. Files

```
icons/
  svg/
    tray-closed.svg         18×18, black, source of truth
    tray-live.svg
    tray-needs-you.svg
    mark.svg                in-app mark (open door), fill="currentColor"
    app-icon.svg            1024×1024 app icon source
    alternates/tray-closed-bars.svg   do not use
  tray/
    tray-closed.png  tray-closed@2x.png       18×18 and 36×36
    tray-live.png    tray-live@2x.png
    tray-needs-you.png  tray-needs-you@2x.png
  app/
    app-icon-1024.png
screens/
  icon-preview.png          tray states at actual size, plus the app icon
  icon-concepts-board.png   the three concepts considered; B chosen
  profile-editor.png        sidebar with the new mark
  tray-switcher.png         tray popover with the new mark
design-source/
  Icon.dc.html              concept board source (design-tool format, see HANDOFF.md 9.0)
```

The tray PNGs are pure black with alpha. That's what a macOS template image needs; macOS supplies the colour.

## 3. Tray icon (menu bar)

### 3.1 Which state to show

Work it out from app state, highest priority first:

1. **Needs you** if any of these are true: Google sign-in needed (`needs_sign_in`), the audit chain check failed, or Drive calls are failing with errors that aren't about scope.
2. **Live** if a session is active and not expired.
3. **No session** otherwise.

Update the icon **only when the state changes** (session start, end or expiry, auth change, chain result). No timer-driven redraws and no animation.

### 3.2 Tooltip

Set a tooltip for each state. It's also what VoiceOver reads.

- No session: `Gatehouse: no session`
- Live: `Gatehouse: <profile name>, <N> min left` (refresh when the popover opens, not on a timer)
- Needs you: `Gatehouse: <short reason>`, for example `Gatehouse: sign in to Google again`

### 3.3 Tauri v2 implementation notes

- Embed the `@2x` PNGs (36×36) with `include_bytes!` and build them with `tauri::image::Image::from_bytes` (needs the `image-png` feature), or use `tauri::include_image!`. Check both against the Tauri version in the repo.
- Build the tray with `TrayIconBuilder::new().icon(closed).icon_as_template(true).tooltip(...)`.
- On a state change, call `tray.set_icon(Some(img))` and then `tray.set_icon_as_template(true)`. Re-applying the template flag after each icon swap avoids a known class of bugs where the icon stops following light and dark mode.
- Tauri's macOS tray scales the image to the menu bar height, so the 36×36 PNG stays sharp on Retina. **Also check it on a non-Retina external display.** The "No session" door gap is about 1px there and is the most likely thing to need adjusting.
- Never use colour in the tray icon. A coloured icon loses automatic light and dark handling, and the state has to be clear from the shape anyway.

## 4. In-app mark

Replace the padlock in two places:

- **Sidebar header** (main window): a 32 × 32 tile, background `var(--cpd-color-bg-accent-rest)`, radius 8px, with `mark.svg` at 20px in `var(--cpd-color-icon-on-solid-primary)`.
- **Tray popover header**: the same at a 28 × 28 tile, radius 7px, glyph 18px.

Use `mark.svg` inline (or as a React component) with `fill="currentColor"` so the colour comes from CSS. The in-app mark always shows the **open door**. It's the brand, not a status indicator; the live card next to it already shows the status.

Keep the small `lock` icons elsewhere in the UI (tree footer, empty states). They mean "restricted" there, not the brand.

## 5. App icon

- Source: `icons/app/app-icon-1024.png`. It's a rounded square in Compound accent green (`#007a61`) on the standard 1024 macOS canvas, with the white open-door glyph.
- Generate every size Tauri needs from it: `npm run tauri icon icons/app/app-icon-1024.png` (or `cargo tauri icon …`). Commit the generated `src-tauri/icons/*` files.

## 6. Done when

- [ ] The menu bar shows the gatehouse in all three states, switching within a second of the state changing.
- [ ] Correct in light and dark menu bars, and with "Reduce transparency" switched on.
- [ ] "No session" and "Live" are easy to tell apart on a Retina screen and a non-Retina external display. If not, flag it to the owner rather than redrawing the glyph.
- [ ] Tooltips match 3.2.
- [ ] Padlock removed from the sidebar and popover headers; `lock` kept in the other places listed in section 4.
- [ ] App icon generated and showing in the Dock, Finder and the app switcher.
