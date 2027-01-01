# FindR

FindR finds files and folders by name on Windows. Press a keyboard shortcut, type, and the matching files show up while you type. Simple, light and Rust(y). The project was born as an alternative to [Everything by voidtools](https://www.voidtools.com/).

It is made for Windows on ARM64 first. There is also an x64 build. It has one dark window and few settings, and it tries to use little memory.

## Status

Early, not released.

What works now is the app window, which opens with the global shortcut Ctrl+Space, and the Settings page, where you can change the shortcut. If another program already uses the keys, FindR says so. You can open, copy, rename and delete what was found, and save the results to a file.

Not done yet: the full right-click menu of Windows, and testing with a screen reader.

The plan and the measurements so far are in [PLAN.md](PLAN.md).

## Why it needs a service

FindR reads the list of files straight from the NTFS file table. That is fast, but Windows allows it only with admin rights.

The window itself must not run as admin, because then every file you open from it would run as admin too. So a small Windows service reads the file table and sends names, sizes and dates to the window. The window runs as a normal program. Installing the service needs admin rights once: FindR offers it when it starts. `findr.exe uninstall`, run as admin, takes it away again.

The service reads only built-in NTFS drives. Other places can be added in the settings. The window reads those itself, with your own rights, so they need no service.

## Settings

Open the menu (the three dots) and choose "Settings". The lists there are empty until you add something.

- **Shortcut.** The keys that open FindR.
- **Left out.** Folders that are not found, with everything in them. This saves memory, too.
- **More places.** Folders or whole drives on USB, network and encrypted drives. FindR reads them once and then watches them for changes. When a drive goes away, its names are dropped, and when it comes back, it is read again. Some drives don't tell when files change: for those, "Read them again every night" reads all added folders again at 3:00. This switch shows up once a folder is added.
- **File lists.** `.efu` files from Everything or FindR, for drives that are not connected. What they hold is marked "Offline" and can't be renamed or deleted. FindR reads a list again when its file changes.
- **Open settings file.** All of this is in one small text file, which can also be changed by hand. Changes made there count when this page is opened again.
- **About.** The version, and links to the latest release and the source code.

What you remove from a list can be brought back with Undo for 5 seconds.

The lines in the settings file:

| Line | Does |
|---|---|
| `shortcut = Ctrl+Space` | The keys that open FindR |
| `exclude = C:\Windows` | Leaves out a folder. One line for each folder |
| `folder = E:\Photos` | Adds a folder or drive. One line for each |
| `list = C:\Lists\old disk.efu` | Adds a file list. One line for each |
| `daily = yes` | Reads the added folders again every night at 3:00 |

FindR can hold 16 places: built-in drives, added folders and file lists together. A file list counts once for each drive in it.

## Search words

| Type | Finds |
|---|---|
| `holiday photo` | Names with both words, in any order |
| `"holiday photo"` | The words in this order, also `holiday-photo` and `holiday_photo` |
| `jpg\|png` | Either word |
| `!draft` | Names without this word |
| `*.pdf` `img_??` | `*` is any text, `?` is one letter. The pattern must fit the whole name |
| `ext:jpg;png` | Files with one of these extensions |
| `file:` | Only files, for example `file: report` |
| `folder:` | Only folders, for example `folder: report` |
| `photos\img` | Names that start with `img`, in a folder whose name ends with `photos`, and everything inside them |

A plain word also matches the folders above a file. Capital letters and accents make no difference: `cafe` finds `Cafés`.

## Keys

| Key | Does |
|---|---|
| Ctrl+Space | Show the window |
| Down, Up, Page up, Page down | Move in the list without leaving the search field |
| Tab | Go to the list and back. In the list, Shift and Ctrl select several |
| Enter | Open |
| Ctrl+Enter | Show in folder |
| Ctrl+Shift+C | Copy the full path |
| Ctrl+C in the list | Copy the files |
| F2 | Rename. Enter keeps the new name, Esc the old one |
| Ctrl+Z in the list | Undo the renaming, as long as "Undo" is shown (5 seconds) |
| Delete in the list | Move to the recycle bin. For several items FindR asks first |
| Ctrl+S | Save the results |
| Esc | Hide the window. On the Settings page: go back |

## Saving results

Ctrl+S, or "Save results" in the menu, writes all results to a file, in the order shown. With several rows selected, it writes only those.

| Kind | Holds |
|---|---|
| TXT | Full paths, one in each line |
| CSV | Name, path, size and date, for Excel |
| HTML | The same as a web page |
| EFU | A file list, for Everything or FindR |

If some of the names come from a folder you added, FindR warns first: on an encrypted drive those names are protected, in the saved file they are not.

## Privacy

- FindR sends nothing over the internet, also no statistics. It uses the network only to read network folders you add.
- It doesn't look for updates by itself. "Check for updates" in the settings opens the release page in your browser.
- The list of your files is kept in memory only. It is written to disk only when you save results.
- The app writes one file by itself: its settings, a small text file at `%APPDATA%\FindR\settings.txt`. The folders and file lists you choose in the settings are named in it.

## Building

You need Rust. There are no dependencies to download.

```
cargo build --release
```

The program is then `target\release\findr.exe`.

## Fonts

FindR uses the Montserrat font, under the SIL Open Font License. The licence text is in [assets/OFL.txt](assets/OFL.txt).
