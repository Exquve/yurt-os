# Yurt OS design

## 1. Why
Windows and ready-made Linux desktops use a lot of memory even when idle. In Yurt OS, nothing that is not being used should run. Two kinds of PC guide the design:

- **Old PC:** 2nd or 3rd generation Core i5, 4 GB of RAM, hard disk, Intel graphics. Web, video, music, files.
- **New PC:** current CPU, 16 GB of RAM, NVIDIA RTX 50 series. Games.

## 2. Fixed rules
1. **At most 250 MB of RAM when idle**, on every PC. Measured one minute after boot, desktop visible, no app, one Full HD screen.
2. The extra memory the NVIDIA driver itself needs is not counted, but it is measured and reported separately.
3. Modules the user installs may go over the limit. Their memory use is shown before installation.
4. Our shell uses at most 25 MB.
5. A closed panel does not run. The menu, control panel, calendar, Files and Settings load when opened and leave memory when closed.
6. **Follow established standards.** Where Debian, Ubuntu, Windows or macOS have a proven way, such as Chrome's video settings, we use it. A default is not changed because of a short test on one PC.

## 3. Not planned
- Writing our own kernel or building a custom one
- In the first version: TV mode, printing, a light theme, Chinese and Japanese
- Web search in the menu
- Games that need kernel-level anti-cheat

## 4. Options considered

| Topic | Options | Choice and reason |
|---|---|---|
| Base | Own kernel / Alpine / **Debian** | Debian. An own kernel would have no drivers, and Chrome and Netflix are a problem on Alpine. |
| Shell | Existing desktop / existing UI toolkit / **own Rust shell** | Our own. It uses the least memory and the look is fully ours. |
| Low memory | zram / **zswap with disk swap** | zswap. In our tests zram cost 16 MB when idle and zswap about 3 MB, and zswap kept audio alive under pressure where zram did not. |

## 5. System parts

| Part | Used |
|---|---|
| Base | Debian 13, systemd, stock kernel |
| Window manager | labwc |
| Audio | PipeWire |
| Network | iwd and systemd-networkd |
| Bluetooth | bluez; stopped when off, hidden without hardware |
| USB drives | udisks2, started only when needed |
| Shell | Our Rust program |
| Tuning | Transparent huge pages off (saved about 174 MB in our test) |

## 6. Memory budget

| Idle | MB |
|---|---|
| Kernel and reserved | 92 |
| System services | 30 |
| Our shell (target) | 25 |
| Window manager | 23 |
| Audio | 18 |
| Wallpaper | 3 |
| zswap and disk swap | 3 |
| **Total** | **194** |

These figures come from a virtual machine, without a graphics driver. The first run on real hardware, a Core i5 laptop with Intel graphics, measured 221 MB without the shell at 1366x768, or **246 MB** with the 25 MB shell target added. That is under the limit with only 4 MB to spare, so trimming goes on: turning off an unused audio filter service and starting PulseAudio support only on demand saved about 3 MB in the virtual machine. About 46 MB of the measured figure is memory the kernel keeps free by itself.

## 7. Background apps
- **Window closed:** the app quits.
- **Minimised:** the app is suspended, uses no CPU, and its memory is compressed.
- **Left alone:** apps that play sound, download, or have unsaved work. When in doubt, an app is not suspended.
- **How:** apps start in their own systemd scope, and the kernel freezes that scope. It happens after one quiet minute: under 3% of one CPU core, almost no writing or network traffic on the whole computer, and no open sound stream. Unsaved work cannot be detected, but a sleeping app keeps it in memory and is never closed for sleeping.
- **Never:** terminals, our own apps, the app that holds the copied text, and apps switched off in Settings > Apps.
- The task manager shows "Running in background" and "Asleep", with **Stop** and **Quit** buttons.

**When memory runs out:** first compress, then move to disk, then warn in the pill. If that is not enough, the app asking for the most memory is closed. Audio, the window manager and the shell are protected.

## 8. Modules
- A module that is not installed does not exist: no disk space, no memory, nothing in the background. Turning it on downloads it, removing it deletes its files.
- A module can contain modules, at most two levels deep: Game mode > Controller.
- Settings > Modules shows the disk and memory needs before installation.
- **Always included:** bar and pill, menu, control panel, lock screen, Settings, Tasks, Files, viewer, text, video, archives, audio, network, updates.
- **Our own or gone at once:** what opens a file is our own program, or a small tool that runs only while it works. Closed, they use nothing.
- **Modules:** Game mode, Bluetooth, printer, screenshots. Later: TV mode and modules by others.

## 9. Game mode (module, not installed by default)
Starts when a game goes full screen, or by hand. A game is a program whose menu entry says so, or one from Steam. The bar is hidden, other apps sleep (with one screen only, so a chat on a second screen goes on), notifications wait, power switches to "Performance", updates wait. Everything returns when the game closes.

**Controllers (module inside Game mode, not installed by default):** PS4, PS5 and Xbox. Linux' own drivers run them; the module adds a page with the battery and a button test, and the rights Steam needs. Showing them in the pill is planned.

**NVIDIA:** the driver in Debian's own repository does not support the RTX 50 series, so a module offered only on a PC with such a card uses NVIDIA's official Debian repository. Nothing but the driver may come from there, and the signing key ships with Yurt OS. The driver is built on the PC (about three minutes in our test); Secure Boot must be off for now, because the kernel refuses a module it cannot verify. Not yet tested on a real card. Without an NVIDIA card, nothing is downloaded.

## 10. Interface
- **Bar:** three parts, in three styles: Separate / **Joined (default)** / Single. The indicators on the right can be chosen; the default is sound, Wi-Fi and battery.
- **Main idea:** no separate pop-ups. The part of the bar you use grows with a spring motion. A "Reduced" motion setting is available.
- **Smoothness:** 60 frames per second is the target. If an old PC cannot keep up, the glass effect becomes simpler by itself.
- **Pill in the middle:** clock, notifications, volume, brightness, music, memory warning.
- **Volume and brightness line:** white up to 80%, orange above 80%, pale grey for the rest.
- **Clicking the middle:** the day, the week (or month), notifications on a timeline, and the current song only if music is playing.
- **Control panel:** notification mode, power mode, Wi-Fi, Bluetooth, night light, volume, brightness.
- **Lock screen:** a giant clock rising from behind hills.
- **Our apps:** menu, Settings, Tasks (Simple / Advanced), Files, app installer, screenshots.
- **Look:** Figtree typeface, orange accent (#F4A76A), dark glass.

## 11. Installation, language, updates
- Boots from USB to try, and installs if wanted. A clear warning appears before a disk is erased.
- **Disk:** Btrfs with the subvolumes `@` (system, with its kernels) and `@home`. The start menu lives on the EFI partition, also on BIOS computers, because it has to count failed starts there.
- **Locked disk (a choice, off by default):** LUKS2 on the root partition with the person's password. The start menu cannot read it, so `yurt-kernel` keeps copies of the current and the previous kernel on the EFI partition, and swap is a file inside the lock. After such a start the desktop does not ask for the password again.
- **Going back:** before an update `@` is kept as `@old`. After it, three starts may fail to reach the desktop; then `@old` starts and becomes `@`.
- **English is the default language everywhere.** Other languages are language packs chosen during installation. Turkish comes first. At most two languages are active at once.
- Chrome is not distributed. A button downloads it from Google.
- Automatic updates are on by default: once a day, when the PC is idle. Major versions ask first. A broken update is rolled back.

## 12. Order of work
1. USB measurement image (done)
2. **Bar and pill** (done)
3. Menu, control panel, calendar, lock screen (written; joining a Wi-Fi network still to be tested on a real card)
4. Tasks, Settings, Files (done; tested on the 2011 laptop)
5. Suspending apps (done), modules and Game mode (written; full speed to be tested on a real PC), NVIDIA (written; needs a real card)
6. Installer, updates, rollback (written, tested on virtual PCs; also beside Windows)
7. App installer (a first list and Flathub; opening downloaded packages is missing)
8. Testing and first release
9. Later: controller module, TV mode, modules by others

## 13. Still unknown
- Idle memory at Full HD on real Intel graphics
- Idle memory the NVIDIA driver needs on an RTX 50 series card
- Behaviour on a real hard disk when memory demand is far beyond RAM
