# User guide

Superview has one window: a ribbon of commands at the top, the log in the middle, the **Objects** pane
on the left and the **Properties** pane on the right. The ribbon has five tabs:

| Tab | For |
|---|---|
| **Home** | Opening, saving and converting, printing, zoom, going to the top or bottom |
| **Create** | Making a new PDS log from data |
| **Extract** | Saving the log's curves as numbers (LAS, DLIS, CSV, PRN) |
| **Annotate** | Drawing lines, arrows, boxes, text and callouts on the log |
| **View** | Width and zoom, refresh and pause, line weight, fonts, colours, which panes show |

The ribbon works like Microsoft Office's: groups fold into a single button when the window is narrow,
a double click on a tab (or Ctrl+F1) hides the ribbon, and the small arrow in a group's corner opens
that group's dialog.

![The Home tab](images/home.png)

## Opening logs

- **File › Open** (Ctrl+O), the **Recent** button, or drop a `.pds` file on the window.
- A log that is still being written is shown as it grows. **View › Pause** holds the picture;
  **Unpause** carries on. F5 reads the file again.
- With **File › Options**, Windows can open `.pds` files with Superview and add **Convert with
  Superview** to their right-click menu (the installer can do this for you).

## The window

- **Objects** lists what the log consists of: header, remarks, tool string, well sketch, each pass, its
  parameters and footer, the data, and annotations. Click an object to go to it; the triangles show what
  it holds.
- **Properties** shows the selected object's details: the well information, a pass's depth range on
  paper, a curve's unit and scale.
- The **pin** on a pane keeps it open. Unpinned, it hides at the edge of the window: click its name there.
- The **sun / moon** button switches between light and dark. **View › Colours** can follow Windows.
- Drag the empty part of the top row to move the window; double-click it to maximise.
- On a narrow window or a phone, the panes become buttons below the log.

![Dark mode](images/dark.png)

## Moving around

| Action | Control |
|---|---|
| Scroll | Mouse wheel |
| Scroll sideways | Shift + wheel |
| Zoom at the cursor | Ctrl + wheel, or pinch |
| Zoom in / out | Ctrl + + / Ctrl + − |
| Fit the width of the window | Ctrl+0 |
| Move the page | Drag (with the Select tool) |
| One screen | Page Up, Page Down, Space |
| Start / end of the log | Home, End |
| Read the file again | F5 |

## Saving and converting

- **Save As** (Ctrl+Shift+S) writes PDF, PostScript, TIFF, PNG, GIF, SVG, CGM or PDS.
  - PDF and PostScript can use cut-sheet or continuous paper with margins.
  - TIFF can be LZW, CCITT G4, PackBits or uncompressed; long logs can be cut into several images.
  - PDS keeps your annotations inside the file.
- **Vertical Crop** saves or prints only part of the log. Drag the orange marks on the log, or type the
  depths.
- **Capture Window** copies the visible part to the clipboard.

## Printing

- **Print** (Ctrl+P) fits the width of the paper or prints at a scale; 100% is true size.
- **Continuous paper** prints one long page, for roll or fanfold printers.
- **Print Length** (Ctrl+L) tells you how much paper the log takes.

## Extracting data

A PDS file is a drawing, but the curves in it were drawn from numbers, and Superview reads them back.

![The Extract tab](images/extract.png)

1. Open the log and choose the **Extract** tab (or **Home › Extract Data**).
2. Pick a section: a log with several parts (main pass, repeat, stations) has one section for each.
3. Choose the depth range, the step, the order and the channels in **Properties**.
4. Pick a format and **Save Data**.

| Format | Good for |
|---|---|
| LAS 2.0, LAS 3.0 | Well-log software (LAS 3.0 keeps arrays) |
| DLIS | Binary RP 66; keeps arrays, images and each channel's own sampling |
| CSV, PRN | Excel and other programs |

Values are as fine as the plot: 1/200 inch across the track. Curves whose scale is not printed in the
heading are given as a fraction of the track (unit `frac`). **Copy Table** copies the visible table.

## Creating a log

The **Create** tab makes a new PDS file from data, in the familiar wellsite layout.

![The Create tab](images/create.png)

1. **New** starts from a template: *Triple Combo, Sonic, Cement Bond, Borehole Image and Dips,
   Interpretation*, or one of your own.
2. **Load Data** reads LAS, DLIS, CSV, other text tables, or the data of another PDS log.
3. **Add Section** adds a header, remarks, tool string, well sketch, log, table, graph, picture, footer
   and more.
4. Click an object in the tree to change it in **Properties**. The arrows there move it; the eye in the
   tree leaves a section out.
5. **Save PDS** (Ctrl+S) writes the finished log. **Save As** makes PDF, TIFF and the other formats.

Notes:

- **Well information** is written once and used in the header, the titles and the footer. In any text,
  `{WN}` stands for the well and `{CN}` for the company.
- **Automatic** tracks find their curves in the loaded data by name. A section shown in orange has a
  problem: click it to read what.
- **Save Template** keeps the whole log, or one section, to use again. Templates can also be saved as
  `.json` files to share.
- Your work is kept when you close the program. Loaded data is not: load it again.

### Tool strings

The **Tool String** group on the ribbon offers 55 wireline tools by kind (heads, nuclear, resistivity,
sonic, imaging, NMR, sampling, cased hole, other), each with its drawing. A click adds one below the
selected tool.

![A tool string](images/tool-string.png)

To search tools by name or use, click **Tool String** in the tree. A tool's kind and description can be
rewritten; left empty, they follow its name, or its drawing (a bow spring is a neutron tool). Lengths and
sensor heights are typical values: check them against your own equipment.

## Annotations

| Tool | How |
|---|---|
| Line, Arrow, Rectangle | Drag on the log |
| Text | Click where it starts |
| Callout | Press at the point, drag to where the box goes |
| Select | Click to select, drag to move, double-click text to change it |

**Style** sets colours, line width, line style, arrow heads and fonts; it also changes the selected
annotation. Ctrl+Z / Ctrl+Y undo and redo; Del deletes. Annotations are kept next to the log in a
`.annot` file. The log itself is never changed unless you save over it.

## View options

- **Zoom / Width** (Ctrl+W): the page width used for display and output.
- **Crisp Pixels**: draw without anti-aliasing, like the original 1-bit renderer.
- **Font Weight** (Ctrl+F): thin (as drawn by the file), medium or bold text.
- **Fonts**: the free Liberation fonts, or PDSView's originals in builds that include them
  (see [Building](BUILDING.md#original-fonts)).

## Keys

| Key | Does |
|---|---|
| Ctrl+O | Open |
| Ctrl+S | Save annotations, or the new log on the Create tab |
| Ctrl+Shift+S | Save as |
| Ctrl+P | Print |
| Ctrl+L | Print length |
| Ctrl+W | Zoom and width |
| Ctrl+F | Font weight |
| Ctrl+A, R, T, B | Arrow, rectangle, text, callout |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+F1 | Show or hide the ribbon |
| F1 | Help |
| F5 | Read the file again |

## Where things are kept

| What | Where |
|---|---|
| Settings | `%APPDATA%\Superview\settings.txt` |
| Your templates and the log being created | `%APPDATA%\Superview` |
| Annotations | `<log>.annot`, next to the log |
| The program (installed) | `%LOCALAPPDATA%\Programs\Superview` |
