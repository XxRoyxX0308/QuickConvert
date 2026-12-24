//! Runs a tool on files. This is all the work behind the big button, without any window.

use crate::compress::{Level, compress};
use crate::images::{Format, decode, encode_jpg, read};
use crate::output::{Output, file_name, size_label, stem};
use crate::pdf::{self, Builder, PageEdit, Paper, Picture};
use crate::render::{Cache, Pages};
use crate::tool::Kind;
use crate::{Result, images};
use rayon::prelude::*;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, LazyLock};

/// A file to work on.
#[derive(Clone)]
pub struct Input {
    pub path: PathBuf,
    /// Empty for files that have none.
    pub password: String,
    /// The PDF to use instead of the file itself, if it is in memory. Images are turned into one
    /// before they are edited.
    pub pdf: Option<Arc<Vec<u8>>>,
}

impl From<PathBuf> for Input {
    fn from(path: PathBuf) -> Input {
        let password = String::new();
        Input {
            path,
            password,
            pdf: None,
        }
    }
}

/// How to cut a PDF into several ones.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Split {
    EveryPage,
    /// A new PDF starts at each of these places, counted from 0.
    At(Vec<usize>),
}

impl Split {
    /// The pages of each new PDF, for `count` pages altogether.
    pub fn parts(&self, count: usize) -> Vec<Range<usize>> {
        let mut starts = vec![0];
        match self {
            Split::EveryPage => starts.extend(1..count),
            Split::At(places) => starts.extend(places.iter().filter(|&&p| p > 0 && p < count)),
        }
        starts.sort();
        starts.dedup();
        let ends = starts[1..].iter().copied().chain([count]);
        starts
            .iter()
            .copied()
            .zip(ends)
            .map(|(a, b)| a..b)
            .collect()
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Task {
    /// Puts these pages together, from all files.
    Edit {
        pages: Vec<PageEdit>,
        split: Option<Split>,
        level: Option<Level>,
    },
    /// Joins PDFs and images.
    Merge,
    /// Cuts a PDF into several ones.
    Split(Split),
    /// Makes one PDF with some of the pages.
    TakeOut(Vec<usize>),
    /// Saves copies that open without a password.
    Unlock,
    Compress(Level),
    /// The number is pixels per inch.
    PdfToImages(Format, u32),
    ImagesToPdf(Paper, bool),
    ConvertImages(Format),
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// The files that were made.
    pub files: Vec<PathBuf>,
    /// Sizes of the original and the new files, for tools that make files smaller.
    pub sizes: Option<(u64, u64)>,
    /// What else there is to know, such as files that were skipped.
    pub notes: Vec<String>,
}

#[derive(Default)]
pub struct Progress {
    total: AtomicUsize,
    done: AtomicUsize,
    /// Which file is being worked on, and how many there are, if that is done one after another.
    file: AtomicUsize,
    files: AtomicUsize,
    cancelled: AtomicBool,
}

impl Progress {
    /// Announces more steps.
    pub fn expect(&self, steps: usize) {
        self.total.fetch_add(steps, Relaxed);
    }

    pub fn step(&self) {
        self.done.fetch_add(1, Relaxed);
    }

    /// Starts counting steps from zero for the next file.
    fn next_file(&self, file: usize, files: usize) {
        self.total.store(0, Relaxed);
        self.done.store(0, Relaxed);
        self.file.store(file, Relaxed);
        self.files.store(files, Relaxed);
    }

    /// From 0 to 1.
    pub fn fraction(&self) -> f32 {
        let steps = self.done.load(Relaxed) as f32 / self.total.load(Relaxed).max(1) as f32;
        (self.file.load(Relaxed) as f32 + steps) / self.files.load(Relaxed).max(1) as f32
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }

    /// Fails once the job is cancelled.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err("Cancelled".to_owned())
        } else {
            Ok(())
        }
    }
}

/// Leaves room for the window and other programs. Every thread can hold a big picture in memory.
static WORKERS: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let threads = cores.div_ceil(2).clamp(2, 8);
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("threads can be started")
});

/// Runs a task and saves the results in `folder`. If it fails, no new files are left.
pub fn run(task: &Task, files: &[Input], folder: &Path, progress: &Progress) -> Result<Outcome> {
    let first = files.first().ok_or("There are no files.")?;
    let name_of_first = stem(&first.path);
    let mut output = Output::new(folder);
    let mut outcome = Outcome::default();
    let work = || match task {
        Task::Merge => merge(files, &name_of_first, &output, progress),
        Task::Edit {
            pages,
            split,
            level,
        } => {
            // Files whose pages were all removed are not needed.
            let mut used: Vec<usize> = pages.iter().map(|edit| edit.file).collect();
            used.sort();
            used.dedup();
            let place = |file| used.binary_search(&file).unwrap_or(0);
            let pages: Vec<PageEdit> = pages
                .iter()
                .map(|edit| PageEdit {
                    file: place(edit.file),
                    ..edit.clone()
                })
                .collect();
            let used: Vec<&Input> = used.iter().filter_map(|&file| files.get(file)).collect();
            let name = pages.first().and_then(|edit| used.get(edit.file));
            let name = name.map_or(name_of_first.clone(), |file| stem(&file.path));
            let split = split.as_ref().map(|split| (split, name.as_str()));
            let sizes = build(
                &open_all(&used, progress)?,
                &pages,
                (split, &format!("{name} edited")),
                *level,
                &mut output,
                progress,
            )?;
            if level.is_some() {
                // Less than 3% is not worth mentioning.
                if sizes.1 * 100 > sizes.0 * 97 {
                    let note = "There was nothing to make smaller.";
                    outcome.notes.push(note.to_owned());
                } else {
                    outcome.sizes = Some(sizes);
                }
            }
            Ok(())
        }
        Task::Split(split) => {
            let source = open_all(&[first], progress)?;
            let pages = untouched(0..source[0].0.page_iter().count());
            let names = (Some((split, name_of_first.as_str())), "");
            build(&source, &pages, names, None, &mut output, progress).map(|_| ())
        }
        Task::TakeOut(pages) => {
            let name = format!("{name_of_first} {}", pages_label(pages));
            let pages = untouched(pages.iter().copied());
            let source = open_all(&[first], progress)?;
            build(&source, &pages, (None, &name), None, &mut output, progress).map(|_| ())
        }
        Task::Unlock => {
            progress.expect(files.len());
            for file in files {
                progress.check()?;
                match pdf::unlock(open(file)?).map_err(|e| blame(file, e))? {
                    Some(bytes) => {
                        output.save(&format!("{} unlocked", stem(&file.path)), "pdf", &bytes)?
                    }
                    None => {
                        let name = file_name(&file.path);
                        outcome.notes.push(format!("{name} is not locked."));
                    }
                }
                progress.step();
            }
            Ok(())
        }
        Task::Compress(level) => {
            let mut sizes = (0, 0);
            for (i, file) in files.iter().enumerate() {
                progress.next_file(i, files.len());
                let before = std::fs::metadata(&file.path).map_or(0, |m| m.len());
                let bytes = compress(open(file)?, *level, progress).map_err(|e| blame(file, e))?;
                let after = bytes.len() as u64;
                // Less than 3% is not worth another file.
                if after * 100 > before * 97 {
                    let name = file_name(&file.path);
                    outcome
                        .notes
                        .push(format!("{name} is already small ({}).", size_label(before)));
                    continue;
                }
                output.save(&format!("{} compressed", stem(&file.path)), "pdf", &bytes)?;
                sizes = (sizes.0 + before, sizes.1 + after);
            }
            outcome.sizes = (sizes.0 > 0).then_some(sizes);
            Ok(())
        }
        Task::PdfToImages(format, dpi) => {
            let open =
                |file: &Input| Pages::open(&file.path, &file.password).map_err(|e| blame(file, e));
            let sources = files.iter().map(open).collect::<Result<Vec<Pages>>>()?;
            let total: usize = sources.iter().map(Pages::count).sum();
            progress.expect(total);
            if total > 1 {
                output = Output::in_new_folder(folder, &format!("{name_of_first} images"))?;
            }
            for (file, source) in files.iter().zip(&sources) {
                let (name, count) = (stem(&file.path), source.count());
                (0..count)
                    .into_par_iter()
                    .try_for_each_init(Cache::new, |cache, page| {
                        progress.check()?;
                        let picture = source.draw(page, *dpi as f32 / 72.0, cache);
                        let picture = picture.map_err(|e| blame(file, e))?.into();
                        let bytes = match format {
                            Format::Jpg => encode_jpg(&picture, images::GOOD_QUALITY, None)?,
                            Format::Png => images::encode_png(&picture, None)?,
                        };
                        let name = if count == 1 {
                            name.clone()
                        } else {
                            numbered(&name, "page", page, count)
                        };
                        output.save(&name, format.ending(), &bytes)?;
                        progress.step();
                        Ok::<(), String>(())
                    })?;
            }
            Ok(())
        }
        Task::ImagesToPdf(paper, border) => {
            progress.expect(files.len() + 1);
            let pack = |file: &Input| {
                progress.check()?;
                progress.step();
                pack(file)
            };
            let pictures = files
                .par_iter()
                .map(pack)
                .collect::<Result<Vec<Picture>>>()?;
            let mut builder = Builder::new();
            for picture in pictures {
                builder.add_picture(picture, *paper, *border);
            }
            output.save(&name_of_first, "pdf", &builder.finish()?)
        }
        Task::ConvertImages(format) => {
            progress.expect(files.len());
            let (same, others): (Vec<_>, Vec<_>) =
                files.iter().partition(|file| format.matches(&file.path));
            if !same.is_empty() {
                let kind = format.ending().to_uppercase();
                let what = match same.as_slice() {
                    [file] => format!("{} is already a {kind}.", file_name(&file.path)),
                    _ => format!("{} images are already {kind}.", same.len()),
                };
                outcome.notes.push(what);
            }
            others.into_par_iter().try_for_each(|file| {
                progress.check()?;
                let convert = || decode(&read(&file.path)?)?.upright().encode(*format);
                let bytes = convert().map_err(|e| blame(file, e))?;
                output.save(&stem(&file.path), format.ending(), &bytes)?;
                progress.step();
                Ok(())
            })
        }
    };
    // Broken files can surprise the libraries that read them.
    let result = catch_unwind(AssertUnwindSafe(|| WORKERS.install(work)))
        .unwrap_or_else(|_| Err("Something in these files could not be read.".to_owned()))
        .and_then(|()| progress.check());
    match result {
        Ok(()) => {
            outcome.files = output.finish();
            let makes_pdfs = matches!(
                task,
                Task::Edit { .. }
                    | Task::Merge
                    | Task::Split(_)
                    | Task::TakeOut(_)
                    | Task::Compress(_)
            );
            if makes_pdfs
                && !outcome.files.is_empty()
                && files.iter().any(|f| !f.password.is_empty())
            {
                let note = "What you saved opens without a password.";
                outcome.notes.push(note.to_owned());
            }
            Ok(outcome)
        }
        Err(error) => {
            output.undo();
            Err(error)
        }
    }
}

/// Pages as they are, from the first file.
fn untouched(pages: impl Iterator<Item = usize>) -> Vec<PageEdit> {
    let edit = |page| PageEdit {
        page,
        ..PageEdit::default()
    };
    pages.map(edit).collect()
}

/// Makes one or more PDFs out of pages. `names` has the way to split them with the name of the
/// parts, and the name for everything in one PDF. Returns the size before and after compressing.
fn build(
    sources: &[(lopdf::Document, String)],
    pages: &[PageEdit],
    names: (Option<(&Split, &str)>, &str),
    level: Option<Level>,
    output: &mut Output,
    progress: &Progress,
) -> Result<(u64, u64)> {
    let make = |name: &str, output: &Output, pages: &[PageEdit]| {
        progress.check()?;
        let mut builder = Builder::new();
        builder.add_pages(sources, pages)?;
        let mut doc = builder.build()?;
        let (before, bytes) = match level {
            Some(level) => (pdf::saved_size(&mut doc), compress(doc, level, progress)?),
            None => (0, pdf::save(doc)?),
        };
        output.save(name, "pdf", &bytes)?;
        progress.step();
        Ok((before, bytes.len() as u64))
    };
    let (split, whole) = names;
    let parts = split.map(|(split, name)| (split, name, split.parts(pages.len())));
    let Some((split, name, parts)) = parts else {
        progress.expect(1);
        return make(whole, output, pages);
    };
    let what = match split {
        Split::EveryPage => "page",
        Split::At(_) => "part",
    };
    progress.expect(parts.len());
    *output = Output::in_new_folder(&output.folder, &format!("{name} {what}s"))?;
    let output = &*output;
    let count = parts.len();
    parts
        .into_par_iter()
        .enumerate()
        .map(|(i, part)| make(&numbered(name, what, i, count), output, &pages[part]))
        .try_reduce(|| (0, 0), |a, b| Ok((a.0 + b.0, a.1 + b.1)))
}

fn merge(files: &[Input], name: &str, output: &Output, progress: &Progress) -> Result<()> {
    progress.expect(files.len() + 1);
    let is_image = |file: &Input| Kind::of(&file.path) == Some(Kind::Image);
    let pictures = files.par_iter().map(|file| {
        progress.check()?;
        is_image(file).then(|| pack(file)).transpose()
    });
    let pictures = pictures.collect::<Result<Vec<Option<Picture>>>>()?;
    // Images get pages like those of the first PDF.
    let first = files.iter().position(|file| !is_image(file));
    let mut opened = first.map(|i| open(&files[i])).transpose()?;
    let page = opened
        .as_ref()
        .and_then(|doc| Some((doc, doc.page_iter().next()?)));
    let paper = page.map_or(Paper::A4, |(doc, page)| {
        Paper::like(pdf::area(doc, page).size())
    });

    let mut builder = Builder::new();
    for (i, (file, picture)) in files.iter().zip(pictures).enumerate() {
        progress.check()?;
        let title = stem(&file.path);
        match picture {
            Some(picture) => builder.add_picture_file(picture, paper, &title),
            None => {
                let source = opened.take_if(|_| first == Some(i));
                builder.add_file(&source.map_or_else(|| open(file), Ok)?, &title);
            }
        }
        progress.step();
    }
    output.save(&format!("{name} merged"), "pdf", &builder.finish()?)
}

/// Opens files, together with their names.
fn open_all(files: &[&Input], progress: &Progress) -> Result<Vec<(lopdf::Document, String)>> {
    progress.expect(files.len());
    let open = |file: &&Input| {
        progress.check()?;
        let source = (open(file)?, stem(&file.path));
        progress.step();
        Ok(source)
    };
    files.iter().map(open).collect()
}

fn open(file: &Input) -> Result<lopdf::Document> {
    let doc = match &file.pdf {
        Some(bytes) => pdf::read(bytes, &file.password),
        None => pdf::open(&file.path, &file.password),
    };
    doc.map_err(|error| blame(file, error))
}

fn pack(file: &Input) -> Result<Picture> {
    let picture = read(&file.path).and_then(|bytes| Picture::pack(&bytes));
    picture.map_err(|error| blame(file, error))
}

fn blame(file: &Input, error: String) -> String {
    format!("{}: {error}", file_name(&file.path))
}

/// "report page 007", with as many digits as the last page needs, so that names sort well.
fn numbered(name: &str, what: &str, index: usize, count: usize) -> String {
    let digits = count.to_string().len();
    format!("{name} {what} {:0digits$}", index + 1)
}

/// "page 4", "pages 1-3, 5", or "selected pages" if that gets too long for a file name.
fn pages_label(pages: &[usize]) -> String {
    let list = list_pages(pages);
    match pages.len() {
        1 => format!("page {list}"),
        _ if list.len() <= 40 => format!("pages {list}"),
        _ => "selected pages".to_owned(),
    }
}

/// Page numbers as people write them. `[0, 1, 2, 4]` becomes "1-3, 5".
pub fn list_pages(pages: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &page in pages {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == page => *end = page,
            _ => runs.push((page, page)),
        }
    }
    let runs: Vec<String> = runs
        .into_iter()
        .map(|(a, b)| {
            if a == b {
                format!("{}", a + 1)
            } else {
                format!("{}-{}", a + 1, b + 1)
            }
        })
        .collect();
    runs.join(", ")
}

/// Reads "1-3, 5" as `[0, 1, 2, 4]`, in the order of the document.
pub fn parse_pages(text: &str, count: usize) -> Result<Vec<usize>> {
    let mut pages = std::collections::BTreeSet::new();
    let parts = text
        .split([',', ';', '\u{ff0c}', '\u{3001}'])
        .map(str::trim);
    for part in parts.filter(|part| !part.is_empty()) {
        let number = |text: &str| -> Result<usize> {
            let n: usize = text
                .trim()
                .parse()
                .map_err(|_| format!("\"{part}\" is not a page. Write pages like 1-3, 5"))?;
            if n == 0 || n > count {
                return Err(match count {
                    1 => "This PDF has only 1 page".to_owned(),
                    _ => format!("There is no page {n}. This PDF has {count} pages"),
                });
            }
            Ok(n - 1)
        };
        match part.split_once(['-', '\u{2013}']) {
            Some((from, to)) => {
                let (from, to) = (number(from)?, number(to)?);
                pages.extend(from.min(to)..=from.max(to));
            }
            None => {
                pages.insert(number(part)?);
            }
        }
    }
    Ok(pages.into_iter().collect())
}

/// A job that runs in the background.
pub struct Running {
    pub progress: Arc<Progress>,
    result: Receiver<Result<Outcome>>,
}

impl Running {
    pub fn start(
        task: Task,
        files: Vec<Input>,
        folder: PathBuf,
        done: impl FnOnce() + Send + 'static,
    ) -> Running {
        let progress = Arc::new(Progress::default());
        let (tx, result) = channel();
        let shared = progress.clone();
        std::thread::spawn(move || {
            let _ = tx.send(run(&task, &files, &folder, &shared));
            done();
        });
        Running { progress, result }
    }

    pub fn result(&self) -> Option<Result<Outcome>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err("The work stopped unexpectedly.".to_owned()))
            }
        }
    }

    /// Stops and waits until the unfinished files are removed.
    pub fn stop(self) {
        self.progress.cancel();
        let _ = self.result.recv();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_lists() {
        assert_eq!(list_pages(&[0, 1, 2, 4]), "1-3, 5");
        assert_eq!(list_pages(&[]), "");
        assert_eq!(parse_pages("1-3, 5", 9), Ok(vec![0, 1, 2, 4]));
        assert_eq!(parse_pages(" 5,3 - 1,, 2 ", 9), Ok(vec![0, 1, 2, 4]));
        assert_eq!(parse_pages("", 9), Ok(vec![]));
        assert_eq!(parse_pages("2\u{3001}4\u{ff0c}6", 9), Ok(vec![1, 3, 5]));
        assert!(parse_pages("10", 9).unwrap_err().contains("no page 10"));
        assert!(parse_pages("0", 9).is_err());
        assert!(parse_pages("1-", 9).is_err());
        assert!(parse_pages("two", 9).unwrap_err().contains("\"two\""));
    }

    #[test]
    fn parts_of_a_split() {
        assert_eq!(Split::EveryPage.parts(3), [0..1, 1..2, 2..3]);
        assert_eq!(Split::At(vec![7, 0, 2, 2]).parts(5), [0..2, 2..5]);
        assert_eq!(Split::At(vec![]).parts(5).len(), 1);
    }

    #[test]
    fn page_labels() {
        assert_eq!(numbered("a", "page", 6, 120), "a page 007");
        assert_eq!(pages_label(&[3]), "page 4");
        assert_eq!(pages_label(&[0, 1, 2, 4]), "pages 1-3, 5");
        let odd: Vec<usize> = (0..60).step_by(2).collect();
        assert_eq!(pages_label(&odd), "selected pages");
    }
}
