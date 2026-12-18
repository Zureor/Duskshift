# DuskShift — Visual and Interaction Design

Status: draft for approval · 2026-12-19

The bar is **"looks like it shipped with Windows 11."** References:
- the PowerToys tray menu (the owner's screenshot): tall rows, outline glyphs, generous padding
- the Win11 volume, network, and calendar flyouts, for the settings panel

All sizes below are in **effective pixels at 100% scale**. Multiply them by `GetDpiForWindow / 96`.

## 1. Tray icon

- Four 16/20/24/32 px `.ico` assets, monochrome outline glyphs:
  - `sun-light.ico` (black glyph for a light taskbar), `sun-dark.ico` (white glyph)
  - `moon-light.ico`, `moon-dark.ico`
- The **shape** follows the app theme: sun when `AppsUseLightTheme = 1`, moon otherwise.
- The **colour** follows the taskbar: `SystemUsesLightTheme`.
- The tooltip is plain text: `DuskShift — Dark until 07:00`. In Manual mode: `DuskShift — Dark (manual)`.

## 2. Tray menu (owner-drawn)

### Metrics
| Element | Value |
|---|---|
| Min width | 260 |
| Row height | 36 |
| Separator row | 9 (1 px line, centred, inset 0) |
| Hover pill | inset 4 left/right, 2 top/bottom, radius 4 |
| Glyph | 16 px Segoe Fluent Icons, x = 16 |
| Label | 14 px Segoe UI Variable Text, x = 48 |
| Right text / chevron | 12 px, right padding 16 |
| Menu padding | 4 top and bottom (system frame supplies rounded corners and shadow on Win11) |

### Colours
| Token | Light | Dark |
|---|---|---|
| Menu background (`MENUINFO.hbrBack`) | `#F9F9F9` | `#2C2C2C` |
| Label | `#1B1B1B` | `#FFFFFF` |
| Secondary text, chevron, disabled | `#5D5D5D` | `#C5C5C5` |
| Hover pill | `#EAEAEA` | `#383838` |
| Separator | `#E5E5E5` | `#3D3D3D` |

The palette follows the **current app theme**, so the menu flips the moment a switch happens.

### Rows
```
  [moon]   Switch to dark                Win+Shift+D
  ───────────────────────────────────────────────────
  [mode]   Mode                                    ›
  [sun]    Light at 07:00                          ›     (Schedule mode)
  [moon]   Dark at 19:00                           ›     (Schedule mode)
  ───────────────────────────────────────────────────
  [photo]  Change wallpaper                        ✓
  [grid]   Switch Rainmeter                        ✓     (v2)
  [gear]   Settings
  [power]  Exit
```
- The first row shows the opposite of the current theme: "Switch to light" with a sun glyph when the theme is dark.
- **Sun mode** turns rows 3–4 into info rows: `Light at 06:58 · sunrise` and `Dark at 17:12 · sunset`. They use secondary text, have no chevron, and can't be clicked.
- **Manual mode** hides rows 3–4.
- Checkbox rows show `✓` (glyph `E73E`) on the right when on, and nothing when off.
- Radio items in the Mode submenu show a filled dot on the left in the glyph column.
- The time submenus list 30-minute steps (Light: 05:00–11:00, Dark: 16:00–23:30). They use the same metrics without glyphs, and the active step shows a dot. If the saved time isn't a 30-minute step, the parent row shows the exact time and no step has a dot.

Suggested glyph codepoints (verify in Character Map ▸ Segoe Fluent Icons):
- sun `E706`, moon `E708`, gear `E713`, power `E7E8`
- check `E73E`, chevron `E76C`, photo `E91B`, grid `E8A9`
- for mode, choose a fitting glyph, e.g. a clock (`E823`)

## 3. Settings panel

### Window
- Borderless. Width **360**. Height fits the content, up to the work-area height minus 24, and scrolls past that.
- Win11 rounded corners on a solid `#F3F3F3` (light) or `#202020` (dark) background, which matches Win11 flyouts with transparency effects turned off. Acrylic is an optional extra if it works (see `TECH_STACK.md`).
- Placement: 12 px from the work-area edges, in the corner nearest the tray icon. With a bottom taskbar, that's the bottom-right corner.
- **Open animation:** content slides up 16 px and fades in from 0 to 1 over 167 ms, ease-out. **Close:** no animation, the process just exits.
- Closes on focus loss, **Esc**, or the ✕ button. **Focus loss doesn't close it** while the file dialog is open, while location detection is running (it may show a Windows permission prompt), or while hotkey capture is active. Esc during hotkey capture cancels the capture, not the panel.
- Follows the current Windows theme (Slint fluent style, light or dark).

### Layout
```
┌──────────────────────────────────────────┐
│ ☾ DuskShift                            ✕ │  header 48: glyph + title 14 semibold
│ Dark until 07:00            [Switch now] │  status line 12 secondary + accent button
├──────────────────────────────────────────┤
│ ┌ Mode ──────────── [Sun|Schedule|Manual]┐│  cards: radius 6, padding 12×16, gap 4
│ └────────────────────────────────────────┘│
│ ┌ Light at ─────────────────── [07:00 ▾] ┐│  Schedule mode only
│ ┌ Dark at ──────────────────── [19:00 ▾] ┐│
│ ┌ Location ──────── [Detect location]    ┐│  Sun mode only
│ │ Lat [23.81]  Lon [90.41]               ││
│ │ Sunrise 06:58 · Sunset 17:12           ││  secondary text
│ ┌ Offsets ──── Sunrise [+0] Sunset [-30] ┐│  minutes, -120..120
│ ┌ Change wallpaper ────────────── [●──] ┐│
│ │ [light thumb] Browse  [dark thumb] Browse│  shown when the toggle is on
│ ┌ Switch Rainmeter ────────────── [○──] ┐│  v2
│ │ Light [DuskLight ▾]  Dark [DuskDark ▾] ││
│ ┌ Global hotkey ── Win+Shift+D [Change] [○──]┐
│ ┌ Start with Windows ──────────── [●──] ┐│
│                                          │
│ v1.0.0 · Open settings file              │  footer 12 secondary
└──────────────────────────────────────────┘
```
- Every change saves right away and notifies the tray. There's no Save button.
- Invalid input (latitude outside ±90, longitude outside ±180, offset outside ±120) gets a red underline and an inline message, and isn't saved until it's fixed.
- **Detect location** shows a spinner while it works, and fills in the fields on success. On failure it shows `Couldn't get your location. Turn on location in Windows Settings or type coordinates.`
- **Browse** opens the native `IFileOpenDialog` (jpg, jpeg, png, bmp). Thumbnails are 120×68 with radius 4. To keep panel RAM low, decode them downscaled if Slint allows; otherwise accept the temporary cost.
- **Change** (hotkey) records the next key combination. It requires at least one of Win, Ctrl, or Alt. If `RegisterHotKey` fails, it shows `That shortcut is taken by another app.`
- Rainmeter missing: the card is disabled, with the note `Rainmeter not found`.

## 4. Copy rules

- Sentence case everywhere. No exclamation marks. Errors say what happened, then what to do.
- Times use the 24-hour format (`19:00`) in v1.
