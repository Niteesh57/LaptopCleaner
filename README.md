# Laptop Cleaner

A small Windows app, written in Rust, that clears temporary files and helps you
decide what else to remove. It never deletes your own files without asking, and it
does not use the internet.

![The Temporary files page, listing what can be cleaned and how much space it takes](docs/temporary-files.png)

## Features

| Page | What it covers | How it is removed |
|---|---|---|
| **Temporary files** | Temp folders, crash reports, shader cache, and Chrome, Edge, Brave and Firefox caches | One click, permanently |
| **Downloads** | Everything in your Downloads folder, with exact copies marked | You tick each item. It goes to the Recycle Bin |
| **Large files** | Files over 100 MB in your user folders | You tick each item. It goes to the Recycle Bin |
| **Recycle Bin** | Shows its size and empties it | Asks first, because it cannot be undone |
| **Heat and speed** | Shows which programs keep the processor busy | Removes nothing |

npm, pip and Cargo download caches are also listed under Temporary files, but are
not ticked by default.

![The Downloads page, where nothing is ticked until you choose it](docs/downloads.png)

## Build and run

You need Windows 10 or 11 and [Rust](https://rustup.rs).

    cargo run --release

The program is saved as `target\release\laptop-cleaner.exe`. It is a single file and
needs no installer. Windows may warn about it on another computer because it is not
signed.

## How it stays safe

- It cleans only a fixed list of folders. See `categories()` in [`src/engine.rs`](src/engine.rs).
- It refuses any folder that is, contains, or sits inside Documents, Downloads,
  Desktop, Pictures, Videos or Music.
- It keeps temp files created or changed in the last 3 days. You can choose 1, 3, 7 or 30.
- It checks every file again just before deleting it, and keeps any that changed since the scan.
- It skips files that are in use, and the cache of any browser that is open.
- It never follows links or junctions to other folders.
- It leaves browser passwords, history, bookmarks and cookies alone.
- It records everything it removes in `%LOCALAPPDATA%\LaptopCleaner\cleaning-log.txt`.

## Tests

    cargo test

The tests in [`tests/safety.rs`](tests/safety.rs) cover the rules above using
temporary sample folders.

## Project layout

| File | Purpose |
|---|---|
| `src/engine.rs` | Finds and deletes temporary files, with the safety rules |
| `src/review.rs` | Lists downloads and large files for you to decide |
| `src/system.rs` | Calls to Windows: Recycle Bin, disk space, processor time |
| `src/main.rs` | The window and its pages |
| `src/theme.rs` | Colours, fonts and small widgets |

## Known limits

- It does not show the laptop's temperature.
- Some of `C:\Windows\Temp` can only be cleaned when the app is run as administrator.

## License

[MIT](LICENSE)
