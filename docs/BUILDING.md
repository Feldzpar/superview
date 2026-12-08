# Building

Superview is a Cargo workspace with three crates:

| Crate | What |
|---|---|
| `pds-core` | The engine: no window, no platform code |
| `superview` | The app, for Windows (and other desktops) and the browser |
| `setup` | The Windows installer (`superview-setup`) |

## Requirements

- [Rust](https://rustup.rs), stable, edition 2021.
- On Windows, the MSVC toolchain (Visual Studio Build Tools). The Windows SDK's `rc.exe` puts the icon
  and version into the programs; without it they build with no icon.

## The app

```
cargo build --release -p superview
```

The program is `target/release/superview(.exe)`. It is self-contained: fonts, the PDS line textures,
pen tips and fill patterns are built in.

Run the tests of the engine with `cargo test -p pds-core`.

## The installer

The installer carries the Superview built just before it, so build them in this order:

```
cargo build --release -p superview
cargo build --release -p superview-setup
```

`target/release/superview-setup.exe` is the whole installer. It installs for the current user, with no
administrator rights:

- the program in `%LOCALAPPDATA%\Programs\Superview`,
- Start menu and desktop shortcuts,
- `.pds` files opening in Superview, with *Convert with Superview* in their right-click menu,
- an entry in **Settings › Apps › Installed apps**, which runs `superview --uninstall`.

`superview-setup --quiet [folder]` installs without a window. Tests can send the registry entries and
shortcuts elsewhere with the environment variables `SUPERVIEW_UNINSTALL_KEY`, `SUPERVIEW_CLASSES` and
`SUPERVIEW_LINKS`. To pack another build, set `SUPERVIEW_EXE` to its path.

## The browser version

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129
sh web/build.sh
```

`web/dist` then holds a static site (`index.html`, `superview.js`, `superview_bg.wasm`) that any web
server can serve. Files are opened and saved through the browser. Printing, live logs and Explorer menus
are Windows only.

## Original fonts

PDS files name Bitstream Fontware fonts. They are copyrighted, so this repository has only their
**character widths** (`crates/pds-core/assets/font_metrics.bin`, made with the `pack_metrics` example),
and Superview draws the letters with the free Liberation fonts at those widths. Text therefore sits
exactly where the original viewer put it, in a slightly different typeface.

A build can draw the original outlines instead, if you hold a licence for them: put a pack of them, in
the same format as `font_metrics.bin`, at `crates/pds-core/assets/original_fonts.bin` and build again.
The build then uses it (see `crates/pds-core/build.rs`) and **View › Fonts** offers *Original
(Bitstream)*. This repository has no fonts and no tool to extract them. `original_fonts.bin` is listed
in `.gitignore`: never commit it or share builds that contain it.

## Developer examples

`crates/pds-core/examples` has small tools for working on the engine:

| Example | Does |
|---|---|
| `render` | `in.pds out.png [zoom] [free]`: render a log headlessly (zoom 1 = 200 dpi) |
| `extract` | Print what Extract would read |
| `create` | Make a log from a template without the app |
| `outline` | The parts the object tree finds |
| `itemdump`, `rawdump`, `datadump` | The display list, the raw plotted curves, the extracted data |
| `parts`, `extent` | Section layout checks |
| `pack_metrics` | Keep only the character widths of a font pack |

```
cargo run --release -p pds-core --example render -- log.pds log.png 1
```

## Window tests

Setting `SUPERVIEW_SCRIPT` to a text file drives the app for automated screenshots (see
`crates/superview/src/drive.rs`): lines such as `wait 30`, `click x y`, `drag x0 y0 x1 y1`,
`type text`, `key ctrl+z`, `shot out.png` and `quit`. Set `APPDATA` to a scratch folder to keep the
test's settings apart from yours.
