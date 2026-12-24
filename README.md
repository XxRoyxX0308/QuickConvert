# QuickConvert

Simple PDF and image tools for Windows, written in Rust. Pick a tool, drop in your
files, press one button.

Everything happens on your own computer. There is no account, no upload and no
size limit.

## What it can do

| Tool | What it does |
| --- | --- |
| Merge PDF | Joins PDFs and images into one PDF, in the order you like |
| Edit pages | Splits a PDF, or turns, moves and removes its pages |
| Compress PDF | Makes a PDF smaller by scaling down the images in it |
| Unlock PDF | Saves a copy that opens without the password |
| PDF to images | Saves every page as JPG or PNG |
| Images to PDF | Puts photos and scans together in one PDF |
| Convert images | Turns WebP, PNG, JPG, BMP, GIF and TIFF into JPG or PNG |

## Good to know

- Your files are never changed. Results are saved next to the original, or in a
  folder you choose. If a name is taken, the new file is called `name (2)`.
- You can also drop files on the first screen and pick the tool afterwards.
- Merging keeps links, form fields and bookmarks, and adds a bookmark for each file.
  Images get a page of their own, as big as the pages of the first PDF.
- Every tool opens locked PDFs if you type the password. It is never saved, and a
  password that fits is tried on the other locked files too. What you save opens
  without a password.
- Pages that you leave out when editing are really gone. Their text, images and
  form entries are not hidden in the new file.
- Compressing never touches text. A PDF without images hardly gets smaller, and
  then no new file is made.
- JPG photos go into a PDF without losing quality, and sideways phone photos are
  turned upright.
- Digital signatures are only valid for the original file, not for the new one.

## What it cannot do

- Open locked PDFs if you do not know the password
- Convert Word, Excel or PowerPoint files
- Read HEIC photos

## Keys

| Key | What it does |
| --- | --- |
| `Ctrl+O` | Add files |
| `Enter` | Try the password |
| `Shift` + click | Pick all pages up to this one |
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
| `tool.rs` | The seven tools, and which files they take |
| `job.rs` | Runs a tool on files, with progress and cancelling |
| `pdf.rs` | Takes pages out of PDFs, builds new ones, and removes passwords |
| `compress.rs` | Makes PDFs smaller |
| `render.rs` | PDF pages to images |
| `images.rs` | Reading and writing images |
| `output.rs` | Saving results without replacing anything |
| `app.rs` | The window |
| `files.rs` | The list of files, and their passwords |
| `editor.rs` | Choosing, turning, moving and removing pages |
| `drawings.rs`, `theme.rs` | The drawings on the cards, and looks |

PDFs are read and written with [lopdf](https://crates.io/crates/lopdf) and drawn with
[hayro](https://crates.io/crates/hayro). The window is made with
[egui](https://crates.io/crates/egui).

## License

QuickConvert is free to use, change and share under the [MIT license](LICENSE).

`QuickConvert.exe` also contains software and fonts made by others. Their licenses are
in `THIRD-PARTY-LICENSES.txt`, next to the program in every
[release](https://github.com/XxRoyxX0308/QuickConvert/releases/latest). Pass that file on
together with the program.
