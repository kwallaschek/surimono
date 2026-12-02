//! The `surimono` command-line interface.
//!
//! ```text
//! surimono render <in.html> -o <out.html> --font <file>... [options]
//! ```
//!
//! `-` reads standard input or writes standard output. Exit codes are typed;
//! see [`Exit`] and `surimono --help`.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use surimono::{
    Error, ErrorPolicy, LayoutQueries, Limits, Options, PageReport, Renderer,
    ResourceFailureReason, ResourceKind, ResourceLoader, SettleReason, TextMode,
};

const HELP: &str = "\
surimono: run a document's JavaScript without a browser, so browserless
HTML-to-PDF engines can print it. Renders chart islands, and with --scripts
the document's own scripts too.

Usage:
  surimono render <in.html> -o <out.html> --font <file>... [options]
  surimono --help | --version

  <in.html> and <out.html> may be - for standard input and output.
  -o defaults to standard output. The input is read as UTF-8 (a leading
  byte order mark is allowed) whatever a <meta charset> in it says, and the
  output is UTF-8; convert input in another encoding first (iconv -f
  SHIFT_JIS -t UTF-8). With --scripts the output has no byte order mark,
  whatever the input had; without it, the input's is kept. Serve or open
  the output as UTF-8, as the page itself is served.

Options:
  --font <file>            Required, at least one: a font for measuring and
                           outlining text (TTF, OTF or TTC). Repeat it; pass the
                           fonts your PDF engine prints with. System fonts are
                           never used.
  --memory-mb <n>          JavaScript heap per island (default 64)
  --time-ms <n>            Time per island (default 2000)
  --stack-kb <n>           JavaScript stack per island (default 512)
  --output-mb <n>          With --scripts: most HTML a page may give back, and
                           text it may hold (default 64)
  --seed <n>               Seed for Math.random (default 0)
  --now-ms <n>             What Date.now() returns, ms since 1970 (default
                           1767225600000, 2026-01-01T00:00:00Z)
  --utc-offset-minutes <n> Local time for scripts, e.g. 540 for Japan (default 0)
  --error-policy <p>       fail (default): stop at the first failed island;
                           placeholder: leave an empty, sized div instead
  --text <mode>            outlines (default): chart text becomes glyph outlines
                           in your fonts, so any PDF engine prints what was
                           measured; keep: leave <text> (needs an engine that
                           sets inline SVG text in your fonts)
  --bundle <name>=<file>   Add a renderer from your own JavaScript bundle: a
                           script defining a global function entry(specJson,
                           ctx) that returns SVG. Islands use it with
                           data-renderer=\"<name>\". Repeat it for more.
  --bundle <name>:<fn>=<file>
                           The same, calling the global function <fn>
  --renderers <a,b,...>    Enable only these renderers (built-in or bundles;
                           default: all); empty names are ignored
  --max-islands <n>        Most islands one document may have (default 1000)
  --pool-size <n>          JavaScript runtimes kept (default: CPUs, at most 4)
  --scripts                Run the document's own scripts first, as a page, until
                           it settles, under the limits above (one set for the
                           page). The output is the document serialized, without
                           <noscript>. No network and no files: see --resource.
                           Script errors and resources the page didn't get go to
                           standard error and don't fail the render
  --keep-scripts           With --scripts: leave <script> elements in the output
                           (default: remove all but island markers)
  --no-printer-safe        With --scripts: write the page's DOM as it is. By
                           default the output is printer-safe: where a browser
                           prints it the same, it is written in a form fulgur
                           prints right too (print media rules, the size of a
                           block <svg>, the colour of a one-sided border, a
                           newline ending a <pre>). It is for printing: on
                           screen it shows the page's print rules
  --layout-queries <p>     With --scripts, what getBoundingClientRect, offsetWidth
                           and the like give, as nothing is laid out: zeros
                           (default), or throw: the first one fails the render
  --resource <url>=<file>  With --scripts: <script src=\"<url>\">,
                           <iframe src=\"<url>\"> or a stylesheet's
                           <link href=\"<url>\">, with the URL as written, loads
                           this file, read once at the start. Only these load.
                           An @import loads with its URL resolved against
                           the sheet that names it (\"css/a.css\" importing
                           \"b.css\" asks for \"css/b.css\"), and after a
                           <base href> a stylesheet's URL is resolved against
                           it (<base href=\"sub/\"> then \"a.css\" asks for
                           \"sub/a.css\"). Repeat it for more.

  The output file is written only after the render succeeded, through a
  temporary file renamed into place, so it is either complete or untouched.
  It keeps an existing file's permissions; if it is a symbolic link, the
  file it points to is replaced. Because the file is replaced rather than
  rewritten, a read-only output is replaced too (the directory must be
  writable), and the new file belongs to the user running surimono. An
  output that exists and isn't a regular file or a directory (a device such
  as /dev/null, a FIFO or a socket) is written in place, never replaced; a
  FIFO waits for its reader.

Exit codes:
  0  success
  1  an island failed (invalid marker, unknown renderer, script error, unusable
     SVG), the document has more islands than --max-islands, the document
     couldn't be rewritten, a page couldn't run, or it asked for layout under
     --layout-queries throw
  2  usage error: unknown option or bad value
  3  a script hit a limit (memory, time, stack), or a page a limit of the DOM
  4  invalid configuration: no font, a font or bundle that can't be used, limits
     out of range
  5  a file couldn't be read or written
";

/// What the process exits with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    Ok = 0,
    Island = 1,
    Usage = 2,
    Limit = 3,
    Config = 4,
    Io = 5,
}

/// A failure, with the exit code it maps to.
#[derive(Debug)]
struct Failure {
    exit: Exit,
    message: String,
}

impl Failure {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            exit: Exit::Usage,
            message: format!("{}\n(see surimono --help)", message.into()),
        }
    }

    fn io(what: &str, e: &io::Error) -> Self {
        Self {
            exit: Exit::Io,
            message: format!("{what}: {e}"),
        }
    }

    /// An input that couldn't be read, or isn't UTF-8, which is all the CLI
    /// reads (DECISIONS 2026-11-16, Q-PKG-10).
    fn input(what: &str, e: &io::Error) -> Self {
        if e.kind() == io::ErrorKind::InvalidData {
            return Self {
                exit: Exit::Io,
                message: format!(
                    "{what}: not UTF-8; surimono reads HTML as UTF-8 whatever its \
                     <meta charset> says: convert it first (iconv -f SHIFT_JIS -t UTF-8)"
                ),
            };
        }
        Self::io(what, e)
    }

    fn from_error(e: &Error) -> Self {
        let exit = match e {
            Error::MemoryLimit { .. }
            | Error::TimeLimit { .. }
            | Error::StackOverflow { .. }
            | Error::PageMemoryLimit
            | Error::PageTimeLimit
            | Error::PageStackOverflow
            | Error::PageDomLimit { .. } => Exit::Limit,
            Error::Font { .. } | Error::Bundle { .. } | Error::InvalidOptions(_) => Exit::Config,
            _ => Exit::Island,
        };
        Self {
            exit,
            message: format!("{e} [{}]", e.kind()),
        }
    }
}

/// A `--bundle` argument: renderer name, entry function, script file.
#[derive(Debug, PartialEq, Eq)]
struct BundleArg {
    name: String,
    entry: String,
    path: PathBuf,
}

/// A `--resource` argument: the URL as the page writes it, and its file.
#[derive(Debug, PartialEq, Eq)]
struct ResourceArg {
    url: String,
    path: PathBuf,
}

/// The parsed `render` command.
#[derive(Debug, Default)]
struct RenderArgs {
    input: Option<String>,
    output: Option<String>,
    fonts: Vec<PathBuf>,
    limits: Limits,
    seed: u64,
    now_ms: Option<i64>,
    utc_offset_minutes: i32,
    policy: ErrorPolicy,
    text: TextMode,
    bundles: Vec<BundleArg>,
    renderers: Option<Vec<String>>,
    max_islands: Option<usize>,
    pool_size: Option<usize>,
    scripts: bool,
    keep_scripts: bool,
    no_printer_safe: bool,
    layout_queries: Option<LayoutQueries>,
    resources: Vec<ResourceArg>,
}

enum Command {
    Help,
    Version,
    Render(Box<RenderArgs>),
}

fn parse(args: Vec<OsString>) -> Result<Command, Failure> {
    let mut args = args.into_iter().map(|a| {
        a.into_string()
            .map_err(|a| Failure::usage(format!("argument {a:?} is not valid UTF-8")))
    });
    let first = match args.next().transpose()? {
        None => return Err(Failure::usage("no command given")),
        Some(a) => a,
    };
    match first.as_str() {
        "-h" | "--help" | "help" => return Ok(Command::Help),
        "-V" | "--version" => return Ok(Command::Version),
        "render" => {}
        other => return Err(Failure::usage(format!("unknown command {other:?}"))),
    }
    let mut r = RenderArgs::default();
    let mut only_positional = false;
    while let Some(arg) = args.next().transpose()? {
        if only_positional || arg == "-" || !arg.starts_with('-') {
            if r.input.replace(arg.clone()).is_some() {
                return Err(Failure::usage(format!("unexpected argument {arg:?}")));
            }
            continue;
        }
        if arg == "--" {
            only_positional = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Ok(Command::Help);
        }
        // --flag value or --flag=value.
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            _ => (arg.clone(), None),
        };
        let mut value = || -> Result<String, Failure> {
            match inline.clone() {
                Some(v) => Ok(v),
                None => args
                    .next()
                    .transpose()?
                    .ok_or_else(|| Failure::usage(format!("{flag} needs a value"))),
            }
        };
        match flag.as_str() {
            "-o" | "--output" => r.output = Some(value()?),
            "--font" => r.fonts.push(PathBuf::from(value()?)),
            "--memory-mb" => {
                r.limits.memory_bytes = mib(number::<usize>(&flag, &value()?)?, &flag)?;
            }
            "--time-ms" => {
                r.limits.time = Duration::from_millis(number(&flag, &value()?)?);
            }
            "--output-mb" => {
                r.limits.output_bytes = mib(number::<usize>(&flag, &value()?)?, &flag)?;
            }
            "--stack-kb" => {
                let kb: usize = number(&flag, &value()?)?;
                r.limits.stack_bytes = kb
                    .checked_mul(1024)
                    .ok_or_else(|| Failure::usage(format!("{flag} is too large")))?;
            }
            "--seed" => r.seed = number(&flag, &value()?)?,
            "--now-ms" => r.now_ms = Some(number(&flag, &value()?)?),
            "--utc-offset-minutes" => r.utc_offset_minutes = number(&flag, &value()?)?,
            "--error-policy" => {
                r.policy = match value()?.as_str() {
                    "fail" => ErrorPolicy::Fail,
                    "placeholder" => ErrorPolicy::Placeholder,
                    other => {
                        return Err(Failure::usage(format!(
                            "--error-policy must be fail or placeholder, got {other:?}"
                        )));
                    }
                }
            }
            "--text" => {
                r.text = match value()?.as_str() {
                    "outlines" => TextMode::Outlines,
                    "keep" => TextMode::Keep,
                    other => {
                        return Err(Failure::usage(format!(
                            "--text must be outlines or keep, got {other:?}"
                        )));
                    }
                }
            }
            "--bundle" => r.bundles.push(bundle_arg(&value()?)?),
            "--renderers" => {
                let list = value()?;
                let names: Vec<String> = list
                    .split(',')
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned)
                    .collect();
                if names.is_empty() {
                    return Err(Failure::usage(
                        "--renderers needs at least one name, e.g. --renderers echarts,mine",
                    ));
                }
                r.renderers = Some(names);
            }
            "--max-islands" => r.max_islands = Some(number(&flag, &value()?)?),
            "--pool-size" => r.pool_size = Some(number(&flag, &value()?)?),
            "--scripts" | "--keep-scripts" | "--no-printer-safe" => {
                if inline.is_some() {
                    return Err(Failure::usage(format!("{flag} takes no value")));
                }
                match flag.as_str() {
                    "--scripts" => r.scripts = true,
                    "--keep-scripts" => r.keep_scripts = true,
                    _ => r.no_printer_safe = true,
                }
            }
            "--layout-queries" => {
                r.layout_queries = Some(match value()?.as_str() {
                    "zeros" => LayoutQueries::Zeros,
                    "throw" => LayoutQueries::Throw,
                    other => {
                        return Err(Failure::usage(format!(
                            "--layout-queries must be zeros or throw, got {other:?}"
                        )));
                    }
                });
            }
            "--resource" => r.resources.push(resource_arg(&value()?)?),
            other => return Err(Failure::usage(format!("unknown option {other:?}"))),
        }
    }
    if r.input.is_none() {
        return Err(Failure::usage(
            "render needs an input file (or - for stdin)",
        ));
    }
    let page_only = r.keep_scripts
        || r.no_printer_safe
        || r.layout_queries.is_some()
        || !r.resources.is_empty();
    if !r.scripts && page_only {
        return Err(Failure::usage(
            "--keep-scripts, --no-printer-safe, --layout-queries and --resource need --scripts",
        ));
    }
    Ok(Command::Render(Box::new(r)))
}

/// `<url>=<file>`, split at the last `=`, as a URL's query can have one.
fn resource_arg(value: &str) -> Result<ResourceArg, Failure> {
    match value.rsplit_once('=') {
        Some((url, path)) if !url.is_empty() && !path.is_empty() => Ok(ResourceArg {
            url: url.to_owned(),
            path: PathBuf::from(path),
        }),
        _ => Err(Failure::usage(format!(
            "--resource needs <url>=<file>, got {value:?}"
        ))),
    }
}

/// `<name>=<file>` or `<name>:<entry>=<file>`.
fn bundle_arg(value: &str) -> Result<BundleArg, Failure> {
    let Some((head, path)) = value.split_once('=') else {
        return Err(Failure::usage(format!(
            "--bundle needs <name>=<file> or <name>:<function>=<file>, got {value:?}"
        )));
    };
    let (name, entry) = head.split_once(':').unwrap_or((head, "entry"));
    if name.is_empty() || entry.is_empty() || path.is_empty() {
        return Err(Failure::usage(format!(
            "--bundle needs <name>=<file> or <name>:<function>=<file>, got {value:?}"
        )));
    }
    Ok(BundleArg {
        name: name.to_owned(),
        entry: entry.to_owned(),
        path: PathBuf::from(path),
    })
}

fn number<T: std::str::FromStr>(flag: &str, value: &str) -> Result<T, Failure> {
    value
        .parse()
        .map_err(|_| Failure::usage(format!("{flag} needs a whole number, got {value:?}")))
}

fn mib(n: usize, flag: &str) -> Result<usize, Failure> {
    n.checked_mul(1024 * 1024)
        .ok_or_else(|| Failure::usage(format!("{flag} is too large")))
}

fn render(args: &RenderArgs) -> Result<(), Failure> {
    let mut options = Options::new()
        .limits(args.limits)
        .seed(args.seed)
        .utc_offset_minutes(args.utc_offset_minutes)
        .error_policy(args.policy)
        .text_mode(args.text);
    if let Some(ms) = args.now_ms {
        options = options.now_ms(ms);
    }
    for path in &args.fonts {
        let bytes = fs::read(path).map_err(|e| Failure::io(&path.display().to_string(), &e))?;
        options = options.font(bytes);
    }
    for b in &args.bundles {
        let source = fs::read_to_string(&b.path)
            .map_err(|e| Failure::io(&b.path.display().to_string(), &e))?;
        options = options.bundle(&b.name, source, &b.entry);
    }
    if let Some(names) = &args.renderers {
        options = options.renderers(names);
    }
    if let Some(max) = args.max_islands {
        options = options.max_islands(max);
    }
    if let Some(size) = args.pool_size {
        options = options.pool_size(size);
    }
    if let Some(queries) = args.layout_queries {
        options = options.layout_queries(queries);
    }
    if args.scripts {
        let mut files = Vec::with_capacity(args.resources.len());
        for r in &args.resources {
            let bytes =
                fs::read(&r.path).map_err(|e| Failure::io(&r.path.display().to_string(), &e))?;
            files.push((r.url.clone(), bytes));
        }
        options = options
            .keep_scripts(args.keep_scripts)
            .printer_safe(!args.no_printer_safe);
        if !files.is_empty() {
            options = options.resource_loader(ResourceLoader::from_map(files));
        }
    }
    let input = match args.input.as_deref() {
        None | Some("-") => {
            let mut s = String::new();
            io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| Failure::input("standard input", &e))?;
            s
        }
        Some(path) => fs::read_to_string(path).map_err(|e| Failure::input(path, &e))?,
    };
    let renderer = Renderer::new(options).map_err(|e| Failure::from_error(&e))?;
    let output = if args.scripts {
        let page = renderer
            .render_page(&input)
            .map_err(|e| Failure::from_error(&e))?;
        warn(&page.report);
        page.html
    } else {
        renderer
            .render_islands(&input)
            .map_err(|e| Failure::from_error(&e))?
    };
    // Written only after the render succeeded, so a failure leaves no file.
    match args.output.as_deref() {
        None | Some("-") => {
            let mut out = io::stdout().lock();
            out.write_all(output.as_bytes())
                .and_then(|()| out.flush())
                .map_err(|e| Failure::io("standard output", &e))
        }
        Some(path) => {
            write_output(Path::new(path), output.as_bytes()).map_err(|e| Failure::io(path, &e))
        }
    }
}

/// Tells standard error what didn't go well in a page that still rendered.
fn warn(report: &PageReport) {
    // Page-controlled text: escaped, so a page can't write control characters
    // or fake log lines.
    for message in &report.errors {
        eprintln!("surimono: warning: script error: {message:?}");
    }
    if report.uncaught > report.errors.len() as u64 {
        eprintln!(
            "surimono: warning: {} script errors in all",
            report.uncaught
        );
    }
    for message in &report.rejections {
        eprintln!("surimono: warning: unhandled rejection: {message:?}");
    }
    if report.unhandled_rejections > report.rejections.len() as u64 {
        eprintln!(
            "surimono: warning: {} unhandled rejections in all",
            report.unhandled_rejections
        );
    }
    for failed in &report.failed {
        // A sheet the time limit kept out of the page may have loaded.
        let what = match failed.reason {
            ResourceFailureReason::PageTimeLimit => "not written into the page",
            ResourceFailureReason::UrlsNotRebased | ResourceFailureReason::LeftAsWritten(_) => {
                "left as a link"
            }
            // Past the memory limit a style sheet may have loaded and not
            // fit being written in (Q-PKG-13); the report doesn't say which.
            ResourceFailureReason::TooLarge if failed.kind == ResourceKind::Stylesheet => {
                "not loaded or not written into the page"
            }
            _ => "not loaded",
        };
        eprintln!(
            "surimono: warning: {:?} {:?} {what}: {:?}",
            failed.kind,
            failed.url,
            failed.reason.to_string()
        );
    }
    if report.failed_count > report.failed.len() as u64 {
        eprintln!(
            "surimono: warning: {} resources not loaded or not written in, in all",
            report.failed_count
        );
    }
    match report.settled {
        SettleReason::TaskLimit => {
            eprintln!("surimono: warning: the page stopped at its limit of tasks");
        }
        SettleReason::VirtualBudget => {
            eprintln!("surimono: warning: timers were left after 10 s of virtual time");
        }
        _ => {}
    }
}

/// Writes the output to `path`, the file `-o` names.
///
/// A symbolic link is followed, so what it points to is written and the link
/// stays, as with shell redirection; a dangling link is replaced by the file.
/// A regular file, or a path that doesn't exist yet, is written by
/// [`write_atomically`]. Anything else that exists and isn't a directory (a
/// device such as `/dev/null`, a FIFO or a socket) is written in place by
/// [`write_in_place`] and never replaced: renaming over `/dev/null` as root
/// turns it into a regular file and breaks the machine (P2-PKG-15). A
/// directory stays an error.
fn write_output(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let resolved;
    let path = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => match fs::canonicalize(path) {
            Ok(target) => {
                resolved = target;
                resolved.as_path()
            }
            Err(_) => path,
        },
        _ => path,
    };
    if let Ok(m) = fs::metadata(path) {
        let node = Node::of(m.file_type());
        if node.written_in_place()
            && let Some(written) = write_in_place(path, node, bytes)
        {
            return written;
        }
    }
    // Racy, and accepted: a device, FIFO or socket created at `path` after
    // the look above is still renamed over. Closing that window needs a
    // rename that refuses to replace a non-file, which no platform offers;
    // and whoever can create such a node in that directory can replace the
    // node themselves.
    write_atomically(path, bytes)
}

/// What an existing output path is, as far as writing it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
enum Node {
    Regular,
    Directory,
    CharDevice,
    BlockDevice,
    Fifo,
    Socket,
    Other,
}

impl Node {
    /// The kind of `file_type`, which comes from metadata that followed
    /// symbolic links, so it is never a link.
    fn of(file_type: fs::FileType) -> Node {
        if file_type.is_file() {
            return Node::Regular;
        }
        if file_type.is_dir() {
            return Node::Directory;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            if file_type.is_char_device() {
                return Node::CharDevice;
            }
            if file_type.is_block_device() {
                return Node::BlockDevice;
            }
            if file_type.is_fifo() {
                return Node::Fifo;
            }
            if file_type.is_socket() {
                return Node::Socket;
            }
        }
        Node::Other
    }

    /// Whether the output is written into this node as it is, rather than
    /// through a temporary file renamed over it. A directory isn't: the
    /// rename fails on it, which is the error the caller should see.
    fn written_in_place(self) -> bool {
        !matches!(self, Node::Regular | Node::Directory)
    }
}

/// Writes `bytes` into the existing non-file `path` (a device, FIFO or
/// socket) as shell redirection would: no temporary file, no rename, no
/// truncation (which means nothing for these). A FIFO waits for its reader;
/// a socket is connected to as a stream and written.
///
/// The kind was seen by a look at `path` before opening it; the opened
/// handle's own metadata decides. It is opened without creating or
/// truncating, so if a regular file took the node's place in between,
/// opening it changed nothing, and `None` sends the caller back to the
/// atomic rename. A directory in between can't be opened for writing and
/// fails, as a directory should.
fn write_in_place(path: &Path, node: Node, bytes: &[u8]) -> Option<io::Result<()>> {
    #[cfg(unix)]
    if node == Node::Socket {
        // A socket can't be open()ed; a stream socket is connected to. A
        // regular file in its place fails to connect rather than being
        // written, which is safe.
        return Some(
            std::os::unix::net::UnixStream::connect(path).and_then(|mut s| s.write_all(bytes)),
        );
    }
    let _ = node;
    let mut file = match fs::OpenOptions::new().write(true).open(path) {
        Ok(f) => f,
        Err(e) => return Some(Err(e)),
    };
    let opened = match file.metadata() {
        Ok(m) => Node::of(m.file_type()),
        Err(e) => return Some(Err(e)),
    };
    if !opened.written_in_place() {
        return None;
    }
    let written = file.write_all(bytes).and_then(|()| file.flush());
    if written.is_ok() && opened == Node::BlockDevice {
        // Best effort, as for the rename's directory sync.
        let _ = file.sync_all();
    }
    Some(written)
}

/// Writes `bytes` to the regular or missing file `path` (links already
/// followed by [`write_output`]) through a temporary file in the same
/// directory, synced and then renamed over `path`, so `path` ends up either
/// complete or as it was (a full disk or a quota leaves no truncated file).
/// The temporary file is removed on any failure.
///
/// An existing file keeps its permissions. The directory is synced after
/// the rename where the platform allows it.
///
/// Because `path` is replaced by a rename, not opened for writing, a
/// read-only file is replaced too (only the directory's permissions matter),
/// and the new file is owned by the running user, not the old file's owner.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))?;
    let mut attempt = 0u32;
    let (tmp, mut file) = loop {
        let mut tmp_name = OsString::from(".");
        tmp_name.push(name);
        tmp_name.push(format!(".surimono-{}-{attempt}.tmp", std::process::id()));
        let tmp = dir.join(tmp_name);
        match fs::File::create_new(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
            Err(e) => return Err(e),
        }
    };
    let written = file
        .write_all(bytes)
        .and_then(|()| match fs::metadata(path) {
            Ok(old) => file.set_permissions(old.permissions()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        })
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            fs::rename(&tmp, path)
        });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return written;
    }
    // Make the rename itself durable (best effort: not every platform can
    // open a directory).
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

fn main() -> ExitCode {
    let outcome = parse(std::env::args_os().skip(1).collect()).and_then(|command| match command {
        Command::Help => {
            print!("{HELP}");
            Ok(())
        }
        Command::Version => {
            println!("surimono {}", surimono::VERSION);
            Ok(())
        }
        Command::Render(args) => render(&args),
    });
    match outcome {
        Ok(()) => ExitCode::from(Exit::Ok as u8),
        Err(f) => {
            eprintln!("surimono: error: {}", f.message);
            ExitCode::from(f.exit as u8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn render_args(list: &[&str]) -> RenderArgs {
        match parse(args(list)) {
            Ok(Command::Render(r)) => *r,
            Ok(_) => panic!("not a render command"),
            Err(f) => panic!("{}", f.message),
        }
    }

    #[test]
    fn parses_every_option() {
        let r = render_args(&[
            "render",
            "in.html",
            "-o",
            "out.html",
            "--font",
            "a.ttf",
            "--font=b.otf",
            "--memory-mb",
            "8",
            "--time-ms=500",
            "--output-mb=2",
            "--stack-kb",
            "256",
            "--seed",
            "7",
            "--now-ms",
            "-5",
            "--utc-offset-minutes",
            "540",
            "--error-policy",
            "placeholder",
            "--text",
            "keep",
            "--bundle",
            "mine=a.js",
            "--bundle=other:draw=b/c.js",
            "--renderers",
            "echarts, mine",
            "--max-islands",
            "20",
            "--pool-size=2",
            "--scripts",
            "--keep-scripts",
            "--no-printer-safe",
            "--layout-queries=throw",
            "--resource",
            "js/a.js?v=1=lib/a.js",
        ]);
        assert_eq!(r.input.as_deref(), Some("in.html"));
        assert_eq!(r.output.as_deref(), Some("out.html"));
        assert_eq!(
            r.fonts,
            vec![PathBuf::from("a.ttf"), PathBuf::from("b.otf")]
        );
        assert_eq!(r.limits.memory_bytes, 8 * 1024 * 1024);
        assert_eq!(r.limits.time, Duration::from_millis(500));
        assert_eq!(r.limits.output_bytes, 2 * 1024 * 1024);
        assert_eq!(r.limits.stack_bytes, 256 * 1024);
        assert_eq!((r.seed, r.now_ms, r.utc_offset_minutes), (7, Some(-5), 540));
        assert_eq!(r.policy, ErrorPolicy::Placeholder);
        assert_eq!(r.text, TextMode::Keep);
        assert_eq!(
            r.bundles,
            vec![
                BundleArg {
                    name: "mine".into(),
                    entry: "entry".into(),
                    path: PathBuf::from("a.js")
                },
                BundleArg {
                    name: "other".into(),
                    entry: "draw".into(),
                    path: PathBuf::from("b/c.js")
                },
            ]
        );
        assert_eq!(
            r.renderers,
            Some(vec!["echarts".to_owned(), "mine".to_owned()])
        );
        assert_eq!((r.max_islands, r.pool_size), (Some(20), Some(2)));
        assert!(r.scripts && r.keep_scripts && r.no_printer_safe);
        assert_eq!(r.layout_queries, Some(LayoutQueries::Throw));
        assert_eq!(
            r.resources,
            vec![ResourceArg {
                url: "js/a.js?v=1".into(),
                path: PathBuf::from("lib/a.js")
            }]
        );
    }

    #[test]
    fn dash_and_defaults() {
        let r = render_args(&["render", "-"]);
        assert_eq!(r.input.as_deref(), Some("-"));
        assert_eq!(r.output, None);
        assert_eq!(r.limits, Limits::default());
        assert_eq!(r.policy, ErrorPolicy::Fail);
        assert!(!r.scripts && !r.no_printer_safe);
        let r = render_args(&["render", "--", "-o"]);
        assert_eq!(r.input.as_deref(), Some("-o"));
    }

    #[test]
    fn usage_errors() {
        for bad in [
            &[][..],
            &["draw"],
            &["render"],
            &["render", "a", "b"],
            &["render", "a", "--font"],
            &["render", "a", "--time-ms", "soon"],
            &["render", "a", "--memory-mb", "-1"],
            &["render", "a", "--memory-mb", "99999999999999999"],
            &["render", "a", "--error-policy", "ignore"],
            &["render", "a", "--colour"],
            &["render", "a", "--text", "pixels"],
            &["render", "a", "--bundle", "mine"],
            &["render", "a", "--bundle", "=a.js"],
            &["render", "a", "--bundle", "mine:=a.js"],
            &["render", "a", "--bundle", "mine="],
            &["render", "a", "--renderers", ","],
            &["render", "a", "--max-islands", "many"],
            &["render", "a", "--pool-size", "-2"],
            &["render", "a", "--scripts=yes"],
            &["render", "a", "--keep-scripts"],
            &["render", "a", "--no-printer-safe"],
            &["render", "a", "--scripts", "--no-printer-safe=1"],
            &["render", "a", "--layout-queries", "zeros"],
            &["render", "a", "--resource", "a.js=b.js"],
            &["render", "a", "--scripts", "--layout-queries", "guess"],
            &["render", "a", "--scripts", "--resource", "a.js"],
            &["render", "a", "--scripts", "--resource", "=a.js"],
        ] {
            match parse(args(bad)) {
                Err(f) => assert_eq!(f.exit, Exit::Usage, "{bad:?}"),
                Ok(_) => panic!("{bad:?} parsed"),
            }
        }
        assert!(matches!(parse(args(&["--help"])), Ok(Command::Help)));
        assert!(matches!(parse(args(&["render", "-h"])), Ok(Command::Help)));
        assert!(matches!(parse(args(&["-V"])), Ok(Command::Version)));
    }

    #[test]
    fn errors_map_to_exit_codes() {
        let island = || surimono::IslandRef::clone(&placeholder_ref());
        let cases = [
            (Error::TimeLimit { island: island() }, Exit::Limit),
            (Error::MemoryLimit { island: island() }, Exit::Limit),
            (Error::InvalidOptions("x".into()), Exit::Config),
            (Error::Html("x".into()), Exit::Island),
            (Error::PageTimeLimit, Exit::Limit),
            (Error::PageMemoryLimit, Exit::Limit),
            (Error::PageStackOverflow, Exit::Limit),
            (
                Error::PageDomLimit {
                    message: "x".into(),
                },
                Exit::Limit,
            ),
            (
                Error::PageLayoutQuery {
                    member: "offsetWidth".into(),
                },
                Exit::Island,
            ),
            (
                Error::PageFailed {
                    message: "x".into(),
                },
                Exit::Island,
            ),
            (Error::TooManyIslands { max: 3 }, Exit::Island),
            (
                Error::Bundle {
                    name: "b".into(),
                    message: "x".into(),
                },
                Exit::Config,
            ),
        ];
        for (e, exit) in cases {
            assert_eq!(Failure::from_error(&e).exit, exit, "{e}");
        }
        // The message names the option, not a Rust item (Options::max_islands).
        assert_eq!(
            Failure::from_error(&Error::TooManyIslands { max: 3 }).message,
            "the document has more than 3 islands (max_islands) [too-many-islands]"
        );
    }

    #[test]
    fn atomic_write_replaces_or_leaves_alone() {
        let dir = std::env::temp_dir().join(format!("surimono-cli-unit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let out = dir.join("out.html");
        fs::write(&out, "old").unwrap_or_else(|e| panic!("{e}"));
        write_output(&out, b"new").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read_to_string(&out).ok().as_deref(), Some("new"));
        // A target that can't be replaced (a directory) fails, leaves it as it
        // was and leaves no temporary file behind.
        let blocked = dir.join("blocked");
        fs::create_dir_all(blocked.join("inside")).unwrap_or_else(|e| panic!("{e}"));
        assert!(write_output(&blocked, b"x").is_err());
        assert!(blocked.join("inside").is_dir());
        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{e}"))
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_permissions_and_follows_links() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("surimono-cli-perm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let out = dir.join("out.html");
        fs::write(&out, "old").unwrap_or_else(|e| panic!("{e}"));
        fs::set_permissions(&out, fs::Permissions::from_mode(0o640))
            .unwrap_or_else(|e| panic!("{e}"));
        write_output(&out, b"new").unwrap_or_else(|e| panic!("{e}"));
        let mode = fs::metadata(&out)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o640);
        // A read-only output is replaced (rename needs only the directory),
        // as --help says, and stays read-only. Running as root (the fleet
        // machine), a 0444 file is writable anyway, so the content check alone
        // couldn't tell a rename from an in-place write; the inode check can.
        fs::set_permissions(&out, fs::Permissions::from_mode(0o444))
            .unwrap_or_else(|e| panic!("{e}"));
        let inode = || fs::metadata(&out).map(|m| m.ino()).unwrap_or(0);
        let before = inode();
        if fs::OpenOptions::new().write(true).open(&out).is_ok() {
            eprintln!(
                "note: a 0444 file is writable here (root?); the inode check \
                 shows it is replaced rather than written in place"
            );
        }
        write_output(&out, b"read-only replaced").unwrap_or_else(|e| panic!("{e}"));
        assert_ne!(inode(), before, "the read-only output was not replaced");
        assert_eq!(
            fs::read_to_string(&out).ok().as_deref(),
            Some("read-only replaced")
        );
        let mode = fs::metadata(&out)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o444);
        fs::set_permissions(&out, fs::Permissions::from_mode(0o640))
            .unwrap_or_else(|e| panic!("{e}"));
        // Through a link: the target is replaced, the link stays a link.
        let link = dir.join("link.html");
        symlink(&out, &link).unwrap_or_else(|e| panic!("{e}"));
        write_output(&link, b"via link").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read_to_string(&out).ok().as_deref(), Some("via link"));
        assert!(
            fs::symlink_metadata(&link)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_regular_file_or_a_directory_is_renamed_over() {
        // The decision for a device, tested without a device node: the
        // fleet machine must never have one written, made or replaced.
        for (node, in_place) in [
            (Node::Regular, false),
            (Node::Directory, false),
            (Node::CharDevice, true),
            (Node::BlockDevice, true),
            (Node::Fifo, true),
            (Node::Socket, true),
            (Node::Other, true),
        ] {
            assert_eq!(node.written_in_place(), in_place, "{node:?}");
        }
        let dir = std::env::temp_dir().join(format!("surimono-cli-kind-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let file = dir.join("f");
        fs::write(&file, "x").unwrap_or_else(|e| panic!("{e}"));
        let kind = |p: &Path| fs::metadata(p).map(|m| Node::of(m.file_type())).ok();
        assert_eq!(kind(&file), Some(Node::Regular));
        assert_eq!(kind(&dir), Some(Node::Directory));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_alone() {
        let dir = std::env::temp_dir().join(format!("surimono-cli-fail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let out = dir.join("out.html");
        fs::write(&out, "old").unwrap_or_else(|e| panic!("{e}"));
        // Every temporary name this process would try is taken (by a
        // directory, so even root can't write it), so no temporary file
        // can be made: the write fails and the old content stays.
        let taken: Vec<PathBuf> = (0..=100)
            .map(|n| dir.join(format!(".out.html.surimono-{}-{n}.tmp", std::process::id())))
            .collect();
        for t in &taken {
            fs::create_dir_all(t).unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(write_output(&out, b"new").is_err());
        assert_eq!(fs::read_to_string(&out).ok().as_deref(), Some("old"));
        assert!(taken.iter().all(|t| t.is_dir()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_regular_file_found_on_opening_is_left_to_the_rename() {
        // The race write_in_place closes: the path looked like a device, but
        // the opened handle is a regular file. Nothing is truncated or
        // written, and the caller goes on to the rename.
        let dir = std::env::temp_dir().join(format!("surimono-cli-race-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let out = dir.join("out.html");
        fs::write(&out, "old content").unwrap_or_else(|e| panic!("{e}"));
        assert!(write_in_place(&out, Node::CharDevice, b"new").is_none());
        assert_eq!(
            fs::read_to_string(&out).ok().as_deref(),
            Some("old content")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Makes a FIFO at `path` with the system's mkfifo (no libc dependency).
    #[cfg(unix)]
    fn mkfifo(path: &Path) {
        let status = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap_or_else(|e| panic!("mkfifo: {e}"));
        assert!(status.success(), "mkfifo {}", path.display());
    }

    #[cfg(unix)]
    fn is_fifo(path: &Path) -> bool {
        use std::os::unix::fs::FileTypeExt;
        fs::symlink_metadata(path)
            .map(|m| m.file_type().is_fifo())
            .unwrap_or(false)
    }

    /// Reads `path` to its end on another thread; the result arrives on the
    /// returned channel. If the FIFO were wrongly replaced, the reader would
    /// wait forever, so the test waits for it with a timeout.
    #[cfg(unix)]
    fn read_on_a_thread(path: &Path) -> std::sync::mpsc::Receiver<io::Result<Vec<u8>>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            let read = fs::File::open(&path).and_then(|mut f| {
                let mut got = Vec::new();
                f.read_to_end(&mut got).map(|_| got)
            });
            let _ = tx.send(read);
        });
        rx
    }

    #[cfg(unix)]
    fn received(rx: &std::sync::mpsc::Receiver<io::Result<Vec<u8>>>) -> Vec<u8> {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok(got)) => got,
            Ok(Err(e)) => panic!("reader: {e}"),
            Err(e) => panic!("the reader got nothing: {e}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_written_in_place_and_stays_a_fifo() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("surimono-cli-fifo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let fifo = dir.join("out.fifo");
        mkfifo(&fifo);
        // More than a pipe's buffer, so the write has to wait on the reader.
        let bytes: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
        let rx = read_on_a_thread(&fifo);
        write_output(&fifo, &bytes).unwrap_or_else(|e| panic!("{e}"));
        assert!(is_fifo(&fifo), "the FIFO was replaced");
        assert!(received(&rx) == bytes, "the reader got other bytes");
        // Through a link: the FIFO it points to is written, both stay.
        let link = dir.join("link");
        symlink(&fifo, &link).unwrap_or_else(|e| panic!("{e}"));
        let rx = read_on_a_thread(&fifo);
        write_output(&link, b"via link").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(received(&rx), b"via link");
        assert!(is_fifo(&fifo), "the FIFO was replaced");
        assert!(
            fs::symlink_metadata(&link)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        );
        // No temporary file was made next to it.
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{e}"))
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["link", "out.fifo"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_is_written_through_a_connection_and_stays_a_socket() {
        use std::os::unix::fs::FileTypeExt;
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("surimono-cli-sock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let sock = dir.join("out.sock");
        let listener = UnixListener::bind(&sock).unwrap_or_else(|e| panic!("{e}"));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let read = listener.accept().and_then(|(mut s, _)| {
                let mut got = Vec::new();
                s.read_to_end(&mut got).map(|_| got)
            });
            let _ = tx.send(read);
        });
        write_output(&sock, b"to a socket").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(received(&rx), b"to a socket");
        assert!(
            fs::symlink_metadata(&sock)
                .map(|m| m.file_type().is_socket())
                .unwrap_or(false),
            "the socket was replaced"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// An IslandRef from a real failed render, since it can't be built outside the facade.
    fn placeholder_ref() -> surimono::IslandRef {
        let font = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/fonts/NotoSans-Regular.ttf"
        ))
        .unwrap_or_else(|e| panic!("{e}"));
        let r = Renderer::new(Options::new().font(font)).unwrap_or_else(|e| panic!("{e}"));
        match r.render_islands(
            "<script type=\"application/vnd.surimono+json\" data-renderer=\"none\">{}</script>",
        ) {
            Err(Error::UnknownRenderer { island, .. }) => island,
            other => panic!("{other:?}"),
        }
    }
}
