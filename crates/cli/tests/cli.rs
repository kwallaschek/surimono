//! Runs the `surimono` binary as a user would.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const ISLAND: &str = "<script type=\"application/vnd.surimono+json\" data-renderer=\"echarts\" \
    data-width=\"200\" data-height=\"100\">{\"xAxis\":{\"type\":\"category\",\"data\":[\"Q1\",\"Q2\"]},\
    \"yAxis\":{\"type\":\"value\"},\"series\":[{\"type\":\"bar\",\"data\":[3,5]}]}</script>";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn font() -> String {
    repo()
        .join("fixtures/fonts/NotoSans-Regular.ttf")
        .display()
        .to_string()
}

fn run(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_surimono"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{e}"));
    if let Some(mut input) = child.stdin.take() {
        // The CLI may exit before reading its input (a usage or
        // configuration error), which closes the pipe; that is its answer,
        // not a test failure.
        match input.write_all(stdin.as_bytes()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(e) => panic!("{e}"),
        }
    }
    child.wait_with_output().unwrap_or_else(|e| panic!("{e}"))
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn help_and_version() {
    let o = run(&["--help"], "");
    assert_eq!(code(&o), 0);
    assert!(text(&o.stdout).contains("Exit codes:"));
    let o = run(&["--version"], "");
    assert_eq!(
        text(&o.stdout).trim(),
        format!("surimono {}", surimono::VERSION)
    );
}

#[test]
fn stdin_to_stdout_leaves_a_document_without_islands_alone() {
    let html = "<!doctype html>\r\n<p>a &amp; b</p>";
    let o = run(&["render", "-", "--font", &font()], html);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(text(&o.stdout), html);
}

#[test]
fn renders_an_echarts_island_from_file_to_file() {
    let dir = std::env::temp_dir().join(format!("surimono-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let input = dir.join("in.html");
    let output = dir.join("out.html");
    std::fs::write(&input, format!("<h1>Q</h1>{ISLAND}<p>end</p>"))
        .unwrap_or_else(|e| panic!("{e}"));
    let o = run(
        &[
            "render",
            &input.display().to_string(),
            "-o",
            &output.display().to_string(),
            "--font",
            &font(),
        ],
        "",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = std::fs::read_to_string(&output).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.starts_with(
            "<h1>Q</h1><div class=\"surimono-island\" data-renderer=\"echarts\" \
             style=\"width:200px;height:100px;overflow:hidden\"><svg"
        ),
        "{out}"
    );
    assert!(out.ends_with("</svg></div><p>end</p>"));
    assert!(!out.contains("<text"), "text is outlined by default");
    let kept = run(
        &[
            "render",
            &input.display().to_string(),
            "--font",
            &font(),
            "--text",
            "keep",
        ],
        "",
    );
    assert!(
        text(&kept.stdout).contains("<text"),
        "{}",
        text(&kept.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exit_codes_are_typed() {
    // 1: an island failed.
    let o = run(
        &["render", "-", "--font", &font()],
        "<script type=\"application/vnd.surimono+json\" data-renderer=\"plotly\">{}</script>",
    );
    assert_eq!(code(&o), 1);
    assert!(
        text(&o.stderr).contains("[unknown-renderer]"),
        "{}",
        text(&o.stderr)
    );
    // ...unless failures become placeholders.
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &font(),
            "--error-policy",
            "placeholder",
        ],
        "<script type=\"application/vnd.surimono+json\" data-renderer=\"plotly\">{}</script>",
    );
    assert_eq!(code(&o), 0);
    assert!(text(&o.stdout).contains("surimono-island-error"));
    // 2: usage.
    assert_eq!(
        code(&run(
            &["render", "-", "--colour", "red", "--font", &font()],
            ""
        )),
        2
    );
    assert_eq!(code(&run(&[], "")), 2);
    // 3: a limit. Loading ECharts takes far longer than 1 ms.
    let o = run(
        &["render", "-", "--font", &font(), "--time-ms", "1"],
        ISLAND,
    );
    assert_eq!(code(&o), 3, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("[time-limit]"));
    // 4: configuration.
    let not_a_font = repo().join("fixtures/fonts/OFL.txt").display().to_string();
    assert_eq!(code(&run(&["render", "-", "--font", &not_a_font], "")), 4);
    assert_eq!(
        code(&run(
            &["render", "-", "--stack-kb", "1", "--font", &font()],
            ""
        )),
        4
    );
    let o = run(&["render", "-"], "<p>x</p>");
    assert_eq!(code(&o), 4, "no font is a configuration error");
    assert!(text(&o.stderr).contains("no fonts"), "{}", text(&o.stderr));
    // 5: I/O.
    let o = run(&["render", "/no/such/in.html", "--font", &font()], "");
    assert_eq!(code(&o), 5);
    assert!(text(&o.stderr).contains("/no/such/in.html"));
    assert_eq!(
        code(&run(&["render", "-", "--font", "/no/such/font.ttf"], "")),
        5
    );
}

#[test]
fn a_failed_render_writes_no_output_file() {
    let out = std::env::temp_dir().join(format!("surimono-cli-none-{}.html", std::process::id()));
    let o = run(
        &[
            "render",
            "-",
            "-o",
            &out.display().to_string(),
            "--font",
            &font(),
        ],
        "<script type=\"application/vnd.surimono+json\" data-renderer=\"plotly\">{}</script>",
    );
    assert_eq!(code(&o), 1);
    assert!(!out.exists());
}

#[test]
fn same_input_same_output() {
    let a = run(&["render", "-", "--font", &font()], ISLAND);
    let b = run(&["render", "-", "--font", &font()], ISLAND);
    assert_eq!(code(&a), 0, "{}", text(&a.stderr));
    assert_eq!(a.stdout, b.stdout);
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("surimono-cli-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// --bundle, --renderers, --max-islands and --pool-size reach the renderer
/// as the gem's and the facade's options do.
#[test]
fn bundles_renderers_and_island_cap() {
    let dir = temp_dir("bundle");
    let js = dir.join("badge.js");
    std::fs::write(
        &js,
        "function draw(specJson, ctx) { const s = JSON.parse(specJson); \
         return `<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"${ctx.width}\" \
         height=\"${ctx.height}\"><rect width=\"${s.w}\" height=\"4\"/></svg>`; }",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let badge = "<script type=\"application/vnd.surimono+json\" data-renderer=\"badge\" \
                 data-width=\"40\" data-height=\"8\">{\"w\": 30}</script>";
    let bundle = format!("badge:draw={}", js.display());
    let f = font();
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--bundle",
            &bundle,
            "--pool-size",
            "1",
        ],
        badge,
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        text(&o.stdout).contains("<rect width=\"30\""),
        "{}",
        text(&o.stdout)
    );

    // Only the bundle enabled: an ECharts island is an unknown renderer.
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--bundle",
            &bundle,
            "--renderers",
            "badge",
        ],
        &format!("{badge}{ISLAND}"),
    );
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("unknown-renderer"),
        "{}",
        text(&o.stderr)
    );

    // A missing entry function is a configuration error; a missing file an I/O one.
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--bundle",
            &format!("badge={}", js.display()),
        ],
        badge,
    );
    assert_eq!(code(&o), 4, "{}", text(&o.stderr));
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--bundle",
            "x=/no/such/file.js",
        ],
        badge,
    );
    assert_eq!(code(&o), 5, "{}", text(&o.stderr));

    // More islands than --max-islands: exit 1 before any runs.
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--bundle",
            &bundle,
            "--max-islands",
            "1",
        ],
        &badge.repeat(2),
    );
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("too-many-islands"),
        "{}",
        text(&o.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The output is replaced only by a complete render: a failed one leaves an
/// existing file as it was, and no temporary file stays behind.
#[test]
fn a_failed_render_leaves_an_existing_output_alone() {
    let dir = temp_dir("keep");
    let output = dir.join("out.html");
    std::fs::write(&output, "previous").unwrap_or_else(|e| panic!("{e}"));
    let bad = "<script type=\"application/vnd.surimono+json\" data-renderer=\"none\">{}</script>";
    let out = output.display().to_string();
    let o = run(&["render", "-", "-o", &out, "--font", &font()], bad);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert_eq!(
        std::fs::read_to_string(&output).ok().as_deref(),
        Some("previous")
    );
    let o = run(
        &["render", "-", "-o", &out, "--font", &font()],
        "<p>new</p>",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        std::fs::read_to_string(&output).ok().as_deref(),
        Some("<p>new</p>")
    );
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["out.html"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scripts_run_only_with_the_flag() {
    let page = "<!doctype html><body><script>document.body.id = 'ran';</script>";
    let f = font();
    let o = run(&["render", "-", "--font", &f], page);
    assert_eq!((code(&o), text(&o.stdout)), (0, page.to_owned()));
    let o = run(&["render", "-", "--font", &f, "--scripts"], page);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        text(&o.stdout),
        "<!doctype html><html><head></head><body id=\"ran\"></body></html>"
    );
    assert_eq!(text(&o.stderr), "");
    let o = run(
        &["render", "-", "--font", &f, "--scripts", "--keep-scripts"],
        page,
    );
    assert!(text(&o.stdout).contains("<script>"), "{}", text(&o.stdout));
}

#[test]
fn page_output_is_printer_safe_unless_turned_off() {
    let page = "<!doctype html><title>t</title><style>svg { display: block }</style>\
        <pre>one\n</pre><svg width=640 height=208></svg><script>document.title = 'ran';</script>";
    let f = font();
    let plain = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--scripts",
            "--no-printer-safe",
        ],
        page,
    );
    assert_eq!(code(&plain), 0, "{}", text(&plain.stderr));
    let plain = text(&plain.stdout);
    assert!(plain.contains("<pre>one\n</pre>"), "{plain}");
    assert!(!plain.contains("@layer"), "{plain}");
    let safe = run(&["render", "-", "--font", &f, "--scripts"], page);
    assert_eq!(code(&safe), 0, "{}", text(&safe.stderr));
    let safe = text(&safe.stdout);
    let sheet = "<style>@namespace s url(http://www.w3.org/2000/svg);@layer{\
        s|svg[width=\"640\"]:not(s|svg *){width:640px}\
        s|svg[height=\"208\"]:not(s|svg *){height:208px}}</style>";
    assert!(
        safe.contains(&format!(
            "<title>ran</title>{sheet}<style>svg {{ display: block }}"
        )),
        "{safe}"
    );
    assert_eq!(
        safe.replace(sheet, "")
            .replace("<pre>one</pre>", "<pre>one\n</pre>"),
        plain
    );
    // A file is read as UTF-8, a byte order mark or not, with no
    // `<meta charset>` needed: a Japanese page gets the sheet.
    let dir = temp_dir("charset");
    let japanese = dir.join("ja.html");
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(page.replace("<pre>", "<p>2026\u{5e74}</p><pre>").as_bytes());
    std::fs::write(&japanese, &bytes).unwrap_or_else(|e| panic!("{e}"));
    let path = japanese.to_string_lossy().into_owned();
    let o = run(&["render", &path, "--font", &f, "--scripts"], "");
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.starts_with("<!doctype html>"), "{out}");
    assert!(
        out.contains(":root{text-autospace:no-autospace}}</style><style>svg"),
        "{out}"
    );
    // Anything else is refused, with what to do about it.
    let sjis = dir.join("sjis.html");
    std::fs::write(
        &sjis,
        b"<!doctype html><meta charset=\"shift_jis\"><p>\x94\x84\x8f\xe3</p>",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let o = run(
        &["render", &sjis.to_string_lossy(), "--font", &f, "--scripts"],
        "",
    );
    assert_eq!(code(&o), 5, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("not UTF-8"), "{}", text(&o.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    // It is the page's output that is rewritten: without --scripts there is none.
    let o = run(&["render", "-", "--font", &f, "--no-printer-safe"], page);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("--no-printer-safe"));
}

#[test]
fn a_page_warns_and_still_renders() {
    let f = font();
    let o = run(
        &["render", "-", "--font", &f, "--scripts"],
        "<img src=a.png><script src=a.js></script><script>boom();</script>\
         <script>setInterval(() => {}, 1);</script>",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    for line in [
        "script error: \"ReferenceError: boom",
        "Script \"a.js\" not loaded: \"no resource loader",
        "Image \"a.png\" not loaded",
        "timers were left",
    ] {
        assert!(err.contains(line), "{line}: {err}");
    }
}

#[test]
fn page_limits_exit_with_the_limit_code() {
    let f = font();
    let o = run(
        &["render", "-", "--font", &f, "--scripts", "--time-ms", "100"],
        "<script>for (;;) {}</script>",
    );
    assert_eq!(code(&o), 3, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("[time-limit]"),
        "{}",
        text(&o.stderr)
    );
    assert!(o.stdout.is_empty());
}

#[test]
fn resources_are_files_named_on_the_command_line() {
    let dir = temp_dir("resource");
    let js = dir.join("app.js");
    std::fs::write(&js, "document.body.id = 'loaded';").unwrap_or_else(|e| panic!("{e}"));
    let resource = format!("js/app.js={}", js.display());
    let f = font();
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--scripts",
            "--resource",
            &resource,
        ],
        "<script src=js/app.js></script><script src=other.js></script>",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        text(&o.stdout).contains("id=\"loaded\""),
        "{}",
        text(&o.stdout)
    );
    assert!(
        text(&o.stderr).contains("not in the loader's allowlist"),
        "{}",
        text(&o.stderr)
    );
    let missing = format!("a.js={}", dir.join("nope.js").display());
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--scripts",
            "--resource",
            &missing,
        ],
        "<p>",
    );
    assert_eq!(code(&o), 5, "{}", text(&o.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `-o` naming a FIFO writes the output into it and leaves it a FIFO: the
/// rename used for files would replace it, which is how `-o /dev/null` as
/// root turned the fleet machine's /dev/null into a regular file. This
/// never touches a real device.
#[cfg(unix)]
#[test]
fn output_to_a_fifo_is_written_in_place() {
    use std::io::Read;
    use std::os::unix::fs::FileTypeExt;
    let dir = temp_dir("fifo");
    let fifo = dir.join("out.fifo");
    let made = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap_or_else(|e| panic!("mkfifo: {e}"));
    assert!(made.success());
    let (tx, rx) = std::sync::mpsc::channel();
    let reading = fifo.clone();
    std::thread::spawn(move || {
        let read = std::fs::File::open(&reading).and_then(|mut f| {
            let mut got = Vec::new();
            f.read_to_end(&mut got).map(|_| got)
        });
        let _ = tx.send(read);
    });
    let html = "<!doctype html><p>into a pipe</p>";
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &font(),
            "-o",
            &fifo.display().to_string(),
        ],
        html,
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let got = match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(Ok(got)) => got,
        other => panic!("the reader got nothing: {other:?}"),
    };
    assert_eq!(text(&got), html);
    assert!(
        std::fs::symlink_metadata(&fifo)
            .map(|m| m.file_type().is_fifo())
            .unwrap_or(false),
        "the FIFO was replaced"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Q-PKG-12: a link left as written says so, and why, and the page renders.
#[test]
fn a_link_left_as_written_is_a_warning() {
    let f = font();
    let dir = temp_dir("left-link");
    let css = dir.join("s.css");
    std::fs::write(&css, "head, style { display: block }").unwrap_or_else(|e| panic!("{e}"));
    let resource = format!("s.css={}", css.display());
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--scripts",
            "--resource",
            &resource,
        ],
        "<!doctype html><title>t</title><link rel=stylesheet href=s.css><p>x",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    assert!(
        err.contains(
            "Stylesheet \"s.css\" left as a link: \"the link is as written, as writing it into the page could change how the page prints: the page's CSS may"
        ),
        "{err}"
    );
    assert!(text(&o.stdout).contains("<link rel=\"stylesheet\" href=\"s.css\">"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Q-PKG-13 (review of #225): a style sheet past the memory limit may have
/// loaded and not fit being written in; the warning doesn't say it wasn't
/// loaded.
#[test]
fn a_sheet_past_the_memory_limit_is_not_said_to_be_unloaded() {
    let f = font();
    let dir = temp_dir("big-link");
    let css = dir.join("l.css");
    // About 2 MB: it loads within the 8 MiB limit, and writing it in (4 more
    // bytes a byte, #225) would pass it. (4 MiB and half the sheet until
    // P2-DOM-26, whose glue left a plain scripted page about 10 KB of that.)
    let sheet: String = (0..60_000)
        .map(|i| {
            format!(
                ".l{i}{{color:#{:06x};margin:{}px}}\n",
                (i * 7919) % 0x1000000,
                i % 17
            )
        })
        .collect();
    std::fs::write(&css, sheet).unwrap_or_else(|e| panic!("{e}"));
    let resource = format!("l.css={}", css.display());
    let o = run(
        &[
            "render",
            "-",
            "--font",
            &f,
            "--scripts",
            "--memory-mb",
            "8",
            "--resource",
            &resource,
        ],
        "<!doctype html><title>t</title><link rel=stylesheet href=l.css><p>x",
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    assert!(
        err.contains("Stylesheet \"l.css\" not loaded or not written into the page: \"the render's resources would pass the memory limit\""),
        "{err}"
    );
    assert!(text(&o.stdout).contains("<link rel=\"stylesheet\" href=\"l.css\">"));
    let _ = std::fs::remove_dir_all(&dir);
}
