# The PDS format

PDS is the plot format wireline logging software has used since the late 1980s for log prints: headers,
tracks, curves, grids, tool drawings and text, stored as drawing instructions. No public specification
exists. These notes describe the format as Superview reads and writes it, learnt by studying how the
original viewer draws files, so that other programs can read these logs too.

## Overview

- A `.pds` file is a **vector** metafile, not CGM. File headers name the version, for example
  *"Pds Spec 2.9, December, 1992"*; older files say *"Pds Spec. 2.2, January 13, 1988"*.
- It is a **plot** format: the curve data is usually delivered separately (LAS, DLIS, LIS), but the
  plotted samples are in the file and can be read back (see [Data](#data)).
- Because the file holds curve definitions and samples rather than pixels, a viewer draws every curve
  at the output's resolution, which is why PDS logs stay sharp at any zoom.
- Files are padded with `0x00` to 512-byte blocks, a legacy of VAX/VMS records.

## Messages

A file is a flat stream of **messages**. Each is a code followed by zero or more argument tokens; the
arguments continue until the next byte below `0x81`.

| Bytes | Message code |
|---|---|
| `0x03`–`0x7f` | the byte itself |
| `0x01 b` | `0x80 + b` |
| `0x02 hi lo` | a 16-bit code (codes above 300 are invalid) |

There are 187 named codes (`crates/pds-core/src/opcodes.rs` has their names and argument counts). The
stream ends at an end marker or at the end of the file.

## Argument tokens

| Byte | Meaning |
|---|---|
| `0x82 n`, `0x83 nn` | list of n tokens |
| `0x84 n`, `0x85 nn` | string of n bytes |
| `0x86 n`, `0x87 nn`, `0x89 nnn` | bit string of n **bits** (ceil(n/8) bytes), used for bitmap rows |
| `0x88 a b` | fraction a/b |
| `0x8c`–`0x8f` | unsigned integer, 1–4 bytes, big-endian |
| `0x90`–`0x93` | signed integer, 1–4 bytes, big-endian |
| `0x98`–`0x9f` | short string, 1–8 bytes |
| `0xa0`–`0xbf` | typed integer: kind `b − 0x9f`, then `(b − 0x98) / 8` bytes |
| `0xc0`–`0xc9` | macro parameter `$p0`–`$p9` |
| `0xe0`–`0xfe` | small integer `b − 0xef` (−15..15) |
| `0xff` | null: use the default |

**Macros:** `DefMacro` takes a name, then `0xce` (begin), messages, `0xcf` (end). Inside, each
message takes exactly its listed argument count, and `$p0`–`$p9` refer to the call's arguments.

## What a log contains

- **Header:** `PDSVersion`, then `PDSComment` lines between `#origin-begin#` and `#origin-end#` with
  LAS-style well information (CN company, WN well, FN field, DATE, API, UWI…).
- **Page:** `SetHScale [0, 1650]` sets the horizontal units. One unit is 1/200 inch, so a page is
  8.25 inches wide.
- **Tracks:** `DefTrack [name, left, right]`, e.g. `T1 0..500`, depth track `500..650`,
  `T23 650..1650`.
- **Curves:** `DefVCurve [name, …, dtype, colour, texture, pen, pattern, …]` declares a source;
  `DefPrimaryVCurve [name, source, track, left, right, colour, texture, pen, pattern]` draws it from
  `left` to `right` across the track, clipped. `DefWrapVCurve` wraps around instead (backup scales).
- **Frames:** `DefFrame [name, ?, [curves]]` and `BindFrame [name, id]` group curves sampled together.
  `FrameData [id, step, packed samples]` carries one sample per curve, already in plot units, at step
  *i* of the frame's own sampling.
- **Drawing:** contexts (`DefContext`, `SetContext`, `InitContext`, `DelContext`), transforms
  (`MakeXform`, `MakeShiftXform`, `MakeScaleXform`, `MakeRotateXform`, `SetXform`, `Push/PopXform`),
  text (`SelectFont`, `TextRel`), lines and boxes (`DrawHLineAbs`, `DrawVLine*`, `FullRect`,
  `FillRect`, `DrawRect`), grids (`DefCenterMask`, `DefSpanMask`, `DefMaskUse`), shading (`DefVArea`,
  `DefHArea`), images (`DefImage`) and patterns (`BindPattern`).
- **Progress:** `RenderRel n` advances the plot by n vertical units, `RenderAbs v` moves to v.

## Coordinates

- x runs from 0 to the `SetHScale` width; y runs down the page.
- **Plot direction** is fixed by the first `LogDirectionUp` or `LogDirectionDown`. Up plots are
  written bottom-first; the finished page is turned over so the heading ends up on top.
- **Contexts** form a tree. Each has its own render position, which never goes backwards; progress
  carries up to the contexts it was entered from, and a parent moves to the minimum of its children's
  positions. The page is as long as the furthest point reached.
- **Maps:** `MapHorizontal` / `MapVertical [ctx, start, localAtStart, end, s]` map a context's local
  units to its parent's. An integer `s` is the local value at `end`; a fraction is the scale itself.
- **Transforms** keep only scale and shift when composed. `SetXform` sets the pending transform,
  `PreSetXform` applies pending then current, `PostSetXform` current then pending.
- **Fonts:** `SelectFont [family, size, angle, angle, …, style, …, id]`. Positive sizes are in the
  context's vertical units; negative sizes are points. The em in device pixels is `size × 1.3`.
  Text is placed by `TextRel [layer, hjust %, vjust %, string]` (0 = left/baseline, 50 = centre).

## Drawing rules

- **Paint order:** every item has a layer; higher layers paint on top. The order key combines the
  context's priority, the layer's priority (`LayerPriorities`) and the order of drawing.
- **Colours** are mixes from 0 to `DefColorMax` (often 4) per channel: channel = min(255, level × 256 / max).
- **Line textures:** LT0 solid, LT1 dotted, LT2 dashed, LT3 dash-dot. Superview's prelude
  (`crates/pds-core/src/prelude.rs`) defines these, the pen tips (SQn, UPTn), 103 fill patterns and a
  few common macros before every file is read. The pattern designs are Superview's own, drawn to
  match the pattern names; they are not copies of the original viewer's library.
- **Patterns** are 32 bits wide and at least 8 rows high, tiled from the page origin.
- **Shaded areas:** `DefVArea [name, ?, curveA, curveB, pattern, colourA, colourB, flags]` fills
  between two curves: colour A where A lies left of B (flag bit 0: opaque background, bit 1: both sides).
- **Images:** `DefImage` cells wrap inside the track; colours paint in order of first appearance.
- **Curves** are cut at the ends of their enabled range (`EnableEntityAbs` to `DisableEntityAbs`).
- Filled boxes and lines cover both end pixels; pens of size 0 draw nothing.

## Data

The samples in `FrameData` are positions across the track in 1/200 inch, so values come from the
curve's header cell:

- **Scale:** the left and right limits and the unit printed in the heading; limits 100 or more times
  apart mean a logarithmic grid.
- **Depth:** from the printed depth numbers and the paper scale (e.g. 1:200). Station logs run in time.
- **Names:** acquisition logs name their channels; processed logs are matched by track, colour, width
  and dash with the legend.
- **Dips** are read from tadpole heads on the dip grid, with the azimuth from the tail.

Read this way, 1:1000 and 1:200 plots of the same log agree within a few centimetres.

## Writing PDS

Superview writes PDS in three ways:

- **New logs** (Create): curves, shading and images as `DefVCurve` / `DefVArea` / `DefImage` with
  `FrameData`, text and lines as drawing commands, section by section.
- **Annotations:** an extra block of ordinary drawing commands in a context of its own, which any PDS
  viewer shows.
- **Crops:** a part of a log, drawn again as a flat PDS file.

What the original engine insists on, and Superview follows:

- `SelectFont` takes the angle twice (line and letters).
- The boundary curves of a `DefVArea` must be enabled; they use the pen `SQ0`, which leaves no mark.
- `InitContext` drops graphics drawn ahead, so in combined logs everything is written section by section.
