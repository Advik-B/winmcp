# WinMCP: A Consent-Gated Computer-Use MCP Server for Windows

Sep 17, 2026 · @Advik

## Summary

WinMCP is a computer-use MCP server for Windows. It works in the background, and it gates every high-risk action behind user consent.

Think of WinMCP as the MCP equivalent of TeamViewer. The difference is that Claude works from a structured model of the desktop, not from a blind read of the screen on every action. The agent (Claude) operates real desktop applications. At the same time, the person keeps their own work in the foreground on the same machine. The server sends each high-risk action to a permission system, and the person approves it or refuses it. The goal is productivity, not games or cheats.

The flagship demo shows the idea. Claude organizes the desktop while the person watches a video. It sets the wallpapers, it matches the theme and the accent colour to them, and it arranges the desktop icons for a clean look. It does not disturb the person's foreground work while it does this.

## Goals and non-goals

WinMCP commits to a small set of goals, and it rules out a clear set of non-goals.

**Goals**

- Automate productivity tasks on the person's real desktop.
- Work in the background, so the agent does not take the foreground and does not move the real cursor.
- Share the one real desktop with the person, not a separate agent desktop.
- Ask for consent on every high-risk action, and show what the agent does at all times.
- Act on a structured model of the desktop, not on screen images.

**Non-goals**

- Games, cheats, and anti-cheat evasion.
- Applications that use raw input or DirectInput.
- Any use that hides the agent from the person.

## A world model, not a screen scraper

The core design decision is a world model. The server keeps a live, structured model of the desktop, and Claude acts on that model with semantic intents. Screenshots and OCR do two narrow jobs: they build the map for an app with no structure, and they verify a result.

The model holds four kinds of state:

- Every top-level window, with its HWND, PID, process image path, class, title, rectangle, z-order, visibility, and DPI context.
- The UI Automation (UIA) element tree of each relevant window. The server caches this tree and patches it on WinEvents, because a full UIA tree walk is slow. It subscribes to the EVENT\_OBJECT\_\* events and updates the cache one change at a time.
- The COM object model of each application that exposes one. The server treats this model as a first-class sense.
- A scene graph of the desktop itself: the monitors, the wallpaper state, and the icon layout.

Claude sends a semantic intent, for example "move the icon 'Projects' to grid cell 2,3" or "set the wallpaper on monitor 1". The MCP layer resolves each intent to the cheapest mechanism that does the job. This resolution point is also where the permission gate sits, because the server knows the semantic action and its reach, not just "a click at 400,300".

The key result is this: the more context the server holds, the smaller the surface that ever needs synthetic input. Faked focus and injection then become a narrow escalation tier, not the backbone.

## The vision map for apps with no structure

Some apps expose no COM model, and their UIA tree is thin or wrong. A custom-drawn UI is the usual cause. For these apps, the server builds a map from vision, and then it drives the app from that map.

The server takes a capture of the window through Windows.Graphics.Capture, so the window can stay in the background. It then runs two models on the image:

- PaddleOCR reads the text and the bounding box of each text run.
- A box-detection model finds the interactive regions (buttons, fields, list items, tabs, and icons), even when a region has no text. The model is OmniParser v2's `icon_detect_v3`, a YOLOv9-E detector trained on interactable regions. It ships only as TorchScript, so `tools/export_detector.py` exports it to ONNX once, at dev time.

The server joins the text and the boxes into a map of the app. The map is a list of elements, and each element has a role guess, a label, and a rectangle. This map is a new sense in the world model, next to the UIA tree and the COM object model. It fills the gap for an app that the structured senses cannot describe.

### Claude explores the app

Claude builds the map by exploration, in the way a person opens a new app for the first time. It captures the current view and maps it. Then it acts on one element and captures again. It compares the two maps to learn what the element did: a new panel opened, a value changed, or a dialog appeared. Over a few steps, Claude builds a graph of the app: the screens, the elements on each screen, and the transitions between them.

### The server re-uses the map

The server caches the map, keyed by the set {process image path, window class, window size, DPI, theme}. The theme is the Windows app theme, light or dark. The server re-maps only the regions that change, which it finds from a diff of two captures in 32-pixel tiles. When more than half the frame changed, it maps the whole frame again. So the cost of vision falls to near zero after the first visit.

WinMCP starts fresh for each Claude session, so a cache in memory would last only one conversation. The cache is therefore on disk too, in `%LOCALAPPDATA%\WinMCP\vision\`. By the person's choice it keeps everything: the map with the text it read, and the last frame. On the next session with the same app, the server loads both, diffs the new capture against the stored frame, and drives the app at once, with no model run when nothing changed.

Every write to the disk cache goes through a redact pass. It drops each element whose text looks sensitive and paints over its place in the stored frame. The detection comes from the `leakguard` crate: emails, cards and IBANs with their checksums, phone numbers, IP addresses, JWTs, private keys, service tokens, and high-entropy secrets. One rule of WinMCP's own adds runs of six or more digits, such as one-time codes. On the next session, the frame diff sees that the painted patch does not match the screen, and it re-reads that region live. So sensitive text is read fresh each time and never stored. The memory cache is not redacted, because it ends with the process.

### The map drives an action

The map gives a rectangle for each element. To act on an element, the server aims at the center of the rectangle. It prefers a posted mouse message (WM\_LBUTTONDOWN and WM\_LBUTTONUP, with the point in the lParam) to the target HWND, so the click stays in the background. If the app ignores a posted click, the action escalates to a visible handoff with SendInput. Text entry uses the same path: a posted WM\_CHAR, or a handoff.

Expect the handoff often. The tier table limits posted messages to classic Win32 controls, and a custom-drawn app is exactly the kind that ignores them: many read the real cursor position, the real key state, or raw input instead. The probe below therefore tests a posted click as well as a posted key.

### The map does not replace the world model

The vision map does not break the world-model principle. The server does not read the screen on every action. It reads the screen to build the map, and then it acts on the map. A screenshot stays a check: after an action, one capture confirms that the map still matches the screen. If the screen and the map differ, the server re-maps that region before it continues.

### Limits of the vision map

The map is a best guess, not a truth from the OS. OCR can misread a label, and the detector can miss a control or merge two controls into one. A map is valid for one layout, one theme, and one DPI only, so a change to any of these forces a re-map. Use the vision map only when the structured senses fail, verify each action with a capture, and keep a handoff ready for a screen that the map cannot read. PaddleOCR (PP-OCRv6 small, through the `oar-ocr` crate) and the detector run through ONNX Runtime, called from Rust.

## Capture modes

WinMCP has three capture modes. Claude picks one mode per call, so it pays only for the data it needs. The element map is the default, because Claude acts on structure, not on pixels.

| Mode | Rough name | Returns | Source | Use it when |
| --- | --- | --- | --- | --- |
| Frame | Plain screenshot | One image of the window | Windows.Graphics.Capture | Claude must see pixels: a check after an action, or visual content such as a wallpaper |
| Element map | Structure shot | A list of elements. Each element has an id, a role, a name, a rectangle, a source, and a confidence | UIA tree and COM object model, with a vision fallback | Claude must act on the app. This is the default |
| Annotated frame | Screenshot+ | The frame and the element map from the same instant, with shared element ids | Both of the above | Claude must connect what it sees to what it can act on, for example on a first look at an unfamiliar app |

All three modes work on a background window. The shield sets WDA\_EXCLUDEFROMCAPTURE, so no mode includes the overlay.

**Naming.** Frame, Element map, and Annotated frame replace the rough names. On the MCP surface, expose one `capture` tool with a `mode` argument: `frame`, `elements`, or `annotated`. One tool with a mode is easier for Claude to choose from than three tools with similar descriptions.

### Element map sources

The element map takes its elements from the best sense that the app supports, in this order:

1. The UIA tree. Windows exposes UIA through COM. Win32, WPF, WinForms, and UWP apps, such as Notepad, give a full tree.
2. The COM object model, for apps that have one. The first adapter is the shell: it reads the desktop icons and the icons of an Explorer window, with their names and rects, through IFolderView2 (see "Desktop icons" below). Office comes next.
3. The vision fallback. When the app gives no tree, or a thin tree, the server takes a frame and runs the PaddleOCR models on it. The models find the text runs and the control regions, and the server turns each box into an element. This is the vision map from the section above.

Each element records its source: `uia`, `com`, or `vision`, and its id says the same: `e7` for UIA, `c3` for COM, and `v12` for vision. A vision element also carries a confidence score, because it is a guess, not a truth from the OS. The server verifies each action on a vision element with a frame. For now only UIA elements can be acted on.

Without a `source` argument, the server merges the senses. It starts with UIA. It adds each COM element that no UIA element already shows, with the same name at the same place. Then, if the result is thin, it adds the vision elements. Claude can also pass `source` to use one sense only.

### PaddleOCR runs in-process

**Rule: never shell out to Python.** The PaddleOCR models run inside the WinMCP process. There is no Python interpreter, no subprocess, and no local HTTP service.

- Convert the models to ONNX with paddle2onnx, and ship the .onnx files with the app.
- Run them through ONNX Runtime from Rust, with the `ort` crate.
- Write the pre-processing and post-processing in Rust too: the resize, the normalize, and the box decode.

This keeps WinMCP one signed binary set. It needs no Python install on the person's machine, it adds no IPC hop to each capture, and it gives EDR no spawned interpreter to flag.

**Thin tree.** A map is thin when it has fewer than three named elements besides the window itself and its title bar. Every framed window has a title bar with named buttons and a System menu, so those say nothing about the app's own controls.

**Marks.** The annotated frame draws numbered marks: an orange box and the element id on each element. A box that covers more than 40 percent of the window is a container, such as a pane, so it gets no mark, and the controls inside it stay visible.

## Action resolution tiers

For any action, the MCP layer tries mechanisms in a fixed order. It tries the cheapest and least intrusive mechanism first.

| Tier | Mechanism | Needs real focus | Covers |
| --- | --- | --- | --- |
| 1 | UIA control patterns (Invoke, Value, Toggle, SelectionItem, ExpandCollapse, Scroll, LegacyIAccessible.DoDefaultAction) | No | Most Win32, WPF, WinForms, UWP, and accessible apps |
| 2 | COM object model | No | Office and other apps with an object model |
| 3 | Chrome DevTools Protocol (CDP) | No | Electron apps (VS Code, Slack, Discord) started with the opt-in --remote-debugging-port flag. Chrome 136 and later ignores the flag on the default profile, so Chrome works only with a separate --user-data-dir |
| 4 | PostMessage (WM\_LBUTTONDOWN, WM\_CHAR) to the target HWND | No | Classic Win32 controls only |
| 5 | SendInput in the foreground | Yes | Anything, but it interrupts the person |

Tier 5 needs real focus and it interrupts the person. Treat it as a visible handoff, never a silent fallback.

To observe a background window, the server uses Windows.Graphics.Capture (CreateForWindow). This works even when another window covers the target. The server also reads the window through UIA. Never minimize a target window, because a minimized window does not draw itself, and some UIA providers then go stale. Keep the target behind other windows instead.

## The desktop-organizing demo

The desktop-organizing demo proves the world-model approach, because it needs almost no synthetic input. The whole demo runs through COM and the documented personalization settings. There is no cursor, no faked focus, and no injection.

Two tools carry the demo. `desktop` returns the scene graph: the monitors with their work areas, the wallpaper of each one, the shared wallpaper position and background colour, the icons, and the changes that can be undone. Reading it needs no consent, like `capture`. `arrange` makes the changes: `move_icons`, `set_wallpaper`, and `undo`.

### The desktop grid

People think of icon places as grid cells, and the shell takes pixels. So the scene gives each icon both: a `rect` in screen pixels, and the `cell` (monitor, column, row) that holds its centre. A move takes either one. The formula between them is in the tool descriptions, so Claude can work out a layout itself:

- Cell to pixels: `x = work_area.x + margin.width + column × cell.width`, and `y = work_area.y + margin.height + row × cell.height`. This is the cell's top-left.
- Pixels to cell: `column = floor((x − work_area.x − margin.width) / cell.width)`, and the same for rows, from the icon's centre.

`cell` is the spacing from IFolderView2::GetSpacing. `margin` is where Explorer's own grid starts inside the work area. The server measures it from the icons, as their most common offset from the cell grid, so a cell move lines up with icons that Explorer placed. Columns and rows count from 0 and stay inside the monitor's work area.

### Undo

Every change keeps the state it replaced: the icon positions and folder flags, or each monitor's wallpaper, the position, the background colour, and the slideshow. `undo` puts back the last change, or every change back to a given one, newest first, so the state stays consistent. There is no redo yet.

The history is on disk, one file per change in `%LOCALAPPDATA%\WinMCP\history\`, because WinMCP starts fresh for each Claude session. A change made in one session can be undone in the next. Icon positions are stored in view coordinates and wallpapers by monitor device path, so a record stays valid when the monitor layout changes. A wallpaper change also keeps a copy of each old picture, named by its hash, because the person may delete or move the original. When the original is already gone, the copy comes from Windows' TranscodedWallpaperCache, which keeps the picture it shows with its source path. When an undo can put back only part of a change, and a later try could do the rest, such as when a monitor is plugged back in, the change stays in the history and the undo stops there. Otherwise a retry would lay its old state over the older changes. A part that is gone for good, such as a deleted icon, is reported, and the change leaves the history. The history keeps the last 50 changes. Later actions, such as the theme change and UIA `set_value`, are meant to add their own undo records to the same history.

### Desktop icons

Do not send raw LVM\_\* messages to SysListView32. To read the icon positions across processes, that path forces VirtualAllocEx and ReadProcessMemory, because the list view expects a POINT pointer in the address space of the target. Use the shell instead. Call IShellWindows to find the desktop, then IShellBrowser::QueryActiveShellView, then IFolderView or IFolderView2. This exposes GetItemPosition, SelectAndPositionItems, and Items cleanly, and it runs in-process. One condition matters here: if auto-arrange or snap-to-grid is on, the positions do not stick. Clear FWF\_AUTOARRANGE and FWF\_SNAPTOGRID first, with IFolderView2::SetCurrentFolderFlags.

### Wallpaper

Use the IDesktopWallpaper COM interface, not the old SystemParametersInfo call. Set the wallpaper per monitor, keyed by GetMonitorDevicePathAt. Set the position and the background color too. This handles multiple monitors correctly, which SystemParametersInfo does not. The scene joins each device path to its monitor through EnumDisplayDevicesW with EDD\_GET\_DEVICE\_INTERFACE\_NAME, which gives the same path and does not depend on DPI.

### Theme and accent colour

The server matches the theme to the new wallpaper. It picks the accent colour from the wallpaper's main colour, and it picks light or dark mode from the wallpaper's brightness. Windows has no write API for these, so the server writes the per-user values that Settings itself writes: `AppsUseLightTheme` and `SystemUsesLightTheme` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`, and the accent colour and palette under `HKCU\Software\Microsoft\Windows\DWM` and `...\Explorer\Accent`. Then it broadcasts WM\_SETTINGCHANGE with `ImmersiveColorSet` and WM\_THEMECHANGED, so open apps redraw. This needs no UI, no focus, and no injection.

`arrange` with `set_theme` carries it. Apps and Windows itself (the taskbar, Start, and the notification area) take their mode apart, as in Settings' Custom option: each is `light`, `dark`, or `wallpaper`, which is light when the primary monitor's wallpaper has a mean Lab lightness of 60 or more. The accent comes from one of three places:

- An exact colour, `#rrggbb`.
- `wallpaper`: the server's pick. It clusters the scaled-down wallpaper in Lab with k-means, and takes the cluster that is both common and vivid, skipping near black and near white. A grey picture gives a grey accent. The colour is then pulled into an OKLCH lightness of 0.45 to 0.75, so it stays readable.
- `auto`: Windows' own Automatic accent (`AutoColorization`). Windows picks the colour, and picks again on every wallpaper change.

For an exact or `wallpaper` accent, the server also writes `AccentPalette`, the seven shades Windows keeps next to the accent. Windows does not document how it builds them, so the shades step in OKLCH lightness and chroma by the amounts that Windows' palette for its default blue steps by. They come close for that blue; Windows also turns the hue of the lighter shades a little, which the server leaves out. Claude can also show the accent on Start and the taskbar, and on title bars (the two `ColorPrevalence` values). Windows shows it on the taskbar only while Windows itself is dark.

The values are written plainly, not in a registry transaction: apps watch the Personalize key, and in a test a transacted write did not reach them, though DWM took the accent. So the server makes a change all or nothing by hand: if a write fails, it puts the earlier values back from its snapshot. After the writes it broadcasts WM\_SETTINGCHANGE with `ImmersiveColorSet` and then WM\_THEMECHANGED, as PowerToys' Light Switch does. The undo record holds all eleven values as they were, including the ones that did not exist.

The theme is its own kind of system setting, so its first change opens its own consent prompt (see "Permission and trust model"). The server records the old values in the undo history first, so the person can undo the change in one step.

## Background focus and foreground control

The injection tier lets Claude drive an application that checks its real focus state, and it does this without a move of the person's real input. Windows focus has three layers. Each layer has a different owner of the truth, and the server can tell the truth to the lower layers without a move of real input.

1. **Reactive message state** (WM\_ACTIVATE, WM\_NCACTIVATE, WM\_ACTIVATEAPP, WM\_SETFOCUS, WM\_KILLFOCUS). The server can fake this from outside with PostMessage. Many classic Win32 and framework apps show a caret and accept a posted WM\_CHAR or WM\_KEYDOWN after a faked WM\_SETFOCUS. The real keyboard still goes to the person's foreground window. This is the safe case for background work with cooperative apps.
2. **Per-thread active and focus state** (GetActiveWindow, GetFocus). This is real only in-process. A SetFocus call on a background thread updates that thread's focus record and sends the real WM\_SETFOCUS and WM\_KILLFOCUS messages. The app is then truly convinced, and GetFocus in that thread returns the right control. The hardware keyboard still goes to the person's real foreground window. This needs the DLL inside the target process.
3. **System foreground** (GetForegroundWindow). This is one global kernel variable, with exactly one winner across the whole desktop. The server cannot change it without a move of the real foreground, and it cannot fake it from outside. But GetForegroundWindow is a user32 export that the app calls inside its own address space. Once the DLL is inside the process, the server hooks the call, not the global variable. The app asks "am I in the foreground?", the hook answers "yes", and the real foreground variable never moves.

The result: inside an injected process, the server owns that process's whole view of its own foreground state. All three layers collapse into one property.

### The foreground hook set

Do not hook only GetForegroundWindow, because apps cross-check. The minimal honest set is:

- GetForegroundWindow returns the app's own active top-level window.
- GetActiveWindow and GetGUIThreadInfo(NULL, ...) stay consistent with the line above. A lie that passes one API and fails another is worse than no lie.
- The app's own SetForegroundWindow and BringWindowToTop become no-ops, so an app that thinks it must be in front cannot grab the foreground, flash the taskbar, or steal focus.
- The server synthesizes the activation message sequence once at session start, so the app runs its focus-gained path.

Use MinHook for inline hooks, which are clean on x86 and x64. Hook the export inline, not the import address table (IAT). An IAT hook patches only one module's import table, and it misses dynamic GetProcAddress resolution and the other DLLs in the process. Anti-cheat evasion is not a concern here, so an inline patch is fine.

Gate the lie behind a per-process flag, g\_sessionActive. IPC flips this flag on only for the length of an approved action, then flips it off. When Claude does not drive the app, the app sees the truth. The audited, time-boxed capability is the flip of the flag, not the injection and not each keystroke. A resident DLL is benign. A DLL that actively lies about system state is the thing that the permission system points at, timestamps, and revokes.

### The injection mechanism

Prefer a per-thread WH\_CBT hook (or WH\_GETMESSAGE) with a DLL: pass the target's GUI thread id to SetWindowsHookEx, never 0. A thread id of 0 makes the hook global, and Windows then loads the DLL into every GUI process on the desktop. Windows maps the DLL into the hooked process itself, so the server needs no CreateRemoteThread and no LoadLibrary. This is the path that the OS sanctions. A 64-bit process cannot install a hook with a 32-bit DLL, so a 32-bit target needs a small 32-bit helper process that calls SetWindowsHookEx for the broker. The WH\_CBT hook also works as a focus veto: HCBT\_SETFOCUS and HCBT\_ACTIVATE return a non-zero value to cancel a focus or activation change, and the window-lock feature uses this.

Do not use AttachThreadInput for background work. It merges the two threads' input queues, so real focus, active, and capture state become shared. This moves focus for real, instead of a fake. Reserve it for a deliberate, visible handoff, and detach immediately after.

### Focus notifications: observe and veto

- To observe, out of context and with no injection: SetWinEventHook with EVENT\_SYSTEM\_FOREGROUND and EVENT\_OBJECT\_FOCUS. This is read-only. It drives the shield tracking, and it lets the harness react to focus changes.
- To veto, in context and with the injected DLL: the WH\_CBT hook above.

### The probe to classify an app

Fake-focus the target, post a benign key, and read the control's value back through UIA. Then post a click on a benign element and check its effect the same way. If both took, the app is cooperative, and posted messages (tier 4) are enough. If not, the app queries real state, and the server must escalate to injection or hand off. An app can take posted keys and ignore posted clicks, so record the two verdicts apart. Cache the verdicts per window class, so the server probes each class once.

## Known limits

Six limits shape the design. Plan around them.

- **Cross-process foreground queries.** The per-process hook covers the target once injected. The exception is a different process that queries the target's foreground state, such as a launcher, an IME, or an overlay. A per-process hook cannot fix another process's view, and the server would have to hook that process too. This is rare in productivity apps, so do not build for it in advance.
- **Occlusion and throttle apps.** Some apps do not ask "am I in the foreground?". Instead they check visibility or occlusion (DWM occlusion, IDXGIOutput presentation stalls), or they throttle their timers in the background. Chromium is the main case: it throttles background tabs and judges visibility through its own occlusion tracking. For these apps, keep the window unoccluded (visible but shielded), or accept degraded background behavior.
- **UIPI and elevated targets.** Injection from a medium-integrity host into a higher-integrity (elevated) process is blocked. This needs elevation, or a signed uiAccess binary installed under Program Files.
- **Bitness.** The server needs matched 32-bit and 64-bit helper DLLs, a 32-bit helper process to install the hook into a 32-bit target, and a broker to pick the right one.
- **Focus-dependent editors and custom controls.** Many accept text only through real focus. Fall back to ValuePattern, WM\_SETTEXT, COM, or a handoff.
- **Games and anti-cheat or EDR.** These are out of scope. EDR will flag the injection and the posted input.

## The overlay and input shield

A semi-transparent overlay over the controlled window is the primary consent indicator, and it also works as the input lock. The banner reads "Claude is working on this app, press Esc to take back control." The shield is a separate top-level layered window, one per controlled top-level window. It tracks the target, and it sits just above the target in z-order.

### Window styles

- WS\_EX\_LAYERED for the alpha tint.
- WS\_EX\_NOACTIVATE, so a click on the shield never moves real focus.
- WS\_EX\_TOOLWINDOW, to keep the shield out of Alt+Tab.

The shield does not use WS\_EX\_TOPMOST. A topmost window sits above every normal window on the desktop, so a topmost shield would also cover the person's own work. The shield is a normal window that the tracking keeps directly above the target (see below).

The shield is also not owned by the target. A window that is owned by a window of another thread shares that thread's input queue, which is the same merge that AttachThreadInput makes, and that this design avoids.

The shield deliberately does not use WS\_EX\_TRANSPARENT. It must catch mouse clicks, because a click on it is the person's attempt to interrupt.

### Appearance

Use a low, uniform tint alpha (15 to 25 percent), plus a fully opaque banner strip, so the text stays clear over any background. Call SetWindowDisplayAffinity(WDA\_EXCLUDEFROMCAPTURE), so Claude's own screenshots never include the overlay. If they did, Claude would see its own banner, and a feedback loop would form.

### Tracking

The tracking is event-driven, not polled.

- Set a WinEvent hook for EVENT\_OBJECT\_LOCATIONCHANGE, EVENT\_OBJECT\_REORDER, EVENT\_SYSTEM\_FOREGROUND, EVENT\_OBJECT\_HIDE, EVENT\_OBJECT\_SHOW, EVENT\_SYSTEM\_MINIMIZESTART, and EVENT\_SYSTEM\_MINIMIZEEND.
- On each event, move the shield to the target rectangle, and re-assert it just above the target with SetWindowPos(hwndInsertAfter = the window above the target, SWP\_NOACTIVATE). SetWindowPos puts a window below hwndInsertAfter, so hwndInsertAfter = target would put the shield under the target. Find the window above with GetWindow(target, GW\_HWNDPREV), and skip the shield itself. If nothing is above the target, use HWND\_TOP.
- Use DwmGetWindowAttribute(DWMWA\_EXTENDED\_FRAME\_BOUNDS), not GetWindowRect, or the tint is offset by the invisible resize border.
- Make the shield per-monitor DPI aware, version 2, or it drifts on scaled or mixed-DPI displays.

### Edge cases

Hide the shield on minimize, and restore it on MINIMIZEEND. When a third window occludes the target, the shield must be covered too. The z-order rule above gives this: on EVENT\_OBJECT\_REORDER the shield moves back to just above the target, which is below the third window. Also keep a tray icon that shows the state and opens the control window with the controlled apps. Use one shield per controlled top-level window, so child dialogs are also covered.

### The Esc handoff

Esc must work when the shield does not have focus, because it never does. Do not register Esc with RegisterHotKey. A hotkey takes the key from every app, so the person could not leave fullscreen in the video they watch. Use a WH\_KEYBOARD\_LL hook that takes Esc only while a controlled window is in front, and passes it on otherwise. Add an always-on kill switch on Win+Shift+Esc, registered with RegisterHotKey, for when no controlled window is in front. Run both in the broker process, on a dedicated thread, so a blocked UIA call or a blocked hook cannot stop the escape. That thread has only these jobs: catch Esc and the kill-switch combination, flip every g\_sessionActive to false, close the shields, and revoke the capabilities.

The first Esc pauses. It freezes Claude, removes the shields, hands the app back, and keeps the session for resume. A hold or a double-tap aborts. It also ejects the DLLs and releases the locks. A click on the shield behaves as a first Esc.

### Role separation

The shield shows a lock, but it is not a security boundary. It covers the window, but it does not stop Alt+Tab, Win+D, the taskbar, or a global hotkey from a move of focus underneath it. Its job is clarity and intent capture for a person who cooperates on their own machine. The real protection against stray focus changes is the WinEvent tracking and the foreground hook, not the tint.

An optional drawn cursor helps. Layer an orange cursor inside or above the shield, so the person sees where Claude clicks inside the clearly locked region. This is the native-window equivalent of the Claude-in-Chrome cursor.

## Threat model

This section names the assets, the trust boundaries, and the main threats. WinMCP runs on the person's own machine and with the person's own rights, so the design cannot depend on the OS to contain it. The consent model, the visible indicators, and the audit log carry that weight instead.

### Assets to protect

- The person's foreground work, and their real keyboard and mouse input.
- Every window and app that the person did not grant.
- System settings, files, and credentials.
- The person's ability to stop the agent at any moment.

### Trust boundaries

- The person is the principal. The machine and the OS are trusted.
- Claude is a semi-trusted driver. It acts only inside a granted capability, and the server logs every action.
- Applications are untrusted. A controlled app must not widen its own grant or forge an approval.
- Other processes and the network are untrusted.

### Threats and mitigations

| Threat | Mitigation |
| --- | --- |
| Confused deputy: the agent acts on a window it was not granted, such as a bank tab. | A capability is bound to {HWND, PID, image path, window class}, so a grant on one window does not cover another window of the same app, and it is re-validated at run time. |
| TOCTOU on a recycled HWND: the handle now points at a different window. | The same capability check rejects a handle that no longer maps to the granted PID and class. |
| A controlled app forges its own approval by drawing over the prompt. | The approval UI renders where a controlled app cannot paint, and it shows the resolved target. |
| Alert fatigue: the person approves without reading. | Consent is coarse-grained, one gate per target. The shield keeps the state visible, and the audit log records every action. |
| Privilege escalation: the agent injects into a new or elevated process, or changes a system setting. | The server prompts again on a new process, an elevation, or a file change, and on the first change of each kind of system setting. Each setting change keeps an undo record on disk. UIPI blocks injection into an elevated process. |
| Loss of control: a blocked hook or a stuck action stops the person from taking back the machine. | The kill switch runs in the broker on a dedicated thread. The first Esc pauses, and a hold aborts. |
| The injection machinery is abused, or another tool cannot tell it from malware. | The g\_sessionActive flag is time-boxed and audited, the broker and DLLs are code-signed, and a resident DLL stays benign until an approved action. |
| Input capture: the agent reads the person's foreground keystrokes. | The agent reads only granted windows, through UIA and window capture. It does not sit on the real input stream, which the shield enforces. |
| A capture reads sensitive content on screen. | Capture needs no grant, by the person's choice: seeing is free, acting is not. The server audits every capture. The vision cache keeps maps and frames on disk, by the person's choice. A redact pass keeps text that looks sensitive (emails, cards, phone numbers, tokens, long digit runs) out of both. It is a pattern match, so it can miss sensitive text that looks plain. |

### Out of scope

WinMCP is not a sandbox. It does not defend against a compromised OS, kernel-level malware, or a person who wants to harm their own machine. It also does not stop an EDR product from a flag on the injection, so plan to whitelist the signed binaries.

## Permission and trust model

Least privilege for a tool with this much reach needs specific mechanisms, not just a prompt on each high-risk action.

- **Capability handles, not raw HWNDs.** When the person grants "work on Notepad", the server mints a token bound to the set {HWND, PID, image path, window class}. The HWND alone is not enough, because Windows recycles HWNDs. The PID, image and class alone are not enough either, because every window of a browser shares them, so a grant on one Chrome window would cover the bank tab in another. Every action presents a capability, and the server re-validates it at run time (the HWND still maps to the same PID and class). A dialog that a granted window owns, in the same process, is covered by that grant. This removes the confused-deputy problem (granted Notepad, acts on a bank tab), and it removes the TOCTOU risk on a recycled handle.
- **Consent granularity, to avoid alert fatigue.** Capture needs no consent. The first action on a window opens the prompt, and later actions on that window do not. Injection into a process is a one-time, high-consent gate per target. After the DLL is in, do not prompt again per keystroke. Instead, keep the ongoing state visible (the shield), and log every action for later review. Prompt again only on a privilege escalation, a new process, a file change, or the first change of a kind of system setting.
- **Setting grants.** A system setting is not a window, so it has no capability token. The grant is for one kind of setting, such as desktop icons or the wallpaper. By default the first change of each kind asks, and the grant lasts the session, like a window grant: until the server stops, the person revokes it in the control window, or the kill switch fires. The person can choose instead that every change asks; that choice belongs in the future settings window. The prompt names the setting and what this change does, and every change keeps an undo record, so a grant never means a change that cannot be taken back.
- **Un-spoofable prompts.** The approval UI shows the resolved target: the real window title, the process image path, and a semantic description of the action. It renders where a controlled app cannot paint over it. If it did not, a controlled app could draw over the prompt and force its own approval.
- **A kill switch that cannot fail.** A global hotkey on Win+Shift+Esc (not plain Esc, see "The Esc handoff") releases every lock, ejects every DLL, and revokes every capability. It runs in the broker, on a dedicated thread, so a blocked hook cannot stop it.
- **Time-boxing and an audit log.** A grant lasts for the session by default: until the server stops, the person revokes it, or the kill switch fires. The person will pick a shorter time in a settings window, and capabilities then expire on their own. A wallpaper change is one log entry. An injection is a prominent one. The whole session is replayable.

One blunt fact shapes this design. An injected DLL that fakes focus and posts keystrokes is, mechanically, the same capability that a keylogger or an input injector uses. Nothing in the code tells them apart. The legitimacy lives entirely in the consent model, the visible indicators, the audit trail, and the fact that this is the person's own machine. So make these four things central to the design, not additions on top. Also code-sign the broker and the DLLs, so EDR treats them as known. Expect to whitelist them anyway.

## Architecture and implementation

WinMCP has six components, all written in Rust.

- **Broker process.** It owns the permission system, the capability tokens, the global kill-switch hotkey (on a dedicated thread), the audit log, the IPC to the injected DLLs, and the choice of the 32-bit or 64-bit helper DLL by target bitness, with the 32-bit helper process that installs the hook into a 32-bit target.
- **Injected DLL (x86 and x64 builds).** It holds the MinHook foreground hooks, the WH\_CBT focus veto, and the background SetFocus with posted input. The g\_sessionActive flag, flipped over IPC, gates all of it.
- **World-model service.** It holds the window inventory, the UIA tree cache diffed on WinEvents, the COM object-model adapters, the desktop scene graph, and the vision map from PaddleOCR and a box-detection model.
- **Overlay and shield service.** It holds the layered tracking windows, the shield position from the DWM frame bounds, the re-position on each WinEvent, the capture exclusion, and the optional drawn cursor.
- **MCP surface.** It exposes the semantic intent tools, resolves each to the cheapest action tier, and gates each at the resolution point.
- **Control UI (Slint).** It renders the approval prompts, the grant and revoke screens, the session controls, and the audit-log viewer. It runs inside the broker process, so every prompt comes from the same trusted code that holds the grants, and it calls the core through typed Rust callbacks, not IPC.

```mermaid
flowchart TD
  claude["Claude agent"] -->|semantic intent| mcp["MCP surface"]
  mcp --> gate["Resolve and permission gate"]
  gate --> wm["World-model service"]
  gate --> broker["Broker process"]
  gate --> shield["Overlay and shield service"]
  gate -->|approval request| ui["Control UI, Slint"]
  person["Person"] -->|approve, revoke, Esc| ui
  ui --> broker
  broker -->|IPC| dll["Injected DLL, x86 and x64"]
  wm --> win["Windows APIs: UIA, COM, WinEvents"]
  dll --> win
  shield --> win
```

Each intent from Claude passes through the MCP surface to the resolve-and-gate step. That step then drives the services and the injected DLL against the Windows APIs.

### Stack

The stack is a Rust core with a Slint UI. Every component, from the broker to both injected DLLs, lives in one Cargo workspace on the windows crate. The windows crate covers DirectComposition, Windows.Graphics.Capture, the WinEvent hooks, and the UIA COM interfaces. This makes WinMCP a natural extension of the earlier MCP bridge work. The injected DLL is the part where the bitness and the IPC decisions get tricky, so fix its design before the UIA layer.

**UI layer: Slint.** Slint draws the Control UI only. Its markup compiles to Rust, so the UI shares types with the core and ships in the same binary with no runtime. Where Slint does not expose a window style a prompt needs, take the HWND from Slint's winit backend and set the style through the windows crate. Exclude the broker's own windows from every action tier, so Claude cannot approve its own prompt through UIA.

The shield stays raw Win32. It is a set of layered, per-target windows, drawn with UpdateLayeredWindow for now; DirectComposition can replace that if the drawn cursor needs it. They catch clicks and move on every WinEvent, which is not a job for a UI toolkit.

**Why not C#.** C# has the best COM story on Windows: `dynamic` makes late-bound IDispatch calls into the Shell and Office object models trivial. That one gain does not pay for the rest:

- The injected DLLs must be native code. C# would split the system into two languages with an IPC contract between them.
- NativeAOT, the only way to ship without a .NET runtime, does not support built-in COM interop or `dynamic`. The COM advantage disappears in the build we would ship.
- Without NativeAOT, every install carries a .NET runtime, and a GC pause in the broker can delay the kill switch and the shield tracking.

**The COM cost in Rust.** The windows crate gives typed vtable calls for early-bound interfaces such as IDesktopWallpaper and the UIA interfaces. Late-bound object models need hand-written IDispatch calls through GetIDsOfNames and Invoke. Write one thin dispatch helper in the COM adapter layer, and keep that cost in one place.

### Build order

1. The tier-1 UIA path and the shield first. This covers most apps, and it never touches the person's cursor.
2. The COM adapters next, for the demo.
3. The injection tier last, for the apps that gate on focus.

## Prior art and the contribution

Several projects solve parts of this problem. WinMCP combines the parts that no shipped product combines.

| Project | What it does | Gap |
| --- | --- | --- |
| Cua no-foreground contract ([cua.ai](https://cua.ai)) | Operates an app without a change to the front app, the real cursor, or the target's z-order. It addresses a process, window, element, or message queue directly. | It keeps the real foreground, so it has no per-process GetForegroundWindow hook. The injection tier is beyond what Cua ships. |
| agent-eyes ([github.com/jellythomas/agent-eyes](https://github.com/jellythomas/agent-eyes)) | An accessibility-tree MCP server with 28 tools and a "shadow mode" to control Chrome in the background. | Shadow mode is Chrome-only, through CDP. Nobody extended it to native apps through injection. |
| UI Automata ([automata.visioncortex.org](https://automata.visioncortex.org)) | The world-model half, as a "shadow DOM" cache of the live UI, with per-access liveness checks. | It reads only. It does not act in the background, and it does not fake the foreground. |
| Microsoft Agent Workspace / Copilot Actions | Gives the agent its own desktop and a separate account, with runtime isolation and scoped authorization. | The opposite bet: a separate desktop, so it never solves the one-cursor and one-foreground problem. |
| CliGate | A scheduler: a desktop resource lock with one holder, and the others wait. | It confirms the one-cursor problem is real, but it does not keep the agent off the real input stream. |

The verdict: the world model, background action in the general case, and browser-only shadow mode all exist already. Three parts belong to no shipped product:

- the drawn native-desktop cursor tied to a background driver,
- the shield-overlay window lock, and
- per-process GetForegroundWindow faking through injection.

WinMCP wires all three into a consent-gated productivity agent that shares the person's real desktop. That last part is the real contribution. The serious players avoid injection, because it is hard to tell apart from malware. That same fact is why the consent, the indicators, the audit, and the code signing are not optional polish.

## Open questions and next steps

Five questions are open for the implementation phase, and one tool is planned.

- The capability-token schema and the broker/DLL IPC contract. This is the tricky part, with the bitness and the lifecycle.
- The exact pause-and-abort state machine, and the session-resume semantics.
- The apps to target first for the injection tier. The per-window-class probe results drive this choice.
- The vision map: which app to test it on (Prism Launcher was the first idea, but it is a Qt 6 app, and Qt has its own UIA support, so check its tree first), how to explore an app safely, and whether the redact pass needs more patterns.
- The plan to code-sign the broker and both DLLs, and to whitelist them for EDR.

Planned: a tool that inspects an .exe or .dll file and returns its icons, its metadata, and similar details. Reuse the code from [github.com/Advik-B/dlli](https://github.com/Advik-B/dlli) rather than write it again.

---

This whitepaper restates the WinMCP design handoff for this project. The prior-art references (Cua, agent-eyes, UI Automata, Microsoft Agent Workspace, CliGate) come from that handoff. This document does not verify them independently.
