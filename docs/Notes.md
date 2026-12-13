# Notes

What each platform actually does — measured by running the app, not read in documentation. Every entry here is a
constraint on what the app can be, and each has a comment at the relevant code.

For the code written in response to these, see [Workarounds.md](Workarounds.md). To get the project running, see
[Development.md](Development.md).

When you add an entry, say what was measured and on what. An entry that states only its conclusion cannot be checked
later, and one of these was wrong for exactly that reason.

## Webviews and the page

- **`on_navigation` fires for every frame** on wry's WebKitGTK backend, so a host allow-list there rejects legitimate
  third-party iframes.
- **`window.Notification` is unusable in all three webviews.** WebKitGTK denies permission (`requestPermission()` →
  `"denied"`), WKWebView has no such API, and WebView2 drops notifications silently.
- **A hidden window is inert, not merely invisible.** Chat's router does nothing while the page is hidden, and Chat does
  not render its navigation either — so the DOM the unread count scrapes is absent and the count reads zero, exactly
  when the tray is the only thing the user can see.
- **The sidebar was rebuilt, and the old count selectors match nothing.** Seen 2026-09-24, identically with the macOS
  and the Linux user-agent: the sidebar reads Shortcuts / Direct messages / Spaces, and the page has no `role="group"`
  sections and no sidebar `role="heading"` at all — the one heading is Google's top bar. Renaming "Chat" to "Direct
  messages" in the selector did nothing (0 sections matched). Each section is now `div[data-section-type]` (1 Direct
  messages, 2 Spaces, 10 Shortcuts), and its header toggle's `aria-labelledby` names two ids, the label and then the
  count. The count read zero with the window in front — no dock badge, no title count — while the favicon-driven tray
  dot kept working, so nothing looked broken; `chat.js` now logs a warning when the two disagree for 30 s.
- **Reading the unread count costs about 2 ms, and on demand it runs a fifteenth as often.** Measured 2026-10-20 on
  Mint 22.3 / WebKitGTK 2.52.6, signed in, with the stats line cut to two minutes: idle, 9 reads per 2 min (the 15 s
  rescan plus the odd change) against the old poll's 120; 24–25 while messages arrived and were read; the slowest read
  2 ms on a page of 4,800–7,000 elements. A message moved the favicon dot and then the count within a second, window up
  or in the tray. So the old poll was not expensive on a fresh page — about 0.2% of one core — and it does not explain
  `WebKitWebProcess` growing to 3 GB over a day. That is Chat's own heap: anonymous memory, gone on a reload.
- **WebKitGTK's failed-load page has no styling whatsoever.** It is built as `<html><body>%s</body></html>` and that is
  the whole template — confirmed by reading it out of the shipped `libwebkit2gtk-4.1`: one line of unstyled text and no
  way to retry. (While the window had a dark `background_color`, that line rendered black on black.) wry
  exposes no `did-fail-load` equivalent for Rust to hang a replacement on. WKWebView leaves the document empty and
  WebView2 draws its own styled page.
- **That page is a near-dead end.** Measured by pointing `APP_URL` at a local port with nothing on it, then starting a
  server there once the load had already failed:

  | from inside the error document | result |
    |---|---|
  | `<a href>` at the URL that failed | click lands, handler runs, page never moves |
  | `location.href = location.href` | nothing |
  | `location.reload()` | nothing |
  | `location.href = <any other URL>` | navigates immediately |
  | `invoke(...)` | rejected: *"Origin header is not a valid URL"* |

  Tauri's IPC **is** injected there (`__TAURI_INTERNALS__` and `__TAURI__.core` both present), but the document has an
  opaque origin — `location.origin` is the string `"null"` — and Tauri rejects that before it looks at a capability, so
  no `remote.urls` entry can open it. The same opaque origin makes `isCrossOrigin` call every link on the page external.
- **`navigate` from inside `on_page_load` re-enters the webview.** `send_user_message` dispatches inline when already on
  the main thread, and `on_page_load` *is* the main thread, inside WebKit's own `load-changed` handler.
  `run_on_main_thread` is no escape — it goes through the same function.
- **An ACL rejection leaves a page's links dead.** The capability names `mail.google.com` and `chat.google.com`, so
  `invoke` from any other origin is refused. An initialization script runs on every top-level document — Tauri's own
  docs say so and recommend checking `window.location` — so the script is *there* on an uncovered origin whatever it
  does; what it must not do is call `preventDefault()` and then swallow the rejection. Worst case, reported: signed out
  on a Google marketing page, where "Sign in" is the only way back. `location.origin` is the right thing to branch on
  because it is what Tauri itself checks, so "the bridge will answer" and "this is Chat" cannot disagree.
- **wry has no window-open handler.** A `target="_blank"` link or a `window.open` call opens nothing at all — not a
  window, not a tab, not the current one. This is why link hand-off is the one piece of `chat.js` that still runs off
  the Chat origins: everything else there is either refused by the ACL or has no page to act on.
- **`set_zoom` is a full relayout of the page, and it gets worse the more you ask.** Measured on Mint 22.3 / WebKitGTK
  2.52.6, driving `menu_action` from the console on a signed-in Chat page:

  | what was asked | cost per call |
    |---|---|
  | one step, 1.0 → 3.0 | ~168 ms |
  | the same step once the level had clamped | ~5 ms — nothing to lay out |
  | the level moved 200 times in a row, alternating | 456 ms rising to **1495 ms** |

  The degradation under repeated oscillation is WebKit's, not ours; it does not recover within a run. Applied
  synchronously, 200 alternating calls held the main thread for **246 seconds**. Coalescing the application (see
  Workarounds) brought the same loop to 70 s, and it is the relayouts that remain, not the writes — a rate limit on the
  requests would not have touched it, because each call was already waiting 1.2 s for the relayout it had just asked
  for.
- **WebKitGTK drops images from the paste event.** Measured on Mint 22.3 / WebKitGTK 2.52.6, in the signed-in app and in
  a bare WebKitGTK view with wry's settings, pasting a PNG that was verifiably on the clipboard: the event fires, and
  `clipboardData` has no types, no items and no files. Text arrives normally. The result is the same whichever process
  owns the clipboard and whether or not `javascript-can-access-clipboard` is on. `navigator.clipboard.read()` called from
  inside a real Ctrl+V returns the image as `image/png` without any permission prompt; called with no user gesture it is
  refused with `NotAllowedError`.
- **A file dropped on the window never reaches the page as a file.** Tauri's drag-drop handler is on by default and
  claims the drop to emit its own event, so the page gets no `drop` at all — on every platform, issue #9. With it
  disabled, measured on Mint 22.3 / WebKitGTK 2.52.6 dropping an image from Nemo: the page gets `dragenter` and `drop`,
  but `dataTransfer` holds `files=0` and only `text/uri-list` and `text/html`, so Chat ignores it and the composer
  pastes the file's path as text. That is a WebKit regression, not ours: since 303828@main
  `DataTransfer::allowsFileAccess()` is false on every port but Cocoa
  ([WebKit bug 323277](https://bugs.webkit.org/show_bug.cgi?id=323277), and
  [320301](https://bugs.webkit.org/show_bug.cgi?id=320301) for the same in Epiphany). Disabling the handler is still
  what macOS and Windows need; on Linux, attach through the upload button until a WebKitGTK release carries the fix.
  **Not built, a possible fix:** keep Tauri's drag-drop handler on for Linux only. It gets the real paths from the
  desktop's own drag and drop, not from the page, so Rust can read those files and hand the bytes to `chat.js`, which
  replays them as a paste into the composer — the same untrusted paste Chat already accepts for images. Costs: Chat's
  own drop-zone highlight is gone on Linux, files other than images through paste are unmeasured, and large files cross
  the IPC bridge.
- **The camera and mic are refused until the host says yes.** WebKitGTK routes `getUserMedia` through
  `permission-request`, and wry 0.55 connects nothing to it. Measured in the app: `enumerateDevices` listed the devices,
  `getUserMedia` failed at once with `NotAllowedError` and no prompt; with the request allowed, both tracks opened and
  every device had a label. `enable-media-stream` is already on by default in 2.52 and made no difference either way.
  WebKitGTK's separate device-info request, which the first handler also allowed, was never asked: across every camera
  session in the log, September to November, not one appeared. The device names come with the camera grant itself.
- **WebKit's loaded spelling languages are the truth; the requested ones are not.** Measured on Mint 22.3 / WebKitGTK
  2.52.6 with `aspell-en` and `hunspell-en-us` installed: asking for `["en_IN", "en_US"]` loads both, because Enchant
  falls back from `en_IN` to Aspell's generic `en` (it accepts both *colour* and *color*). Asking for
  `["de_DE", "en_US"]` with no German dictionary loads `["en_US"]` alone, with no warning from WebKit. Enchant lists
  only Aspell dictionaries here (`enchant-lsmod-2 -list-dicts`), so the Hunspell package is not what answers.
- **WebRTC is not in Ubuntu's WebKitGTK build, so calls cannot work in-app.** `typeof RTCPeerConnection` is `"undefined"`
  in the app, and stays `"undefined"` in a bare view with `enable-webrtc` switched on. The 2.52.6 library
  (`2.52.6-0ubuntu0.24.04.1`, also what Mint 22 ships) contains no reference to GStreamer's `webrtcbin`, which WebKitGTK's
  WebRTC runs on. No setting of ours can change that.
- **Chat's video and voice messages cannot be recorded, twice over.** Chat constructs `MediaRecorder` with
  `mimeType: "video/webm"` (or `audio/ogg; codecs=opus`) even after `isTypeSupported` has told it WebKit records only
  MP4 — so the constructor throws `NotSupportedError` and the timer never starts. Forcing an MP4 type gets it recording,
  but the file is **0 bytes**: WebKit's recorder never receives a single audio sample (`Source element hasn't prerolled
  yet` in `webkitmediarecorder`, left 6 s). Measured in the app with the real mic, and in a bare WebKitGTK view with an
  oscillator track; a video-only H.264 recording from a canvas produced 25 KB in 2 s, and every combination with audio
  in it — AAC or Opus, with or without video — produced nothing. Swapping the type in `chat.js` would only turn "does
  not start" into "sends an empty file", so it is not done.

  Re-measured 2026-11-26, Mint 22.3 / WebKitGTK 2.52.6, signed-in app plus a bare WebKitGTK view:
  - **Chat now asks for MP4 for video** (`video/mp4;codecs=avc1,mp4a.40.2`), so the recorder starts and the timer runs.
    Voice messages still ask for `audio/ogg; codecs=opus` and still throw.
  - **The preview is black because Chat opens the camera twice.** WebKit lists one physical camera under two providers
    (`v4l2` and PipeWire). The first `getUserMedia` takes `/dev/video0` through `v4l2src`; the second starts a PipeWire
    pipeline on the same device, which fails with `error set output format: -16 (Device or resource busy)`. Its track
    stays `live` and never delivers a frame (`readyState 0`, `0x0`), so the recording is 0 bytes and the send fails.
    Reproduced in the bare view: a second request for the same camera while the first is open gets no frames, and a
    `clone()` of the open track gets 1280×720 frames.
  - **Sound is still the blocker.** On a live camera track, video-only `video/mp4;codecs=avc1` recorded 3.7 MB in 3 s;
    the same with audio, and audio-only `audio/mp4`, recorded 0 bytes. WebKit logs that `isofmp4mux` (gst-plugins-rs,
    not packaged for Ubuntu 24.04) is missing and falls back to `mp4mux`.
  - **The pieces for a recorder of our own work.** The mic delivers sound to WebAudio (peak 0.037 over 3 s, every read
    non-zero). WebCodecs is present: `AudioEncoder` supports Opus, AAC, FLAC and Vorbis, `VideoEncoder` supports H.264,
    VP8 and VP9, and 2 s of mic audio fed through a `ScriptProcessorNode` encoded to 97 Opus packets, 14 KB.
    `MediaStreamTrackProcessor` is undefined, so video frames would have to come through a `<video>` and a canvas.
  - **Not built, a possible fix (Linux only, in `chat.js`):** (1) when Chat asks for a camera that is already open,
    answer with `clone()`s of the open tracks instead of a second capture; (2) stand in for `MediaRecorder` on the
    types WebKit cannot record — mic through WebAudio into `AudioEncoder`, wrapped as Ogg Opus for voice messages
    (small); camera frames drawn from a `<video>` into a canvas, `VideoEncoder` H.264 plus `AudioEncoder` AAC, written
    as MP4 for video messages (several hundred lines). Voice first: it proves whether Chat's servers accept a file we
    wrote. Unknowns: that acceptance, the CPU cost of encoding, and Chat changing the recorder it calls.

## Sign-in

- **Sign-in hops through a country domain** (`accounts.google.co.in/SetSID` and its equivalents). Treat one as external
  and the browser finishes the login instead of the app.
- **A sign-out can land on an advertisement.** `accounts/Logout?continue=<APP_URL>` follows the continue parameter, and
  Google then decides — not consistently — whether a session-less visit gets the sign-in form or
  `workspace.google.com/intl/en-US/gmail/`. The advertisement is a dead end: **History → Go to Chat** bounces off the
  same redirect. Verified by pointing `APP_URL` at the advertisement for one run.
- **Google serves a degraded experience to browsers it does not recognise**, and `accounts.google.com` is actively
  hostile to them. WebKitGTK identifies as Safari on Linux, which trips this.

## Notifications

- **Chat's notifications carry no click handler.** Real ones arrive through `ServiceWorkerRegistration.showNotification`
  (logged as `source=sw`) with neither an `onclick` nor a listener, so dispatching a click on them does nothing: the
  real handler is the service worker's own `notificationclick`, which the page cannot reach.
- **There is no per-conversation URL to navigate to instead.** Measured on Ubuntu 26.04 with real messages: the payload
  carries a `tag` shaped `<per-message id>/<sender user id>`, whose second field is stable per sender and whose first
  changes with every message —

  ```
  tag=Xvr7Ku2rBq8/100361636183453074426
  tag=_aaFZj4pHik/100361636183453074426     same person, three messages
  tag=aS8iqASaHUg/100361636183453074426
  ```

  so it names the *sender*, not the conversation. And the document URL never moves off
  `chat.google.com/u/0/app/home` while you walk between conversations — confirmed in the app's inspector and in a stock
  browser, so it is not a webview artefact. This is why a notification click raises the window and stops there, and why
  **Copy Current URL** can only return the app root. Opening the right conversation would mean driving Chat's own
  in-page router, and the service worker holds the only handle on it.
- **`tauri-plugin-notification` reports desktop clicks since 2.6.0**, despite older docs calling its action API
  mobile-only. `Notification::on_action` (or the JS `onAction`) gets a `tap` action carrying the notification's data,
  id included. Two conditions are easy to miss: only notifications shown *after* a handler exists are tracked, and on
  Windows only a click while the toast is on screen counts, not one from the Action Center. Underneath it is
  `notify-rust`'s `wait_for_response`: on Windows a thread per toast until it is clicked or times out; on macOS
  (`NSUserNotification` backend, the default) a synchronous send that blocks until click or close.
- **A notification "activation" is indistinguishable from a real click.** If a desktop's notification service invoked
  `default` on expiry, the window would rise after every message.
- **GTK3 does not scale a themed icon down to the size asked for.** `Gtk.Image.new_from_gicon(ThemedIcon, DIALOG)` —
  exactly what `xfce4-notifyd` 0.9.4 and 0.9.7 do for a notification's `app_icon` — with the app's icons in hicolor at
  32, 128 and 256@2 drew **128×128** under hicolor, Adwaita and elementary-xfce-dark; with a 48px file added, 48×48; with
  64px instead, 64×64. So the fix has to be an exact 48. Papirus hides it entirely by shipping its own `google-chat`
  icon, which `ThemedIcon`'s default fallbacks reach. Measured on Mint 22.3 in an offscreen GTK window, since
  `xfce4-notifyd` is not installed here.
- **`notify_rust`'s `show()` is expensive enough to stall the main thread.** Measured against gnome-shell 50.1 over 25
  `Notify` calls: median 48 ms, p90 86 ms, **max 520 ms**. Tauri runs synchronous commands on the main thread, which on
  Linux also draws the window's own titlebar buttons.
- **`wait_for_action` costs a thread *and* a D-Bus connection for as long as the notification is on screen.** The cost
  therefore tracks what is sitting undismissed, not what has been delivered. Measured on Mint 22.3 / Cinnamon with a
  burst of 60 and nothing dismissed: threads went 44 → 85, settling at 81 while 18 popups remained, made up of 18
  `notif-wait` and 19 `zbus::Connection` threads plus tokio workers. RSS moved 192 → 197 MB, so this is threads and
  descriptors rather than memory. Everything returned to 44 the moment the tray was cleared — **not a leak**, an
  unbounded cost for being away from the desk while a channel is busy. The realistic trigger is an overnight backlog,
  not a hostile page.
- **Plasma plays no sound for an anonymous notification.** Its event on Plasma 6 is `Action=Popup` with no `Sound=`;
  the `desktop-entry` hint fixes it. See Workarounds.md.

## Keyboard and menus

- **GTK menu accelerators do reach the app**, and GTK consumes them before the webview sees the key — so `chat.js` never
  gets a keydown for anything the menu claims, and the two paths cannot double-fire. Measured on Mint 22.3 / Cinnamon /
  X11, idle machine, focus verified inside the webview before and after every keystroke, reproduced on a second run:

  | key | result |
    |---|---|
  | Ctrl+Q | `menu: quit`, process exits |
  | Ctrl+W | `menu: close-to-tray`, window unmapped |
  | Ctrl+= ×3 | three `menu: zoom-in`, stored zoom 1.3 — *one* step per press |

  Any *new* menu accelerator therefore takes that key away from the page. Ctrl+F stays in `chat.js` because no menu item
  claims it.

  **Tauri drops an unparsable accelerator string in silence** — it parses with `.parse().ok()`. `"CmdOrCtrl+Plus"` is
  not a name muda accepts (`Equal`, `Minus` and `NumpadPlus` are; bare `Plus` is not), and an item built that way has no
  shortcut and a blank label rather than an error.
- **Windows menu accelerators are decoration.** Tauri does register the table — muda builds an `HACCEL` and
  `tauri::app` installs a `msg_hook` calling `TranslateAcceleratorW` — but that hook only sees messages reaching tao's
  message loop, and while the webview has focus, which is always, WebView2 has them instead. Measured on Windows 11
  26200 (VirtualBox guest, no 3D, WebView2 152.0.4191.66) with synthetic keystrokes, window checked foreground:

  | key | result |
    |---|---|
  | Ctrl+W | window still visible, no `menu:` line |
  | Ctrl+Q | process still alive, no `menu:` line |
  | clicking the same items | `menu: close-to-tray`, `menu: quit` — so the handler was never the problem |

  The Win32 menu itself is correct: `GetMenuStringW` reads back `Close to Tray\tCtrl+W`, `Quit\tCtrl+Q` and
  `Zoom In\tCtrl+=`, and Windows draws all three.
- **WebView2 reserves no key at all.** Measured against a local probe page: `ctrl+w`, `ctrl+q`, `ctrl+=`, `ctrl+-`,
  `ctrl+0`, `ctrl+f`, `ctrl+shift+w`, `ctrl+shift+q`, `ctrl+m`, `ctrl+h`, `ctrl+shift+h`, `alt+home`, `f11`, `ctrl+n`,
  `ctrl+t` — every one arrived at a `keydown` listener. So **choosing a different shortcut fixes nothing.** What limits
  page-side forwarding is the ACL: it works only on an origin the capability names, so it is dead on the sign-in page.

  `SetHandled(true)` on `AcceleratorKeyPressed` really does take a key off the page rather than merely suppressing
  WebView2's own default — verified against the probe: with the hook installed it sees Ctrl+= and does **not** see
  Ctrl+W. `wry`'s `with_browser_accelerator_keys` is not the answer even if Tauri plumbed it through (it does not; only
  `additional_browser_args` reaches wry from `tauri` 2.11) — it disables WebView2's *own* browser shortcuts, which were
  never in the way.
- **Chat keeps its search input in the DOM behind a collapsed button.** Measured on the signed-in page with the box
  shut: `input[name="q"]` is present — count 1 — and not visible. The `[role="search"]` landmark holds the input and
  three buttons, of which exactly one is visible:

  ```
  buttons  0:Close search/vis=false/w=0x0  1:Clear search/vis=false/w=0x0  2:Search chat/vis=true/w=42x46
  ```

  "the visible one" identifies the button without reading `aria-label`, which is English here and something else
  wherever the app is used in another language. A plain `.click()` opens it; no synthetic pointer sequence is needed.
  The box takes about **300 ms** to draw on a software-rendered desktop, and **Chat closes it again when nothing inside
  is focused** — so a retry budget counted in frames rather than wall-clock expires first and the shortcut appears to do
  nothing at all.
- **Undo and Redo do not exist on Linux as predefined items.** muda documents them Unsupported, so `.undo()` and
  `.redo()` add nothing and the Edit menu opens with Cut.
- **muda's Fullscreen item is macOS-only, and Windows draws it anyway** — an item that does nothing when clicked. Linux
  renders nothing.
- **`Menu::get` searches the top level only**, so every check item under Preferences is invisible to it. Rebuilding the
  whole menu with `set_menu` gets every tick right, but GTK answers it with one *"no accelerator installed in accel
  group"* warning per accelerator, every time.

## The Linux desktop

- **`Window::set_badge_count` works on Ubuntu and nowhere else in this family.** tao `dlopen`s `libunity` and returns
  early unless `unity_inspector_get_unity_running()` is true — that is, unless something owns `com.canonical.Unity` on
  the session bus. Ubuntu Dock owns it and `libunity9` ships as a dependency of `nautilus`; Cinnamon, XFCE, MATE and
  plain GNOME have neither half and the call is silently inert. Verified on 26.04 by watching the bus:

  ```
  member=Update  string "application://Google Chat.desktop"
    "count" → int64 1    "count-visible" → boolean true
  ```

  The desktop id is derived by Tauri from `productName`, so it matches the entry the deb installs only as long as the
  two agree — rename one without the other and the badge quietly stops.
- **Emitting the LauncherEntry signal ourselves is not a way round that.** The obvious workaround — skip tao and
  `libunity` and put `com.canonical.Unity.LauncherEntry.Update` on the session bus directly — fails, because on Cinnamon
  nothing is listening for it. Measured on Mint 22.3 / Cinnamon / X11 on 2026-09-09, with the app running and the
  signal sent by hand:

  ```
  gdbus emit --session --object-path /com/canonical/Unity/LauncherEntry \
    --signal com.canonical.Unity.LauncherEntry.Update \
    "application://Google Chat.desktop" "{'count': <int64 42>, 'count-visible': <true>}"
  ```

  The dock did not change. The signal was not the problem: `dbus-monitor` caught it on the bus intact — right path,
  right interface, `count` 42 — and the desktop id matched the installed `Google Chat.desktop`, whose
  `StartupWMClass=google-chat-tauri` matches the window's own `WM_CLASS`. So the protocol is simply unimplemented in
  Cinnamon's panel, which is the dock here; Plank, Docky and Cairo-Dock do implement it, and none of them was running.
  Nothing owned `com.canonical.Unity` and `libunity` was not installed or mapped into the process, exactly as the entry
  above predicts.
- **A count on the Cinnamon dock icon is notifications, not unread messages.** It counts popups that have not been
  dismissed, so it tracks the notification tray and nothing else. Worth knowing because it looks precisely like the
  badge working — the number appeared during a notification burst and read 18, which was the number of popups still on
  screen. It cannot be borrowed as an unread indicator either: holding *N* notifications open to mean *N* unreads is
  the waiter-thread cost in `features::notifications` by design, and dismissing any one of them would make the number
  wrong.
- **The Linux tray's click events come from tray-icon's ksni backend, not the default one.** libappindicator delivers
  none; ksni delivers a real `TrayIconEvent` on left click. See Workarounds.md.
- **A minimised window cannot be deiconified on Cinnamon.** `unminimize()` reaches `gtk_window_deiconify` and the window
  stays iconic however often it is asked — measured, `WM_STATE` never leaves 3. And tao refuses to focus a window it
  still believes is minimised, learning otherwise only when the window manager confirms the deiconify, which is after
  the call returns.
- **On Wayland the app cannot raise itself.** An application there cannot *take* focus, only *receive* it: the
  compositor hands out an xdg-activation token in response to a user input event, and an activation without one is
  declined. `set_focus` is tao's `present_with_time(GDK_CURRENT_TIME)`, which carries no token, and neither tao nor
  Tauri expose the protocol. Measured on Ubuntu 26.04 / GNOME 50.1 / Wayland, from the tray's Toggle:

  | window state | result |
    |---|---|
  | minimised | raises and focuses — it is hidden first, so it comes back as a fresh map |
  | visible, unfocused | GNOME posts a *"Google Chat is ready"* notification; the user has to click that |

  Notification clicks are unaffected: gnome-shell activates the app itself and passes a real token.

  Do not widen the hide-then-show to the unfocused case. It works only because compositors still treat a newly mapped
  window leniently, and that is precisely what they are tightening — KWin is switching focus-stealing prevention on and
  making it "gradually stricter as applications are being fixed". It would also cost real behaviour, since hiding a
  *visible* window makes Chat's page inert and flashes the user. `request_user_attention` is no answer either — tao maps
  it to `gtk_window_set_urgency_hint`, and Wayland has no urgency. The honest fix is xdg-activation support in tao.
- **The window's own close, minimise and maximise buttons belong to the app.** mutter offers Wayland clients no
  server-side titlebar, and the window keeps decorations, so GTK draws those three buttons *inside this process* and
  services them on the GTK main loop — confirmed under gdb: thread 1 is `ppoll` → `g_main_context_iteration` →
  `gtk_main_iteration_do` → tao's `event_loop.rs`. The page renders in a separate `WebKitWebProcess` and keeps working
  meanwhile, which is why a blocked main thread reads as "the buttons are broken" rather than "the app is busy".
  `set_unread_count` and the tray menu handler still block it; measure before assuming they are free. KDE Wayland draws
  its titlebar server-side, so this applies to GNOME only.
- **arboard cannot use the Wayland clipboard, and it does not matter.** Every launch on GNOME Wayland warns that neither
  `ext-data-control` nor `wlr-data-control` is supported — mutter implements neither — and falls back to X11. **Copy
  Current URL** still lands in a Wayland application's paste buffer, verified by pasting one. Do not go hunting a
  clipboard bug on the strength of that warning.
- **Naming threads is not cosmetic.** Linux gives a new thread the *creating* thread's name, so an unnamed click-waiter
  inherits `notifications` and the process shows two threads by that name — confusing at exactly the moment you are
  reading a thread list to explain a freeze.

## Storage, restart and HTTP

- **WebKit's storage cannot be deleted from under a live webview.** `clear_all_browsing_data` is asynchronous, and the
  network process writes the cookie jar out again as it shuts down, so a reset-then-restart leaves the user signed in.
- **`AppHandle::restart` is the wrong restart when a plugin owns a lock.** It spawns the replacement *before* plugin
  shutdown, so the new process finds the single-instance name still held, hands its argv to the process on its way out
  and exits — leaving nothing running. It also never returns, which deadlocks a caller on a plugin thread.
- **Tauri's NSIS uninstaller deletes the autostart entry on a manual upgrade.** The tauri-cli 2.12.4 `installer.nsi`
  runs `DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"` unless `$UpdateMode` is
  set, and only `/UPDATE` sets it. The reinstall page's "Uninstall before installing", pre-selected for both upgrades
  and downgrades, runs the old uninstaller and appends `/UPDATE` only if the installer was itself given it. App data
  and `StartupApproved` are left alone. Reported on Windows 11 with 1.6.2.
- **`tauri-plugin-log` already has both targets.** It starts with a stdout target *and* a log-directory target, so pass
  both to `targets()` at once; adding them with `target()` leaves the defaults in place and writes every line twice.
- **`/releases/latest` 404s for a repository that has only ever pre-released.** GitHub documents it as "the most recent
  non-prerelease, non-draft release", so with nothing but pre-releases there is no latest at all — and the 404 is
  indistinguishable from having never released anything. Measured 2026-09-06 with v0.0.1 as a pre-release:
  `/releases/latest` 404, `/releases` one entry. GitHub also orders `/releases` by creation date, so a patch to an older
  line can appear ahead of a newer release.
- **ureq panics mid-request if the TLS provider is not named.** It defaults to Rustls, and if that is not the feature
  compiled in it neither falls back nor errors — it panics, inside the request.

## The test harnesses

- **They drive the real display, so using the machine during a run corrupts it.** They synthesise clicks and keys
  through XTEST against whatever holds focus. Keystrokes that land elsewhere produce a *null* result — no menu events, a
  shortcut that "does nothing" — which reads exactly like a bug in the app, and once produced a confidently wrong
  conclusion about menu accelerators. Each harness checks `dpy.get_input_focus()` is inside the app window before and
  after every synthetic event and aborts loudly if it is not.
- **They only see X11.** python-xlib can observe X11 clients and nothing else, and on a Wayland session GTK picks the
  Wayland backend — so the app has no X11 window and every lookup fails *exactly as if the app never started*.
  `smoke-test.py` and `reset-test.py` pin the app with `GDK_BACKEND=x11`, which on a Wayland session means XWayland;
  they test the X11 path only, and the native Wayland path has to be checked by hand. `smoke-test.py` also runs in a
  sandbox profile, or the developer's own `start_hidden` leaves no window to find and the failure looks identical.
- **A private session bus stalls startup for 25 seconds.** `dbus-run-session` is the quick way to run the app with no
  StatusNotifierWatcher, but GTK's application registration waits out a portal proxy on the fresh bus before Tauri
  reaches `setup` — measured under gdb, `g_application_register` → `g_dbus_proxy_new_sync`, 25s timeout. Give the run
  a minute; a shorter `timeout` kills it silently, with no log line, before anything under test has run.
