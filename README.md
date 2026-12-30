# Dogear

A small macOS app (Tauri) to manage the EPUB books on a Kobo e-reader over USB. English and Italian, following the system language.

- Browse covers, reading state and free space; search and filter.
- Edit title, authors and language, with suggestions for common problems.
- Add books by drag and drop: check the details first, get a warning for duplicates.
- Keep a copy of every book in a folder on the Mac.
- Create, rename, fill and delete Kobo collections.
- Eject safely.

## Install

Download the DMG for your Mac from [Releases](https://github.com/gregogalante/dogear/releases/latest) and drag Dogear to Applications. The app is not notarized by Apple: at the first launch, allow it in **System Settings → Privacy & Security**.

## Develop

```sh
cargo run                  # the app
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
scripts/bundle-macos.sh    # target/release/bundle/macos/Dogear.app, needs tauri-cli
```

`DOGEAR_DEVICE=/some/folder` replaces the real device with a folder holding `.kobo/version` and `.kobo/KoboReader.sqlite`; `DOGEAR_DATA` moves settings and backups. Always use both when testing writes.

The engine is `src/lib.rs` and its modules, `src/main.rs` only exposes it to `ui/` (static files, no bundler). `examples/kobo.rs` offers the same engine on the command line.

## How editing works

Kobo keeps title, author and language both in the EPUB and in `.kobo/KoboReader.sqlite`. Dogear prepares both files on the computer, verifies them, saves the originals in `~/Library/Application Support/Dogear/backups`, then replaces them on the device. Backups are never deleted automatically.

- Never rename a book that is on the device: its path identifies the reading progress.
- The database is undocumented. Writing is enabled only for known schema versions (`WRITABLE_SCHEMAS`).
- `___FileSize` is updated with the book. Confirmed on firmware 6.1.286258 (schema 222): no new import, progress and chapters kept.
- All authors go in a single `dc:creator`: Kobo shows only the first one when they are separate.
- New books are only copied: the device imports them after ejecting.
- DRM-protected books are refused.

## Copy on the Mac

`src/mirror.rs` copies every EPUB into the chosen folder, with the same relative paths, each time the library is loaded. It only adds or updates: books missing from the device are kept and can be sent back. A damaged book never replaces a good copy, and a replaced copy goes to the backups first. Reading progress and collections are not copied.

## Collections

A book belongs to one collection: saving a collection removes its books from the others. The Kobo itself allows more, so the library may show several.

`src/collections.rs` writes the `Shelf` and `ShelfContent` tables. Firmware families disagree on booleans (`'true'` text or `1`), so Dogear copies the encoding of a collection already on the device and refuses to create one without such a model. New rows match those written by firmware 6.1.286258.

## Release

Set the version in `Cargo.toml`, then run the Release workflow. It builds both architectures and creates a draft; publishing the draft creates the tag.
