# Shortcuts and tools

On a Mac keyboard use Cmd for Ctrl. These are the usual keys; every one can be changed.

## Your own keys

Any command, tool or action can have a key. Open the command palette, go to a line and press `F2` (or click **Set key**), then press the keys. With the values of an action typed in, the key runs it with those values. `Backspace` takes the keys away. A key that is in use is named; press it again to move it. The palette shows the keys of every line.

The changes are kept in `keys.txt` in the settings folder of your system (`~/.config/glyphforge` on Linux, `Library/Application Support/glyphforge` on a Mac, `%APPDATA%\glyphforge` on Windows; `GLYPHFORGE_CONFIG_DIR` chooses another), one line for each command:

```
merge_overlaps = Ctrl+Shift+O, F5
rotate 45 = Ctrl+Alt+R
undo =
```

The first line replaces the keys of a command, the last one leaves it without any. **Import**, **Export** and **Reset keyboard shortcuts** are in the palette. In [Code Mode](codemode.md): `shortcuts()`, `set_shortcut()`, `reset_shortcuts()`, `import_shortcuts()`, `export_shortcuts()`. Keys without Ctrl or Alt that the editor needs itself (Enter, Esc, Tab, Space, Delete, arrows) cannot be given away.

## Everywhere

| Key | What it does |
|---|---|
| `F1` / `F2` | Quick start guide / manual; `Esc` closes them. In the command palette `F2` sets a key |
| `Ctrl+N` | New font |
| `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` | Open / save / save as |
| `Enter` / `Esc` when asked about unsaved changes | Save them / go back |
| `Ctrl+Z` / `Ctrl+Y` or `Ctrl+Shift+Z` | Undo / redo |
| `Ctrl+E` | Export the variable font |
| `Ctrl+R` | Repeat the last filter |
| `Ctrl+T` | Dark or light theme |
| `Ctrl+P` or `/` | Command palette: every action, glyph, tool and page by typing |
| `Ctrl+1` … `Ctrl+8` | Glyph Studio, Variations, Kerning, Notepad, Code Mode, Font Map, Features, Actions |

## Glyph Studio

| Key | What it does |
|---|---|
| `V` `P` `T` `R` `B` `M` `N` `K` `Q` `H` `C` `S` `U` `O` | Contour, Pen, Stem, Rapid, Brush, Metrics, Kerning, Knife, Measure, Hints, Colour, Sketch, Rectangle, Ellipse |
| `I` | Instructions |
| `2` … `9` / `1` | Lay font 2 … 9 over yours / show yours alone |
| `[` / `]` | The same glyph in the previous / next master; picked points stay picked where the masters match |
| `Ctrl+B` with nothing selected | Show or hide the glyph sidebar |
| `Ctrl+A` | Select all nodes |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+D` | Copy, cut, paste, duplicate contours |
| `Ctrl+H` / `Ctrl+J` | Flip horizontally / vertically |
| `Ctrl+L` | Rotate 90° |
| `Ctrl+G` / `Ctrl+B` | Grow / shrink the selection by 5% |
| `Ctrl+I` | Slant 10° |
| `Ctrl+M` | Merge overlaps |
| `Ctrl+K` | Reverse direction |
| `Ctrl+U` | Straight segment to curve |
| `Enter` | Corner or smooth node |
| `Delete` | Delete the selected nodes |
| Arrows | Nudge the selection, with the handles of its points; with nothing selected, left and right go to the next glyph |
| With the Hints tool | `Delete` removes the picked hint or zone, arrows move the hint, `Esc` lets go |
| With the Colour tool | `Delete` removes the picked layer, up and down change its place |
| With the Instructions tool | `Enter` puts the typed line in place of the picked one; clicking a point adds its number |
| With the Sketch tool | `Delete` removes the picked line, `Esc` lets go |
| `Shift` while dragging a point | The point stays on one axis, level with or straight above where it was |
| `Space` and drag | Move the canvas |
| Mouse wheel | Zoom |
| Right click on the canvas, or the menu key | Menu for what is under the pointer; arrows and `Enter` choose, `Esc` closes |

## Kerning, Features, Actions

| Key | What it does |
|---|---|
| Left / Right on Kerning | Change the pair by 5 |
| `Delete` on Kerning | Remove the pair |
| Left / Right on Features | Previous or next page of rules |
| `Enter` | Set the pair, add the rule, or run the action |

## Text fields

Left, Right, Home and End move the caret. `Ctrl+V`, `Ctrl+C` and `Ctrl+X` paste, copy and cut the whole field. Selecting part of the text is not possible yet.

## Tools

| Tool | How to use it |
|---|---|
| Contour | Select and drag nodes, handles and guides; drag on empty space to select an area |
| Pen | Click for corners, drag for curves, click the first node to close |
| Stem | Drag left or right to thin or thicken stems |
| Sigma | Intermediate shapes along an axis; shown on the Variations page |
| Rapid | Click points; smooth curves run through them |
| Power Brush | Drag a stroke; it becomes an outline |
| Trowel | Click a contour to simplify it |
| Cleaner | Drag a box over nodes to erase them |
| Metrics | Drag to change the advance width |
| Kerning | Drag to kern two letters on the canvas |
| Attach | Click to place anchors |
| Knife | Drag across a contour to cut it |
| Smart Corner | Click a corner to round it with even curvature |
| Ink Trap | Click an inner corner to cut a trap |
| Quick Measure | Drag to measure a distance |
| Autotrace | Turn an image into outlines |
| Hints | Drag across a stem for a hint, drag edges and alignment zones to move them |
| Colour layers | Click a colour layer to pick it; the card splits, adds, orders and colours layers, with gradients |
| Rectangle, Ellipse | Drag from one corner to the other |
| Instructions | The TrueType program of the glyph, `fpgm`, `prep` or `cvt`, line by line, with hinted pixels at any size |
| Sketch | Drag to draw behind the glyph, click a line to pick it; the card has an eraser and turns the sketch into outlines |

**Points and glyphs**: with a point selected, `Tab` and `Shift+Tab` walk along its contour. The glyphs you opened last stay as tabs at the bottom left of the canvas; click one to go back to it.
