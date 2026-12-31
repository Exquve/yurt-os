# Yurt OS

A light desktop operating system for old and new PCs, based on Debian 13. Nothing you are not using should be running, so memory and CPU stay free for the app or game you open.

> **Status: first test version.** It starts from a USB drive and can be installed, but the installer has only run on virtual computers so far. See [what is untested](docs/untested.md).

## Goals

- **At most 250 MB of RAM when idle**, one minute after boot, with the desktop visible and no app open.
- Smooth on a 2011 Core i5 with 4 GB of RAM and a hard disk; clean enough for gaming on a new PC.
- Our own desktop shell, written in Rust, using at most 25 MB.
- Optional features are modules. A module you have not installed uses no disk space and no memory.
- English by default. German, Spanish, French, Italian and Turkish are language packs, chosen during installation; corrections from native speakers are welcome.

The full plan is in [docs/design.md](docs/design.md).

## Desktop shell

`shell/` holds the bar and the pill in the middle of it: clock, notifications, volume, brightness, music, memory and battery warnings, open windows. From the bar open:

| Part | Open it with | What it does |
|---|---|---|
| Menu | the first button, or the Super key | finds and starts apps, shuts down |
| Control panel | the right side, or Super+A | Wi-Fi, volume, brightness, night light, silent notifications, battery, power |
| Day panel | the pill, or Super+N | calendar, the song that plays (cover, seek, shuffle, repeat, a heart that keeps it in a playlist), past notifications |
| Lock screen | the control panel, or Super+L | asks for your password through PAM |

It also contains the apps every desktop needs:

| App | Shortcut | What it does |
|---|---|---|
| Files | Super+E | folders as large or small pictures or as a list, copy, move, rename, search, trash, USB drives, ZIP and other archives |
| Viewer | open a file | photos and PDF: zoom, turn, slide show, print. No search, copying text or forms in PDF yet |
| Text | open a file | notes and program files, with undo and search; unsaved text survives a crash |
| Settings | Super+I | wallpaper, bar, motion, text size, screen, sound, internet, notifications, storage, language, time |
| Tasks | Ctrl+Shift+Esc | what each app uses, closes or stops it; programs in the terminal have their own rows, and a click on System shows its parts; Advanced adds graphs, disk and network |

Videos and music open in [mpv](https://mpv.io). When an app wants to show your screen to others, a window asks which screen, or refuses.

Memory use falls while the computer rests: every ten minutes, helpers that no open app needs end, and memory that was not touched for long is compressed.

An app whose windows are all minimised sleeps after a minute: it uses no CPU, and its memory is compressed. An app that plays sound, uses the network or the disk, works, or holds copied text stays awake. So do terminals. A sleeping app cannot show notifications; choose the apps that must stay awake in Settings > Apps.

What nobody has tried on real hardware yet is listed in [docs/untested.md](docs/untested.md).

### Installing

**Install Yurt OS** in the menu puts the system on a disk of the computer. Either Windows stays and gives up a part of its disk, and a menu at the start asks which one to open, or the whole disk is erased. It names the disk, says what is on it, and asks once more. It starts old BIOS and new UEFI computers, also with Secure Boot.

**Try it on a computer without important files for now.** It is tested on virtual computers only.

- The system and your files have separate places on one Btrfs partition, with light compression.
- The computer starts with the lock screen, and locks before it sleeps.
- Beside Windows: Windows has to be fully shut down (Shift + Shut down) and its disk not locked with BitLocker. The installer checks this before it changes anything.
- **Lock the disk too** is a switch beside the password. Everything but the kernels is then encrypted (LUKS2), and the same password is asked before the system starts. Nobody can read the files without it. If you forget it, they are lost.

### Updates

An installed system updates itself once a day, not on battery and not during games. Settings > Updates shows what waits and can switch this off. Before an update the system is kept. If the new one does not reach the desktop, the computer goes back to the old one by itself and does not try the same update again. Your files are not touched. Holding Shift or pressing Esc at the start shows a menu with the previous system.

Debian's packages come signed from Debian, Chrome's from Google. Our own programs are the packages of the [newest release](https://github.com/Exquve/yurt-os/releases) here; they are protected by HTTPS and the GitHub account, not signed yet. Nothing but `yurt-desktop` and `yurt-live` is accepted from there. If GitHub does not answer, Debian's security updates still arrive.

### Get apps

Well-known programs (Firefox, Chrome, LibreOffice, VLC, GIMP, Steam and others) as cards with their logos, by kind. A click opens the page of an app: pictures, a description, its maker, where it comes from and how much disk it needs. Most come from Debian, Chrome from Google. The search also finds the apps of [Flathub](https://flathub.org), such as Discord and Spotify; the page says whether Flathub has checked the maker. Logos, pictures and descriptions are fetched from Flathub when the window is open and kept for a month; without internet the list still works. Flatpak itself is only installed with the first of them, and they update once a day. Any other Debian program can be added in the terminal with `sudo apt install`. A program is a short file in `measure/overlay/usr/share/yurt/apps`.

### Removing an app with everything it left

Settings > Storage shows what fills the disk, every app that was added in any way, and what removed apps left behind.
Removing an app takes its packages, settings, sign-ins, saved data and temporary files, each with a tick. Files you saved in your own folders stay.

While you use an app, the shell notes which new hidden folders in your home folder it makes (in `~/.local/state/yurt/traces`), so folders with names that tell nothing are found too.
A folder that only might belong to an app is not ticked. Folders made before Yurt OS kept notes are found by their names or listed as unknown.
In a terminal: `yurt-shell remove APP`.

### Modules

Settings > Modules adds and removes optional parts. A module that is not added is not on the disk.

| Module | What it does | Disk |
|---|---|---|
| Bluetooth | headphones, controllers, mice and keyboards; adds a page to Settings | 7 MB |
| Controllers | inside Game mode: battery and a button test for PS4, PS5 and Xbox controllers, and full support in Steam. A controller on a cable also works without it | 1 MB |
| Phone | an Android phone inside the My phone window: see it, use it with mouse and keyboard, copy and paste, over a cable or Wi-Fi; phones are remembered (the part on the phone is [scrcpy](https://github.com/Genymobile/scrcpy)'s) | 12 MB |
| iPhone | inside Phone: shows the screen of an iPhone or iPad over Wi-Fi, to look at only ([UxPlay](https://github.com/FDH2/UxPlay)) | 175 MB |
| Game mode | while a game fills the only screen, other apps sleep, notifications wait and the processor runs at full speed | 36 MB |
| NVIDIA graphics | NVIDIA's own driver from their Debian source, for GTX 16, RTX and newer cards; only offered with such a card, needs Secure Boot off | 1500 MB |
| Printer | finds printers on USB and in the network, prints from every app; adds a page to Settings. The print service only runs while printing | 185 MB |
| Screenshots | Print: the whole screen; Shift+Print: a part of it | 1 MB |

A module is a short file in `measure/overlay/usr/share/yurt/modules` that names Debian packages. Removing it takes away what it brought, except packages that something else needs by then.

Files never writes over an existing file: a name that is taken gets a number. Deleting moves to the trash; only the trash can delete for good, and it asks twice.

**The menu** searches apps, pages of Settings, your files and the web, and does sums such as `3x(4.5+2)`. `=` is not needed. Files are looked up only while you search; there is no index and nothing runs in the background.
**The clock** opens the calendar, the player, a timer, Focus (25 minutes without notifications), notifications and a to-do list. `call the bank 17:30` or `tomorrow 9:15 dentist` reminds you at that time while you are signed in.
**The wheel** over an open app in the bar changes the volume of that app only.

A closed panel or app uses no memory. Volume and brightness keys and the shortcuts above run `yurt-shell` commands; `yurt-shell help` lists them. The shell draws by itself without a UI toolkit, and does nothing while nothing changes. In our tests it used under 6 MB of RAM.

Building needs `libxkbcommon-dev` and `pkg-config`.

```bash
cd shell && cargo test && cargo run --release   # inside a wlroots based desktop such as labwc
```

Settings are in `~/.config/yurt/shell.conf`, one `key = value` per line:

| Key | Values |
|---|---|
| `style` | `joined` (default), `separate`, `single` |
| `motion` | `full` (default, with a light swing), `calm` (without it), `reduced` |
| `speed` | speed of motion: `slow`, `normal` (default), `fast` |
| `language` | `en` (default), `de`, `es`, `fr`, `it`, `tr` |
| `size` | `small`, `normal` (default), `large` |
| `wallpaper` | path of a PNG or JPEG picture, or a colour such as `#1f3f4a` |
| `notifications` | `on` (default), `silent` |
| `night` | `off` (default), `on` |
| `tasks` | `simple` (default), `advanced` |
| `sleep` | `on` (default), `off`: minimised apps sleep |
| `awake` | apps that never sleep, such as `google-chrome` |
| `game` | `on` (default), `off`: Game mode starts by itself |
| `pins` | apps always shown, such as `google-chrome,foot` |
| `indicators` | what the right side shows: `volume,wifi,battery` |

## Try it

It starts from a USB drive and leaves the computer's own disks alone until you choose **Install Yurt OS**.

**You need** a USB drive of 4 GB or more. Everything on it will be erased.

1. Download `yurt-os.img.xz` from the [newest release](https://github.com/Exquve/yurt-os/releases/latest), or build it (see below).
2. Write it to the USB drive with [balenaEtcher](https://etcher.balena.io). Check the size of the drive you select.
3. Boot the PC from the USB drive, usually with F12, F11, F9 or Esc at startup.

If the screen stays black, choose the second entry in the boot menu. Changes on the USB drive stay on it. If Windows offers to format its partitions, cancel.

**Measuring.** One minute after the start the idle memory is noted once in `report-1.txt`, `report-2.txt` and so on, on the `YURT-REPORT` partition of the USB drive; nothing is sent anywhere. **Measurement** in the menu measures again and tests Wi-Fi, sound and video. Chrome's messages are saved next to the reports as `chrome.txt`; the file can contain addresses of pages you opened, so read it before sharing.

### Building

On Debian 13 or Ubuntu 24.04, as root. The shell needs a current Rust compiler from [rustup.rs](https://rustup.rs).

```bash
apt install debootstrap gdisk dosfstools mtools python3 libxkbcommon-dev pkg-config
cd measure
./build.sh ../out/yurt-os.img
```

`DEV=1 ./build.sh ...` adds a menu entry that lets the owner connect a test PC to their own Claude Code account through Remote Control. It gives the approved session full control of the test system, so normal images do not include it.

### Tests

```bash
shell/tests.sh                                        # the desktop shell in a hidden labwc
measure/tests/measure.sh                              # measurement program, fake /proc
measure/tests/menu.sh                                 # desktop start and menu
sudo measure/tests/boot.sh out/yurt-os.img bios       # boots in QEMU; also: uefi
sudo measure/tests/sleep.sh out/yurt-os.img           # minimised apps sleep, busy ones do not
sudo measure/tests/tidy.sh out/yurt-os.img            # memory goes back while the computer rests
sudo measure/tests/modules.sh BUILD/root              # adds and removes every module in a copy of the system
sudo measure/tests/install.sh out/yurt-os.img         # installs to an empty disk, starts it with BIOS and UEFI, goes back after a broken update; LOCK=1 with a locked disk
sudo measure/tests/beside.sh out/yurt-os.img          # installs beside a pretend Windows and starts both, with BIOS and UEFI; also LOCK=1
sudo measure/tests/packages.sh BUILD/root PROGRAM     # our own packages: updates, and nothing else from our source
sudo measure/tests/game.sh out/yurt-os.img            # modules without a password, Game mode
sudo measure/tests/wifi.sh out/yurt-os.img            # joins a virtual access point
```

The tests that boot the image need `qemu-system-x86` and `ovmf`.

### Security

The USB system logs in by itself and allows `sudo` without a password. Use it for trying and installing, not as a daily system. An installed system asks for your password.

## License

[GPL-3.0](LICENSE). Works based on Yurt OS must also keep the notice "Based on Yurt OS"; see [NOTICE](NOTICE).
