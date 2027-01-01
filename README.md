# FindR

FindR finds files and folders by name on Windows. Press a shortcut, type, and the matching files show up while you type.

It is made for Windows on ARM64 first. There is also an x64 build. It has one dark window and few settings, and it tries to use little memory.

## Status

Early, not released.

What works now is the app window, which opens with the global shortcut Ctrl+Space. You can change the shortcut in the app's menu, under "Change shortcut". If another program already uses the keys, FindR says so.

The plan and the measurements so far are in [PLAN.md](PLAN.md).

## Why it needs a service

FindR reads the list of files straight from the NTFS file table. That is fast, but Windows allows it only with admin rights.

The window itself must not run as admin, because then every file you open from it would run as admin too. So a small Windows service reads the file table and sends names, sizes and dates to the window. The window runs as a normal program. Installing the service needs admin rights once: FindR offers it when it starts. `findr.exe uninstall`, run as admin, takes it away again.

Folders can be left out with lines like `exclude = C:\Windows` in the settings file. The menu opens it.

Only NTFS drives are supported for now.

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
| Esc | Hide the window |

## Privacy

- FindR has no network access at all. It has no update check and sends no statistics.
- The list of your files is kept in memory only. Nothing about your files is written to disk.
- The app writes one file: its settings, a small text file at `%APPDATA%\FindR\settings.txt`.

## Building

You need Rust. There are no dependencies to download.

```
cargo build --release
```

The program is then `target\release\findr.exe`.

## Fonts

FindR uses the Montserrat font, under the SIL Open Font License. The licence text is in [assets/OFL.txt](assets/OFL.txt).
