# QuickConvert

Simple PDF and image tools for Windows, written in Rust. Drop in your files, change what
you like, press one button.

Everything happens on your own computer. There is no account, no upload and no
size limit.

## Edit PDF

The main tool. It does everything in one place:

1. **Put pages together.** Add as many PDFs and images as you like. Move, turn and
   remove their pages.
2. **Draw and write.** Use a pen or a marker, write text anywhere, in any color, and
   place pictures such as a signature or a logo, on one page or on all of them.
3. **Save it the way you need.** As one PDF, one PDF per page, or cut into parts, and
   compressed if you want.

Every change can be undone.

## Quick tools

| Tool | What it does |
| --- | --- |
| Merge PDF | Joins PDFs and images into one PDF, in the order you like |
| Split PDF | Takes pages out, cuts a PDF into parts, or saves every page on its own |
| Compress PDF | Makes a PDF smaller by scaling down the images in it |
| Unlock PDF | Saves a copy that opens without the password |
| PDF to images | Saves every page as JPG or PNG |
| Images to PDF | Puts photos and scans together in one PDF |
| Convert images | Turns WebP, PNG, JPG, BMP, GIF and TIFF into JPG or PNG |

## Good to know

- Your files are never changed. Results are saved next to the original, or in a
  folder you choose. If a name is taken, the new file is called `name (2)`.
- You can also drop files on the first screen and pick the tool afterwards.
- Links, form fields and bookmarks are kept. When files are put together, each one
  gets a bookmark. Images get a page of their own, as big as the pages of the first PDF.
- Every tool opens locked PDFs if you type the password. It is never saved, and a
  password that fits is tried on the other locked files too. What you save opens
  without a password.
- Pages that you leave out are really gone. Their text, images and form entries are
  not hidden in the new file.
- Drawing over something only covers it, also in white. What is below stays in the
  file, so this is no way to hide secrets.
- Form fields that you draw or write over become a part of the page. The others can
  still be filled in.
- Text that you write can be searched and copied. It uses the fonts of Windows, and
  the letters it needs become part of the PDF.
- Compressing never touches text. A PDF without images hardly gets smaller.
- JPG photos go into a PDF without losing quality, and sideways phone photos are
  turned upright.
- Digital signatures are only valid for the original file, not for the new one.

## What it cannot do

- Change the text that is already in a PDF
- Open locked PDFs if you do not know the password
- Convert Word, Excel or PowerPoint files
- Read HEIC photos

## Keys

| Key | What it does |
| --- | --- |
| `Ctrl+O` | Add files |
| `Ctrl+Z`, `Ctrl+Y` | Undo and redo |
| `Shift` + click | Pick all pages up to this one |
| Drag from an empty spot | Pick all pages that the box touches |
| `Ctrl+A` | Pick all pages |
| `Delete` | Remove the picked pages, or what is selected on the page |
| `Shift` + drag | Draw a straight line |
| Arrows | Move what is selected on the page |
| `Page Up`, `Page Down` | Previous and next page while drawing |
| `Ctrl` + wheel | Zoom while drawing |
| `Esc` | Back to all tools |

## Building

Needs [Rust](https://rustup.rs) with the Visual Studio C++ build tools.

    cargo run --release

The finished program is the single file `target\release\quickconvert.exe`. It needs
nothing else and can be copied anywhere.

## Tests

    cargo test

The tests make their own PDFs and images, run every tool on them, and drive the real
window contents off screen. Set `QUICKCONVERT_SHOTS` to an existing folder to save
screenshots. To see how long big files take:

    cargo test --release --test engine -- --ignored --nocapture

## Code

| File | Job |
| --- | --- |
| `tool.rs` | The eight tools, and which files they take |
| `job.rs` | Runs a tool on files, with progress and cancelling |
| `pdf.rs` | Takes pages out of PDFs, builds new ones, and removes passwords |
| `marks.rs` | Lines, text and pictures that are put on pages |
| `letters.rs` | Places text, and puts its fonts into the PDF |
| `compress.rs` | Makes PDFs smaller |
| `render.rs` | PDF pages to images |
| `images.rs` | Reading and writing images |
| `output.rs` | Saving results without replacing anything |
| `app.rs` | The window |
| `files.rs` | The list of files, and their passwords |
| `editor.rs` | The main tool: its pages, undo, and how to save |
| `canvas.rs` | Drawing, writing and placing pictures on a page |
| `palette.rs` | The colors to choose from, and mixing others |
| `splitter.rs` | The split tool |
| `sheets.rs`, `grid.rs` | Show pages with everything on them, and all pages at once |
| `drawings.rs`, `theme.rs` | The drawings on the cards, and looks |

PDFs are read and written with [lopdf](https://crates.io/crates/lopdf) and drawn with
[hayro](https://crates.io/crates/hayro). Text is placed with
[harfrust](https://crates.io/crates/harfrust), and its fonts are cut down with
[subsetter](https://crates.io/crates/subsetter). The window is made with
[egui](https://crates.io/crates/egui).

## License

QuickConvert is free to use, change and share under the [MIT license](LICENSE).

`QuickConvert.exe` also contains software and fonts made by others. Their licenses are
in `THIRD-PARTY-LICENSES.txt`, next to the program in every
[release](https://github.com/XxRoyxX0308/QuickConvert/releases/latest). Pass that file on
together with the program.
