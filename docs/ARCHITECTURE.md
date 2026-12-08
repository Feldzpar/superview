# Architecture

Superview is two layers: **`pds-core`**, an engine with no window or platform code, and
**`superview`**, the app built on [egui/eframe](https://github.com/emilk/egui). The same app code
compiles to a Windows program and to WebAssembly for the browser.

```mermaid
flowchart LR
    subgraph core["pds-core (engine)"]
        direction TB
        stream["stream<br/>bytes → messages"] --> interp["interp<br/>messages → display list"]
        lib["prelude<br/>textures, pen tips, patterns"] --> interp
        font["font<br/>Fontware metrics,<br/>Liberation faces"] --> interp
        interp --> scene["scene<br/>items in page units"]
        interp --> raw["raw<br/>plotted samples"]
        scene --> render["render<br/>tiny-skia raster"]
        raw --> data["data<br/>channels, depths"]
        data --> datafile["datafile<br/>LAS · DLIS · CSV · PRN"]
        import["import<br/>LAS · DLIS · CSV · PDS"] --> compose
        create["create<br/>plans, templates"] --> compose["compose<br/>plan + data → PDS"]
        catalog["catalog<br/>55 tools"] --> compose
        scene --> write["write<br/>crop, annotations → PDS"]
        scene --> outline["outline<br/>parts of a log"]
    end
    subgraph app["superview (app)"]
        direction TB
        main["main<br/>window, tabs, log view"]
        ribbon["ribbon · theme · panes · tree"]
        export["export · pages · cgm · raster<br/>PDF · PS · TIFF · PNG · GIF · SVG · CGM"]
        print["print"]
        annot["annot"]
        appcreate["create · extract tabs"]
    end
    render --> main
    outline --> ribbon
    scene --> export
    datafile --> appcreate
    compose --> appcreate
    write --> annot
```

## Opening a log

```mermaid
sequenceDiagram
    participant F as .pds file
    participant S as stream
    participant I as interp
    participant Sc as scene
    participant R as render
    participant W as window
    F->>S: bytes
    S->>I: messages and argument tokens
    Note over I: prelude (line textures, pen tips, patterns, macros) first
    I->>Sc: lines, areas, text, images in 1/200-inch page units
    W->>R: visible rectangle, zoom, pixels per point
    R->>W: pixels for exactly that view
```

1. **`stream`** splits the byte stream into messages (a code and its argument tokens). See
   [PDS format](PDS_FORMAT.md).
2. **`interp`** runs the messages like the original renderer: contexts, maps and transforms, fonts,
   curves and their frames of data, grids, shaded areas, images, macros. The plot direction and paint
   order follow the original. The result is a **`scene`**: a display list of items in page units
   (1 unit = 1/200 inch, the page is 1650 units wide), already in paint order.
3. **`render`** rasterizes only the visible part of the scene with
   [tiny-skia](https://github.com/RazrFalcon/tiny-skia) at the screen's exact resolution. Nothing is
   cached as a bitmap between zoom levels, which is why the log stays sharp.

<p align="center"><img src="images/log.png" alt="A log drawn by the engine" width="70%"></p>

## Fonts

PDS names Bitstream Fontware fonts (`HEL`, `TIM`, `COU`, `GRE`, …). `font` keeps their character
widths in `assets/font_metrics.bin`, and draws the glyphs with Liberation Sans, Serif and Mono, scaled
to the original em and widths. Builds made with a licensed PDSView can draw the original outlines
instead (see [Building](BUILDING.md#original-fonts)).

## Reading data back

A PDS file stores each curve as positions across its track, not as values. `raw` records every
curve, array and shaded area as plotted, with its place on the page. `data` then:

- reads the scale (left and right limits, unit, linear or logarithmic) from the curve's header cell,
- finds depth from the printed depth numbers and the grid lines beside them,
- names channels from the header (or by track, colour and dash for processed logs),
- joins image pads and reads dips (tadpoles),

and `datafile` writes LAS 2.0, LAS 3.0, DLIS (RP 66 V1), CSV and PRN.

## Making logs

`create` describes a log as a **plan**: well information and a list of sections (header, remarks,
tool string, well sketch, log, table, graph, picture, footer…). `import` reads LAS, DLIS, CSV, text
tables and the data of other PDS files. `compose` writes the plan and data as a PDS stream the way
logging systems do: text and lines as drawing commands; curves, shading and images as data
(`DefVCurve`, `DefVArea`, `DefImage`, `FrameData`), so the result opens in any PDS viewer and its
values can be extracted again.

## The app

| Module | What |
|---|---|
| `main` | The window: tabs, the log view, zoom and scrolling, dialogs, the command line |
| `ribbon`, `theme`, `panes`, `tree` | The Office-style ribbon, colours and fonts, the Objects and Properties panes |
| `export`, `pages`, `cgm`, `raster` | Save As: PDF and PostScript pages, CGM, TIFF/PNG/GIF, SVG |
| `print` | Windows printing, cut-sheet and continuous |
| `annot` | Annotations, their `.annot` files and saving them into PDS |
| `create`, `extract` | The Create and Extract tabs |
| `settings`, `shell`, `uninstall` | Settings, Explorer integration, uninstalling |
| `sys` | What differs between Windows and the browser (files, time) |
| `drive` | Scripted input for window tests |

The installer (`crates/setup`) is a small egui program that carries the app, compressed, and installs
it for the current user.
