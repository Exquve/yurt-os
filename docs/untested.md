# Written, but not tested on real hardware

These parts work in our tests on virtual computers or with pretend devices. Nobody has tried them with the real thing yet.
If you do, please open an issue and tell what happened, whether it worked or not.

| Part | Tested so far | Missing |
|---|---|---|
| Installing on a whole disk | Virtual PCs, old BIOS and UEFI with Secure Boot | A real internal disk |
| Locked disk | Virtual PCs: a wrong and a right password, going back after a broken update | A real disk, other keyboards; the password question comes before Bluetooth and some wireless keyboards |
| Installing beside Windows | Virtual PCs with a pretend Windows; its files are compared before and after | A real Windows 10 or 11. **Back up first** |
| Going back after a bad update | Virtual PCs, with an update that breaks the start | A real one |
| NVIDIA module | The driver is built and installed in a copy of the system | Any NVIDIA card |
| Bluetooth module | A pretend Bluetooth service: pairing, codes, refusing strangers | Real adapters, headphones, controllers, keyboards |
| Controllers: PS4, PS5, Xbox | Reading of recorded device lists and button events. The drivers are Linux' own | Every real controller, by cable and Bluetooth |
| Controllers: PS3, 8BitDo, Switch, steering wheels | Nothing | Everything; the ones Linux knows should work by cable |
| Printer module | A test page through a Brother driver to a pretend network printer | Every real printer |
| Phone module: Android | One real phone with scrcpy's own window; the new window only with a pretend phone that sends a picture | The new window with real phones, by cable and over Wi-Fi, its sound, Android 11 and older |
| Phone module: iPhone | Adding, removing | Every real iPhone and iPad |
| Flathub apps | Adding and removing one app in a container | Large apps, their updates |
| Showing the screen to others | The question window | A real video call |
| German, Spanish, French and Italian | Every text is there and fits | Reading by native speakers |
| Storage: removing an app with its traces | A made-up app and five real ones, all files compared before and after | Chrome, Steam and large games with real sign-ins and saves; packages from elsewhere |
| Giving memory back over hours | One round in a virtual computer | Several hours on a real computer |
| Lock before sleep | Nothing | Everything |
| Game mode | One light game on an old Intel laptop | Heavy games, Steam |
| Screens above Full HD, several screens | Virtual screens | Real ones |

Works on a real computer (Sony Vaio of 2011, Intel HD 3000, 4 GB RAM), started from USB: the desktop, Wi-Fi, sound,
Chrome with video, Files, Settings, Tasks, sleeping apps, screenshots, adding and removing modules.
