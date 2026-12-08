<p align="center">
  <img src="docs/images/banner.png" alt="Superview: a fast, native viewer and editor for PDS well-log graphics" width="100%">
</p>

<p align="center">
  <a href="#download"><b>Download</b></a> ·
  <a href="docs/USER_GUIDE.md"><b>User guide</b></a> ·
  <a href="docs/COMMAND_LINE.md"><b>Command line</b></a> ·
  <a href="docs/BUILDING.md"><b>Building</b></a> ·
  <a href="docs/ARCHITECTURE.md"><b>Architecture</b></a> ·
  <a href="docs/PDS_FORMAT.md"><b>PDS format</b></a>
</p>

---

**Superview** opens `.pds` well-log prints, the vector plot files that wireline logging software has
written for decades, and draws them sharply at any zoom. It is written from scratch in Rust and needs
no other software: no PDSView, no runtime, no administrator rights.

Like the original viewers, Superview redraws the log from its vector description at the screen's exact
resolution on every zoom and scroll. Curves, grids and text stay crisp, and a 100-metre log scrolls as
smoothly as a one-page header.

## Features

|   |   |
|---|---|
| **View** | Opens logs of any length. Smooth zoom and scroll, fit to width, paper sizes, light and dark modes. Follows a log that is still being written. |
| **Navigate** | An object tree finds the parts of a log (header, tool string, well sketch, each pass, parameters, footer) and jumps to them. A properties pane shows the well's details. |
| **Annotate** | Lines, arrows, rectangles, text and callouts, with undo. Kept beside the log in a `.annot` file, or saved into a PDS copy. |
| **Convert** | PDF, PostScript, TIFF, PNG, GIF, SVG, CGM and PDS, for the whole log or a depth range. Printing with true-scale or fit-to-paper, including continuous paper. |
| **Extract data** | Reads the plotted curves, arrays and images back into numbers: LAS 2.0, LAS 3.0, DLIS, CSV and PRN. |
| **Create logs** | Builds new PDS logs from LAS, DLIS, CSV or text data with templates (triple combo, sonic, cement bond, images and dips, interpretation…), a header, a drawn tool string from 55 tools, a well sketch, tables, graphs and pictures. |
| **Command line** | Every conversion, extraction and log creation also runs without a window, for batch jobs. |
| **Browser** | The same program compiled to WebAssembly runs in a web page. |

<p align="center">
  <img src="docs/images/home.png" alt="Superview showing a triple-combo log" width="49%">
  <img src="docs/images/dark.png" alt="Superview in dark mode" width="49%">
</p>
<p align="center">
  <img src="docs/images/create.png" alt="The Create tab with a new log" width="49%">
  <img src="docs/images/tool-string.png" alt="Designing a tool string" width="49%">
</p>
<p align="center">
  <img src="docs/images/extract.png" alt="Extracting curve data to LAS" width="80%">
</p>

<sub>All screenshots show a made-up demo well (“Demo-1”, made with Superview's own Create tab from random data).</sub>

## Download

Get **Superview-Setup.exe** from the [Releases](../../releases) page and run it.

- It installs for your Windows user only, so it needs no administrator rights.
- It adds Superview to the Start menu (and, if you like, the desktop) and can open `.pds` files with it.
- Remove it from **Settings › Apps › Installed apps**.

The installer is not code-signed. If Windows SmartScreen says *"Windows protected your PC"*, click
**More info → Run anyway**.

## Quick start

| Action | Control |
|---|---|
| Open a log | Ctrl+O, the Recent button, or drop a `.pds` file on the window |
| Scroll | Mouse wheel, Page Up / Page Down, Space, Home / End |
| Zoom at the cursor | Ctrl + wheel, or pinch |
| Fit the width | Ctrl+0 |
| Save as PDF, TIFF, SVG… | Ctrl+Shift+S |
| Extract the data | Home › Extract Data, or the Extract tab |
| Make a new log | Create tab › New |
| All keys and help | F1 |

More in the [user guide](docs/USER_GUIDE.md).

```
superview --export log.pds log.pdf
superview --extract log.pds log.las section=2 step=0.1
superview --create "Triple Combo" data.las new.pds
```

More in [Command line](docs/COMMAND_LINE.md).

## Building from source

You need [Rust](https://rustup.rs) (stable). On Windows, the MSVC toolchain.

```
cargo build --release -p superview
target/release/superview path/to/log.pds
```

See [Building](docs/BUILDING.md) for the installer, the browser version and the optional original fonts.

## Fonts

PDS logs name Bitstream Fontware fonts (Swiss 721, Dutch 801, Letter Gothic, Courier…). Those fonts are
copyrighted and **are not in this repository or in the released builds**. Superview draws text with the
free [Liberation](https://github.com/liberationfonts/liberation-fonts) fonts (SIL Open Font License)
instead, at the original fonts' character widths, so every string sits exactly where the original
viewer put it. See [Building › Original fonts](docs/BUILDING.md#original-fonts).

## Project layout

```
crates/pds-core     the engine: PDS decoding, interpretation, rendering, writing, data extraction, log creation
crates/superview    the desktop and browser app (egui / eframe)
crates/setup        the Windows installer
docs/               guides and format notes
web/                the browser page and build script
```

## Status

Superview has been compared pixel by pixel with the original renderer on a range of wellsite and
processed logs, including fill patterns, shaded areas, wrapped curves, images, dips (tadpoles) and tool
drawings.
Bug reports with a sample log (with any confidential data removed) are welcome.

## License

Superview's code is released under the [MIT License](LICENSE). The Liberation fonts in
`crates/pds-core/assets/free` are under the SIL Open Font License (see the `LICENSE` file there).
Superview ships no files from the original viewer: its line textures, pen tips and fill patterns are
its own designs, so lithology fills look different, and library pictures a log may call by name
(logos, tool drawings) are left out with a note.

## Trademarks

Superview is an independent project. It is not affiliated with, endorsed by or supported by SLB
(Schlumberger). PDSView, MAXIS and other names are trademarks of their respective owners and are used
here only to describe compatibility.
