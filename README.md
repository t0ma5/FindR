# FindR

FindR finds files and folders by name on Windows. Press a keyboard shortcut, type, and the matching files show up while you type. Simple, light, open source and Rust(y). FindR is my personal shot at building the best alternative to Everything by [voidtools](https://www.voidtools.com/).

![FindR's dark window: the word "lisbon" is typed, and 12 photos, videos, documents and folders with that word are listed](docs/pictures/names.png)

## What it does

- **Fast.** New results appear with every key press, in less than 10 milliseconds for most searches over 1.2 million names.
- **Small.** One program file of 1.6 MB. It uses about 90 MB of memory for 1.2 million names, and less when you leave out folders.
- **Forgiving.** `cafe` finds `Cafés`, and `cute cat` finds `cute-cat.jpg` and `cat_cute.png`.
- **Always up to date.** New, renamed and deleted files show up at once.
- **Shows what fills your drive.** Folders have a size, too: type `folder:` and click on "Size".
- **Remembers.** Files you opened before come first.
- **Looks inside files** when you ask for it: text in documents, names in archives, artists of songs, cameras of photos.
- **Helps to tidy up.** It finds files that are there more than once, and empty files and folders. \*
- **Forgives typos.** Nothing is called `recipt`? FindR asks if you meant `receipt`. \*
- **Private.** Nothing is sent over the internet.

\* New, and not in version 0.1.0 yet. It comes with the next release, like the text around what was found in a document. Who can't wait can [build it](#building).

![FindR searches inside documents: the words "rye sourdough" are found in Word, text, PDF and e-book files, and each file shows the sentence they are in](docs/pictures/inside.png)

## Compared with Everything

Both with their default settings, on the same laptop and the same two drives, with 1.23 million files and folders. The better number is bold.

| | FindR 0.1.0 | Everything 1.5.0.1416b |
|---|---|---|
| Memory, window hidden | **87 MB** | 129 MB |
| Index saved on the disk | **none** | 44 MB |
| Program file | **1.6 MB** | 5.0 MB |
| First start, until all names are there | **1.3 s** | 2.2 to 2.8 s |
| Every later start | 1.3 s \* | **0.3 s** \* |

\* **Why does Everything start faster?** It keeps an index file on the disk: a list of all your file names, 44 MB in this test. At the next start it loads that file and only looks up what has changed since.

FindR keeps no such file, on purpose. It reads the names from the drives each time it starts, which takes about one second longer. You rarely notice, because FindR starts together with Windows and then waits in the background. In return, [no list of your files stays on the disk](#privacy).

Time for a search. Both find the same, give or take one file that changed meanwhile:

| Search | Results | FindR, by name | Everything, by name | FindR, by date | Everything, by date |
|---|---|---|---|---|---|
| `report` | 1,586 | **1.5 ms** | 5.7 ms | **1.4 ms** | 14 ms |
| `re` | 210,879 | **1.9 ms** | 5.7 ms | **2.1 ms** | 15 ms |
| `a` | 825,166 | 4.2 ms | **4.0 ms** | **4.3 ms** | 12 ms |
| `zzzqqqxxx` | 0 | **1.0 ms** | 4.5 ms | **1.1 ms** | 11 ms |
| `*.pdf` | 723 | **1.2 ms** | 1.6 ms | **1.1 ms** | 3.7 ms |
| `ext:jpg;png` | 53,920 | **1.3 ms** | 1.6 ms | **1.3 ms** | 4.1 ms |
| `*e*` | 930,550 | 4.4 ms | **3.5 ms** | **5.4 ms** | 11 ms |

FindR sorts by date at first, Everything by name. With several words the two differ: in FindR all but one may be in the names of folders, in Everything all must be in the name itself, unless you ask for more with `path:`.

In daily use both are quick enough that you won't feel a difference in speed. Everything also has much that FindR leaves out on purpose, such as tabs, bookmarks and a server for other devices.

<details>
<summary>How this was measured</summary>

On 2 January 2027, on a laptop with a Snapdragon X and Windows 11, with the ARM64 versions of both programs. Each search ran 30 times, and the table shows the middle value. FindR was timed inside the program. Everything was timed from outside, which adds about 0.02 ms for the way there and back, and the time to hand over the first 100 results. Memory is the private memory of the app. The service of each program takes about 3 MB more. `check read` in this repository repeats the FindR part.

</details>

## Install

FindR is made for Windows 11, on ARM64 and x64. Windows 10 is not tested.

1. Get the program from the [latest release](https://github.com/t0ma5/FindR/releases/latest): `findr-x64.exe` for most PCs, `findr-arm64.exe` for PCs with a Snapdragon or another ARM processor.
2. Start it and choose "Install".

Windows asks for admin rights once, [for a small service](#why-it-needs-a-service). FindR then starts with Windows and waits for Ctrl+Space. The program is not signed, so Windows may warn before it starts.

To update, start the newer file: it offers to take the place of the old one. To remove FindR, use the list of installed apps in the Windows settings. Your FindR settings stay.

## Use

1. Press Ctrl+Space and type a part of the name.
2. Move with the arrow keys and press Enter to open the file. The window closes by itself.
3. Narrow it down with the menus **Type**, **Date**, **Size** and **Match**. They write [search words](#search-words) into the field, so you can see and change them.
4. Right-click a file for more: open it with another program, rename it, delete it, see its properties. Or drag it into an e-mail, a folder or another program. Dragging copies, it never moves.

### Keys

| Key | Does |
|---|---|
| Ctrl+Space | Show the window |
| Down, Up, Page up, Page down | Move in the list without leaving the search field |
| Ctrl+1, Ctrl+2 | Switch "Inside documents" and "Inside archives" |
| Ctrl+3 to Ctrl+6 | Open the menus Type, Date, Size and Match |
| Tab | Go to the next field or the list. In the list, Shift and Ctrl select several |
| Enter | Open. When nothing was found: search for the word that FindR suggests |
| Ctrl+Enter | Show in folder |
| Alt+Enter | Properties |
| Ctrl+Shift+C | Copy the full path |
| Ctrl+C in the list | Copy the files |
| F2 | Rename. Enter keeps the new name, Esc the old one |
| Ctrl+Z in the list | Undo the renaming, as long as "Undo" is shown (5 seconds) |
| Delete in the list | Move to the recycle bin. For several items FindR asks first |
| Ctrl+S | Save the results |
| Esc | Hide the window. On the Settings page: go back |

## Search words

Nobody has to remember these. The menus Type, Date, Size and Match, below the search field, write the common ones for you.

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
| `size:>100mb` `size:1mb..5mb` | Files by size |
| `empty:` | Files of 0 bytes, and folders with nothing in them. `folder: empty:` finds only the folders |
| `copies:` | Files that are there more than once, see [below](#copies) |
| `dm:today` `dm:week` `dm:2026-03` `dm:>2026-01-15` | By date modified. Also `yesterday`, `month` and `year`, for the last 30 and 365 days |
| `cute near:3 cat` | Both words, at most 3 words apart |
| `type:picture` | Also `document`, `music`, `video`, `archive` and `program`. In version 0.1.0 it is `kind:picture` |
| `case:Anna` | Capital letters count. `case:` alone counts for all words |
| `accents:café` | Accents count. `accents:` alone counts for all words |

`size:` is for files only. The size of a folder is that of all files FindR knows in it, without what is left out.

With several words, one must be in the name itself, and the others may be in the names of the folders above: `lisbon menu` finds `menu.pdf` in the folder `Lisbon trip`. For everything in a folder, end its name with a backslash: `lisbon trip` finds the folder itself, `trip\` finds what is in it. Capital letters and accents make no difference: `cafe` finds `Cafés`.

`empty:` rather leaves something out than calls it empty by mistake: links to other folders, folders that can't be read, folders with something in them that you left out in the settings, and everything in file lists.

**Typos.** When nothing is found because a word is in no name, FindR looks for similar words in the names on your drives. Click on one, or press Enter for the first. Only words with at least 4 letters are looked at, and only such are offered that do find something.

### Copies

`copies:` shows files with the same content next to each other, as "1 of 3", "2 of 3" and so on, whatever they are called. It looks among the files that the other words find: `copies: type:picture` for pictures, `copies: photos\` for everything in the folder `Photos`. It is also in the menu **Type**, as "Files with copies".

Files of the same size are compared, first how they begin and then all of it, with a fingerprint (SHA-256) of their content. So files have to be read, which takes a while and can be cancelled. 90,000 pictures took 14 seconds on the laptop from the tests above. The largest files are read first. Click on "Size" to see them at the top.

Several names of one file (hard links) are not copies, because deleting one of them frees no space. Some network drives don't tell which file is which. Files on two of those are not shown as copies of each other, because they could be one and the same file. Empty files don't count, and files that can't be opened are counted in the last line. `copies:` can't be combined with "Inside documents", "Inside archives" or words like `artist:`.

Take care when you delete: FindR shows all the copies, also the one you want to keep.

## Looking inside files

![FindR searches inside archives: files with "invoice" in their name are found in a ZIP, 7z, RAR, TAR, TAR.GZ, CAB and ISO file](docs/pictures/archives.png)

Two buttons below the search field. Both are off each time the window opens. Files are opened at that moment, so this takes longer than searching for names. Results come in one by one, and you can cancel.

- **Inside documents** shows a second field, "Text inside". The first field still says which files to look at, for example `ext:pdf invoice`. In "Text inside" you can use words, `"quotes"`, `|`, `!`, `near:`, `case:` and `accents:`. Below each file stands the text around what was found, at the place where most of your words are close together.
- **Inside archives** also finds names of files in archives. With both on, documents in archives are read, too.

| | Kinds |
|---|---|
| Documents | PDF, EPUB, Word, Excel and PowerPoint (also the old `.doc`, `.xls`, `.ppt`), OpenOffice and LibreOffice, RTF, web pages, plain text and source code |
| Archives | ZIP, RAR, 7z, TAR (also packed with gz, bz2, xz or zst), CAB, ISO and comic books (CBZ, CBR, CB7, CBT) |

7z, TAR, CAB and ISO, and texts in RAR files, are read with a library that is part of Windows 11. It can't read every file: discs with only the newer UDF format, for example, are not read. On Windows 10 these kinds are not read, but ZIP files and the names in RAR files are.

What files say about themselves can be searched without a button:

| Type | For |
|---|---|
| `artist:` `album:` `genre:` `year:` | Music |
| `title:` | Music, videos and documents |
| `length:>5min` `length:3:30` | Music and videos |
| `camera:` `taken:2026-03` | Photos |
| `author:"anna smith"` | Documents and photos |

Not read: archives inside archives, scanned pages without text, files with a password, and cloud files that are not on this PC. FindR says how many files it could not read. A separate process with few rights opens the files. It ends when the window closes, and nothing of what it reads is saved.

## Settings

Open the menu (the three dots) and choose "Settings". The lists there are empty until you add something.

- **Shortcut.** The keys that open FindR. If another program already uses them, FindR says so.
- **Close after opening a file.** On at first. Only the window closes, FindR stays ready.
- **Show opened files first.** On at first. Up to 3 files you opened with FindR before come first when they fit the search, marked "Opened". Click on a column for the plain order.
- **Forget opened files.** Clears that list. FindR remembers the last 100.
- **Start with Windows.** Without a window, so that the shortcut works at once.
- **Left out.** Folders that are not found, with everything in them. This saves memory, too. Type a name to leave out all folders with it, for example `node_modules`, wherever they are.
- **More places.** Folders or whole drives on USB, network and encrypted drives. FindR reads them once and then watches them for changes. When a drive goes away, its names are dropped, and when it comes back, it is read again. Some drives don't tell when files change: for those, "Read them again every night" reads all added folders again at 3:00. This switch shows up once a folder is added.
- **File lists.** FindR's own `.findr` lists, and `.efu` lists from Everything, for drives that are not connected. What they hold is marked "Offline" and can't be renamed or deleted. FindR reads a list again when its file changes.
- **Export and import settings.** A copy as a text file, to keep or for another PC. Importing takes the place of all settings, and can be undone right after. The copy holds the paths of the folders and lists you added, but not the files you opened.
- **Language.** There is no setting for it. FindR speaks Spanish when Windows does, and English otherwise. The search words, like `type:picture`, are the same in both.
- **Open settings file.** All of this is in one small text file, which can also be changed by hand. Changes made there count when this page is opened again.
- **About.** The version, and links to the latest release and the source code.

What you remove from a list can be brought back with Undo for 5 seconds.

<details>
<summary>The settings file</summary>

| Line | Does |
|---|---|
| `shortcut = Ctrl+Space` | The keys that open FindR |
| `close = no` | Keeps the window open after a file was opened |
| `remember = no` | Doesn't remember opened files and doesn't show them first |
| `exclude = C:\Windows` | Leaves out a folder. One line for each folder |
| `exclude = node_modules` | Leaves out all folders with this name |
| `folder = E:\Photos` | Adds a folder or drive. One line for each |
| `list = C:\Lists\old disk.findr` | Adds a file list. One line for each |
| `daily = yes` | Reads the added folders again every night at 3:00 |

</details>

FindR can hold 15 places: built-in drives, added folders and file lists together. A file list counts once for each drive in it.

## Saving results

Ctrl+S, or "Save results" in the menu, writes all results to a file, in the order shown. With several rows selected, it writes only those.

| Kind | Holds |
|---|---|
| TXT | Full paths, one in each line |
| CSV | Name, path, size and date, for Excel |
| HTML | The same as a web page |
| FINDR | A file list that FindR can add again, for example of a drive before you unplug it |

If some of the names come from a folder you added, FindR warns first: on an encrypted drive those names are protected, in the saved file they are not.

## Privacy

- FindR sends nothing over the internet, also no statistics. It uses the network only to read network folders you add.
- It doesn't look for updates by itself. "Check for updates" in the settings opens the release page in your browser.
- **No list of your files on the disk.** FindR keeps the names in memory and reads them again at each start. This matters most for encrypted, USB and network drives that you add: a saved index would leave their file names readable on your PC after the drive is locked or unplugged. FindR drops those names when the drive goes away. Windows can still move parts of any program's memory to its own page file.
- Names are written to the disk only when you save results, and for the files you open, see below.
- The app writes two small files by itself, in `%APPDATA%\FindR`. `settings.txt` is a text file and names the folders and file lists you choose in the settings. `opened.dat` holds the paths of the last 100 files you opened with FindR, but not what you typed. Windows encrypts it, so that only your Windows account can read it. You can clear it or turn it off in the settings.

## Why it needs a service

FindR reads the list of files straight from the NTFS file table. That is fast, but Windows allows it only with admin rights.

The window itself must not run as admin, because then every file you open from it would run as admin too. So a small Windows service reads the file table and sends names, sizes and dates to the window. The window runs as a normal program. Installing the service needs admin rights once: FindR offers it when it starts.

To follow what changes, the service uses the change journal that NTFS keeps. Nearly every drive has one. If a drive has none, FindR turns it on (32 MB on that drive at most).

The service reads only built-in NTFS drives. Other places can be added in the settings. The window reads those itself, with your own rights, so they need no service.

## Status

Young. Not done yet: the full right-click menu of Windows, a portable version, and testing with a screen reader.

Done, but not in version 0.1.0 yet: `copies:`, `empty:`, the help with typos, and the text around what was found in documents.

The plan and all measurements are in [PLAN.md](PLAN.md).

## Building

You need Rust. There are no dependencies to download.

```
cargo build --release
```

The program is then `target\release\findr.exe`.

## Licence

Copyright (C) 2027 t0ma5. FindR is free software under the [GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0-only): you may use, change and share it. What you publish of it has to stay under the same licence, with its source code. It comes without any warranty.

The font Montserrat in it keeps its own licence, the [SIL Open Font License](assets/OFL.txt).
