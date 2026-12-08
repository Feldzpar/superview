# Command line

Everything Superview can save, it can also save without opening a window. The program returns 0 on
success and prints the error and a usage summary otherwise.

```
superview [log.pds]                      open a log (or nothing)
superview --export   <in.pds> <out>      convert
superview --extract  <in.pds> <out>      save the curve data
superview --create   <template> [data ...] <out.pds>   make a new log
superview --print    <in.pds> <printer>  print
superview --convert  <in.pds>            open the Save As dialog for a log
superview --shell on|off                 open .pds files with this program (Explorer menus)
superview --uninstall [--quiet]          remove what Superview Setup installed
```

## Convert: `--export`

```
superview --export <in.pds> <out.pdf|ps|tif|png|gif|svg|cgm|pds> [dpi] [from-in to-in] [options]
```

The output format follows the file extension. `dpi` applies to images (default 200, one pixel per PDS
unit). `from-in to-in` limits the output to part of the log, in inches from the top of the page.

| Option | Formats | Meaning |
|---|---|---|
| `paper=letter\|letter-continuous\|legal\|a4\|a4-continuous\|WxH` | PDF, PS | Paper size (W and H in inches) |
| `margin=TOP,BOTTOM` | PDF, PS | Margins in inches |
| `tiff=lzw\|g4\|packbits\|none` | TIFF | Compression |
| `page=INCHES overlap=INCHES` | images | Cut a long log into several files |
| `title=TEXT description=TEXT` | CGM | Metafile description |
| `encoding=binary\|text` | CGM | Binary or clear-text CGM |
| `shift=INCHES` | CGM | Vertical offset |

```
superview --export log.pds log.pdf paper=a4 margin=0.5,0.5
superview --export log.pds part.png 300 20 60
superview --export log.pds log.tif tiff=g4 page=40 overlap=1
```

## Data: `--extract`

```
superview --extract <in.pds> <out.csv|prn|las|dlis> [section=N] [from=X] [to=Y] [step=S] [channels=A,B] [las=3]
```

| Option | Meaning |
|---|---|
| `section=N` | Which part of the log (1 = first); all sections when left out (one file each) |
| `from=X to=Y` | Depth range, in the log's depth unit |
| `step=S` | Resample to this step |
| `channels=A,B,…` | Keep only these channels |
| `las=3` | LAS 3.0 instead of LAS 2.0 |

```
superview --extract log.pds log.las
superview --extract log.pds main.csv section=2 from=2300 to=2400 step=0.1 channels=GR,RHOZ,NPHI
```

## New logs: `--create`

```
superview --create <template or template.json> [data.las|dlis|csv|pds ...] <out.pds>
```

The template is a built-in name (*Triple Combo, Sonic, Cement Bond, Borehole Image and Dips,
Interpretation*), one of your saved templates, or a template `.json` file saved from the Create tab.
Data files are read in order; tracks marked *Automatic* find their curves by name.

```
superview --create "Triple Combo" run1.las out.pds
superview --create my-layout.json run1.dlis run2.las out.pds
```

## Printing: `--print`

```
superview --print <in.pds> <printer> [from-in to-in] [copies=N] [file=OUTPUT] [scale=PERCENT] [continuous=1]
```

| Option | Meaning |
|---|---|
| `copies=N` | Number of copies |
| `file=OUTPUT` | Print to a file |
| `scale=PERCENT` | 100 = true size; left out = fit the paper width |
| `continuous=1` | One long page, for roll or fanfold paper |

## Installer

```
Superview-Setup.exe --quiet [folder]
```

installs without a window, with Start menu and desktop shortcuts and `.pds` files opening in Superview.
