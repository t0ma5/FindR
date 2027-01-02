# FindR: plan

Press a shortcut, type, see matching files and folders at once. Dark, light on memory, Windows ARM64 first.
The program file is `findr.exe`.

Status (2027-01-02): milestones 0 and 1 are done. Milestones 2 to 5 are built and have to prove themselves in daily use.
0.1.0 is released. Milestone 8 is built and comes with the next release. The portable version is put off.
One part of milestone 3 is still open: testing with a screen reader.

## Why build it

Everything 1.5 already runs natively on ARM64, has a dark theme and searches in real time. FindR will not feel faster.
It is worth building only for:

- less memory: Everything used about 116 MB private on the test laptop (113 app + 3 service)
- one window with few settings, in our own look
- our own code

Milestone 0 tested the memory claim before any window was built, see "Results of milestone 0".

## Targets

Measured on a Snapdragon X laptop, 16 GB, with the same drives and exclusions as Everything.

| What | Target |
|---|---|
| Shortcut to window ready for typing | under 50 ms |
| Key press to new results | under 16 ms, also with path matching |
| Private memory, app + service, window hidden | at most 60% of Everything |
| Full read of two drives | under 3 s |
| CPU when idle | 0% |
| Program size | under 3 MB, without fonts |

These are goals, not measurements.

## Results of milestone 0

Measured on a Snapdragon X laptop, 16 GB: two drives with an exclude list, 881,955 items, one run on
2027-01-01.

| What | Target | Measured |
|---|---|---|
| Full read of both drives | under 3 s | 2.4 s |
| Private memory | at most 60% of Everything (70 MB) | 48 MB, 41%, **without window and service** |
| Key press to results, 24 searches, 50 times each | under 16 ms | median 0.4 to 7 ms; `a b c d e` 15 ms, at worst 17 ms |
| Program size | under 3 MB | 0.4 MB |

- So window and service may use about 21 MB together. That is the next number to watch.
- Everything's 116 MB include its window and about 8,800 more items, from a file list and a mapped drive.
- Checked against a full walk of both drives: no file missing. Counts are within 20 of Everything's.
- In 700,000 files, 15 had an older date. The 11 looked at are logs and data files that programs keep open. Windows writes
  their date to the file table late. The change journal should correct most of them in milestone 1.
- Not tested: a very fragmented file table, drives with other cluster sizes.

## Results of milestones 1 and 2

Same laptop, same drives and exclude list. The service reads both drives at the same time.

| What | Target | Measured |
|---|---|---|
| Shortcut to window ready for typing | under 50 ms | 21 to 30 ms, the very first time 88 ms |
| Key press to new results | under 16 ms | 2 to 9 ms for 14 of 16 searches over 1.2 million names; `*e*` 15 ms, `a b c d e` 25 ms |
| Private memory, window hidden | at most 70 MB | 56 MB app, 1.3 MB service |
| Full read of both drives | under 3 s | 1.6 s, including building the index |
| Processor time, window hidden | 0% | 0.2% of one core, app and service together over 20 s |
| Program size | under 3 MB, without fonts | 0.9 MB, with fonts |

- Without an exclude list there are 1.2 million names, and the app takes about 90 MB.
- About 10,000 files made, renamed, moved, given more names and deleted: the index that followed along was the same as one
  read fresh afterwards, and the same as the folder on the disk.
- Two faults this test found: the list of names of a file with very many names can be old on the disk, so Windows is asked
  for it instead. And the date of a folder changes without an entry in the journal, so folders are looked at when a
  name in them comes or goes.
- Not tested: a start right after Windows boots, a journal that has wrapped, copying to the clipboard, several screens with
  different scaling, screen readers.

## Results of milestone 4

| What | Measured |
|---|---|
| Names in all 1,287 archives on both drives | 4 s, the first time |
| One phrase in a folder with all file types | 46 files found, under 2 s |
| FindR's own memory while it reads | 54 to 58 MB, as before |
| The reader's memory | 2 to 360 MB, back to nothing when the window is hidden |
| Program size | 1.5 MB |
| Cost of 7z, TAR, CAB and ISO | about 8 kB, because Windows brings the library |

- Every kind in the README was found by a phrase, by the real reader with its few rights. 21 real RAR files of versions 4 and
  5 gave the same names as 7-Zip.
- 89 files were damaged in 2,000 ways each. None made the reader crash or hang.
- 15 of the 1,287 archives could not be read: test files that are broken on purpose, boot discs without a file list, and one
  CAB of an installer that the library of Windows refuses but 7-Zip reads.
- Not tested: Windows 10, real cloud files, RAR files in several parts.

## Main decisions

| Topic | Choice | Reason |
|---|---|---|
| Language | Rust | Assembly everywhere gains nothing and doubles the work for x64. The one hot loop (text scan) uses NEON from Rust, with a plain version for other CPUs |
| Dependencies | None. Windows calls are declared by hand | Small program, nothing to download, all code can be read here |
| Window | Win32 with GDI | Direct2D loads the graphics driver into the process, which would eat much of the 21 MB left for window and service. A web view alone would use more memory than the whole index |
| Result list | The native Windows list control in virtual mode, drawn by us | It asks only for the rows on screen, and gives keyboard and screen reader basics |
| Search field | The native Windows edit control | Input methods, clipboard, undo and screen readers work without our code |
| First index | Read the NTFS file table ($MFT) in a stream | Gives name, size and date in one pass. The documented USN listing has no size or date |
| Updates | NTFS change journal | No rescans, no polling |
| Admin rights | Small service, normal app | If the app ran as admin, every file opened from it would too |
| Index on disk | None in version 1 | Rebuilt at start. Nothing goes stale, no file names left on disk. Add a cache only if the full read misses 3 s |

`ntfs-reader` (MIT/Apache-2.0) loads the whole file table into memory, so it is for checking our results, not for shipping.
FSearch is GPL-2.0: learn from its behaviour, copy no code. EverythingX is MIT, but Go for macOS and Linux, so its
indexing doesn't carry over.

## Parts

```
as service (LocalSystem)            as app (normal user)
  reads $MFT and journal    pipe      index in memory
  sends names, sizes, dates ----->    search, window, shortcut
```

- **Service.** Answers only "read volume X" and "changes on X since N". Takes no paths and writes no files; on a drive
  without a change journal it turns the journal on. The app checks that the other end of the pipe is the process that
  Windows runs as the service. It parses the
  file table itself and sends only names, sizes and dates, because raw records can hold the contents of small files of
  other users. The pipe is open only to the user who installed it, because the file table lists every user's files. It
  lives in Program Files: a service in a folder that normal programs can write to would hand them admin rights.
- **Updates.** After a change the service reads the file's record again and sends how it looks now, rather than replaying
  events. So missed or doubled events do no harm.
- **Added folders.** The service has no part in them. The app walks them with the rights of the user and lets Windows tell
  what changes. Then it lists the changed folders again. If Windows reports too much at once, it walks everything again.
- **File lists.** The app reads them and looks every 5 seconds if the file has changed.
- **Limit.** 15 places: drives, added folders and file lists together. A file list counts once for each drive in it.
- **Index.** Flat arrays: name offset, parent, size, date, flags. Names in one UTF-8 block that also keeps invalid UTF-16
  names. Parents are file record numbers, so renaming or moving a folder changes one entry. Sort orders are made when first used.
- **Search.** NEON scan over the name block, split over the cores. Upper and lower case
  match for all letters. Accents and separators are ignored, see "Loose matching". Path matching marks matching folders
  first, then everything under them. One word must be in the name itself. Without that rule, `photo` gave 12,246 names on
  the test laptop and only 646 had the word, and among the 20 newest it was one.

Hard parts to test: files with several names (hard links), file records split in parts, changes that arrive during the first
read, and a journal that has wrapped after a long time off (then read the volume again).

## Defaults

| Setting | Default |
|---|---|
| Shortcut | Ctrl+Space shows the one window, Esc hides it. Changed on the Settings page |
| Run in background | Yes, without a tray icon |
| Search as you type | Yes, no delay |
| Empty search | Shows nothing |
| Match path | On |
| `*` and `?` | Match the whole name |
| OR and AND | OR before AND |
| Columns | Name, path, size and date modified. Size and date sort largest and newest first |
| Double click on the path | Opens the folder |
| Copy path | Without quotes |
| Rename | Selects the name without the extension. Undo is offered for 5 seconds |
| Delete | To the recycle bin. Asks first for several items |
| Exclude list | Empty. What is on it is left out before anything is stored |
| File lists (.findr, .efu) | None. Added lists are read and watched, and their files are marked as offline |
| USB, network and encrypted drives | None. Added ones get a normal folder scan and change watching |
| Nightly re-read of added folders | Off. When on, at 3:00. For drives that don't tell when files change |

The settings are one small text file, `%APPDATA%\FindR\settings.txt`, with the keys `shortcut`, `close`, `remember`, `exclude`,
`folder`, `list` and `daily`. Beside it the app writes one more file by itself: `opened.dat`, the files that were opened.
The Settings page changes only the lines of a setting that is different and keeps comments. Changes made by hand count
when the Settings page is opened. A copy can be exported and imported, as `.txt`: `.findr` is the ending of file lists.

**Encrypted vault drives:** a stored index would leave the names of files in the vault readable outside it. FindR keeps
them in memory only. For a vault that was added under "More places", it drops them when the vault is locked.

**Left out:** tabs, bookmarks, plug-ins, HTTP/FTP servers, a stored index of file contents, thumbnails, list view choices,
network indexes, run history. ReFS and FAT volumes are not found by themselves, but can be added as a folder.

## Search words in version 1

`two words` both · `a|b` either · `!word` not · `"exact words"` · `*.pdf` · `ext:jpg;png` · `file:` `folder:` `empty:` `copies:` ·
`a\b` across folders · `size:>100mb` · `dm:today` `dm:>2026-01-01` · `cute near:6 cat` at most 6 words apart

Nobody has to know these: the menus Type, Date, Size and Match write them into the search field. Regular expressions later,
if missed.

**Loose matching**, always on: `cafe` finds `cafés`, and `"cute cat"` finds `cute-cat.jpg` and `cute_cat.png`. Without quotes
the two words match those names anyway. It also means `uber` finds `über`; `case:` and `accents:` in front of a word make it
exact. Names with accents get a second, plain copy in the index. Milestone 0 counted that memory.

**Near** works in names and in "Text inside". It matters mostly for text: few file names are longer than 6 words.

## Metadata

`artist:` `album:` `title:` `genre:` `year:` for music, `camera:` `taken:` for photos, `length:` for music and video,
`author:` for documents.

- Typing one of these starts the reader. Only file types that can have the field are opened, and the rest of the search
  narrows them first. Results come in one by one, like with the quick toggles.
- What was read stays in memory until the window is hidden, so the next key press is fast. Nothing is saved on disk.
- Music, videos and photos are read with the property reader of Windows. It gives nothing for OGG, Opus and WebP. Documents are
  read by our own code, because Windows gave nothing for most of them.

## Saving results

"Save results" in the menu, or Ctrl+S, writes all results in the order shown, or only the selected ones when several are
selected: TXT (paths), CSV (name, path, size, date), HTML (a plain page) and FINDR, FindR's own file list. Its columns are those of
Everything's EFU, which can be added too.
A file is written only when asked for.

- CSV uses the list separator of the system and marks itself as UTF-8. Otherwise Excel puts it all in one column in many
  languages and breaks letters with accents.
- If results from an added folder are included, FindR asks before saving: if that is an encrypted drive, the names will be
  readable outside it. FindR can't tell which drives are encrypted, so it asks for every added folder.
- Instead of a text-only view: with a row selected, Ctrl+A and Ctrl+C copy all results as plain text. Same use, no second
  list to build.

## Quick toggles

A row under the search field. Both are off by default and reset for each new search. Files are opened and read at that
moment, so results come in one by one, with a progress line and Cancel. The 16 ms target is for names only.

| Toggle | Does | Reads |
|---|---|---|
| Inside documents | Opens a second field, "Text inside". The main field still narrows by name, folder or type | PDF, EPUB, Word, Excel, PowerPoint, OpenOffice, LibreOffice, plain text |
| Inside archives | The main field also matches names of files in archives | ZIP, RAR, 7z, TAR, CAB, ISO |

With both on, documents in archives are read too. "Text inside" starts only when the main field has something in it, so
one stray letter never reads the whole disk.

- **Separate process.** The same program file starts a second time as the reader, with the first toggle or metadata word,
  and closes when the window is hidden. FindR stays small, and a broken or harmful file can crash only the reader, which
  runs with as few rights as possible.
- **Readers.** EPUB, new Office and OpenDocument files are ZIP files with XML: our own code. PDF is
  our own code too: the filter of Windows was several times slower and failed on files that were cut off or damaged. It is
  used for one case, locked PDFs that open without a password. Old Office files (.doc, .xls, .ppt) go through the filter of
  Windows.
- **Archives.** ZIP and the names in RAR files are our own code. Everything else goes through `archiveint.dll`, the archive
  library that Windows 11 brings. So neither the 7-Zip library nor UnRAR is needed.
- **Not found, and said so in the window:** scanned PDFs without text, files with a password, files on offline drives.
  Online-only cloud files are skipped, because reading would download them.
- **Nothing is saved.** No text index on disk.

## Look and keys

`#111111` background, `#E6E6E6` text, `#8C8C8C` quiet text, `#2C2C2C` lines, Montserrat, square corners, no accent color.
Matching letters are brighter and heavier. Thin lines between rows instead of stripes.

Search field at the top, rows with icon, name, path, size and date, result count at the bottom.

| Key | Does |
|---|---|
| Down / Up | Move, without leaving the search field |
| Enter | Open |
| Ctrl+Enter | Show in folder |
| Ctrl+Shift+C | Copy full path |
| F2 | Rename |
| Ctrl+Z | Undo the renaming, in the list, while "Undo" is shown |
| Delete | To the recycle bin, in the list. In the search field it deletes letters |
| Ctrl+S | Save results |
| Right click, Shift+F10 | Our own short menu: open, show in folder, copy path, copy, rename, delete |
| Esc | Hide. On the Settings page: back to the search |

The native list gives screen readers the basics. Testing with a screen reader and filling the gaps is part of milestone 3,
not an extra. It is not done yet.

## Setup or portable

The setup is built. The portable version is only a plan so far.

One program file does everything: window, service and reader are the same file started in different ways.

| | Setup | Portable |
|---|---|---|
| Admin prompt | Once, at install | At every start of FindR |
| Reading the file table | Service | Helper process that ends with FindR |
| If admin is refused | Not installed | Slow folder scan, only files this user may see |
| Settings | `%APPDATA%\FindR\settings.txt` | Next to the program file |
| Start with Windows | Yes | No |

Portable never installs a service: a service started from a USB stick or a download folder could be swapped for another
program and run with full rights. Setup is the one for daily use.

## Milestones

0. **Proof.** *Done, passed.* Command-line program: read two drives, search with loose matching, print times, memory and
   item count. Compare names, sizes and dates with Everything. *Go on only if the memory, read and search targets hold.*
1. **Live index.** *Done.* Service, pipe, journal. Done when creating, renaming, moving and deleting 10,000 files
   ends with the same index as a fresh read.
2. **Window.** *Built, in daily test.* Shortcut, search field, list, sorting, open, show in folder, copy. Done when it can replace
   Everything for a day.
3. **Settings.** *Built, in daily test.* Settings page with exclusions, file lists and extra drives, all empty at first and
   set by hand. Rename, delete, saving results. *Not done, still open:* testing with a screen reader.
4. **Inside files.** *Built, in daily test.* Metadata, names in archives, text in documents, then documents in archives. Done when a test folder
   with every file type gives the right hits and FindR's own memory hasn't grown.
5. **Release.** *Done: 0.1.0 on 2027-01-02.* Setup, start with Windows, x64 build, README, licence. GitHub installs, updates and
   removes both programs on a fresh Windows before a release. The portable version is put off.
6. **Opened files first.** *Built, before 0.1.0.* Files opened before come first when a search finds them again: at most three,
   marked "Opened", the rest stays in order. A click on a column gives the plain order until the window opens again. Only
   the last 100 paths are kept, no search words, encrypted with the Windows account, because they can lie on an encrypted drive.
7. **Before 0.1.0, too.** *Built.* Folders left out by name. Sizes of folders, added up in about 5 ms for 600,000 names; a
   file with several names counts once. "Open with" and "Properties". Dragging files out, as a copy or link only, so that
   a slip of the mouse never moves a file. Left out on purpose: the full right-click menu of Windows, because it loads the
   code of other programs into FindR, and a saved index of document text. Settings can be exported and imported.
   Spanish beside English, chosen by the language of Windows and not by a setting. All words are in `src/ui/text.rs`.
8. **After 0.1.0.** *Built, not released.* The notes for the release are in `docs/releases/v0.2.0.md`.
   - **Text around hits.** A second line in each row. The reader picks the place where most of the words stand within 120
     letters and sends up to 240 letters with the hit. They are kept in memory until the next search.
   - **`copies:`** Same size, then the same first 64 KB, then the same whole file, all by SHA-256 from Windows. The reader
     makes the fingerprints, the largest files first, 5,000 at a time. Windows tells the number of each file, so that
     hard links and two ways to one file are not taken for copies. Among 90,240 pictures 45,263 had a size that is there
     twice, and comparing them took 13.5 s. All 1.03 million files of both drives have 893,000 such candidates.
   - **`empty:`** About 4 ms for 1.2 million names. The service marks links (reparse points), because a link to a folder looks
     like a folder without contents. An older service doesn't tell, so app and service have to be updated together,
     which the setup does.
   - **Menu Type.** It was called Kind. Windows says "Type" in Explorer. `copies:` and `empty:` are at its end, below a line,
     because nobody looked for them under Match and Size; each goes together with a type. What is chosen has a tick in place
     of a small dot. `kind:` is gone, without a second name for it. Thought about and left out: hints for words like
     "duplicates" while typing (people type names, not wishes), and ready searches in the empty window (always in the way).
   - **Typos.** Only when nothing was found and nothing was typed for 300 ms. Words of the names with one wrong letter, or two
     from 8 letters on, the closest and most common first, and only if they find something. 12 to 47 ms.

## Tools

- Local builds work without Visual Studio, with the Rust target `aarch64-pc-windows-gnullvm` and the linker that comes with
  Rust. It has import libraries for only a few Windows DLLs, so the others are declared with `raw-dylib`.
- The icon, manifest and version are written by `build.rs`, so no resource compiler is needed.
- Releases: the MSVC targets, built by GitHub Actions on ARM64 and x64 runners. A tag `v0.1.0` starts it. The tag must be the
  version in `Cargo.toml`, and the text is in `docs/releases`.

## Risks

- **Shortcut in use.** Windows gives a shortcut to one program only. If another program already has Ctrl+Space, FindR says
  so, and another one can be set on the Settings page.
- **Unsigned program and service.** Windows may warn at install. A signing certificate matters once others use FindR.
