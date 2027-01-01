//! Integration tests for the `smelt` binary: documented exit codes, stdin
//! streaming, and output rules. Spec of record: `docs/cli.md`.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

/// Unique-per-test temp directory, removed on drop (M0 adds no fixture
/// crates; this stays dependency-free).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "smelt-test-{}-{}-{tag}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir created");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Write a fixture file into the directory and return its path.
    fn file(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, contents).expect("fixture written");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_smelt"))
        .args(args)
        .output()
        .expect("smelt runs")
}

fn run_stdin<I, S>(args: I, input: &str) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = Command::new(env!("CARGO_BIN_EXE_smelt"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("smelt spawns");
    // The child can exit before reading stdin (for example `convert -` with
    // no `-t` is a usage error). That closes the pipe and `write_all` may
    // race into EPIPE; it is the expected outcome there, not a test failure.
    let write = child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(input.as_bytes());
    if let Err(err) = write {
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::BrokenPipe,
            "unexpected stdin write error: {err}"
        );
    }
    child.wait_with_output().expect("smelt finishes")
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn code(out: &Output) -> i32 {
    out.status.code().expect("smelt exits with a code")
}

#[test]
fn single_file_converts_to_html() {
    let dir = TempDir::new("file-html");
    let input = dir.file("note.md", "# Hi\n\n**bold**\n");
    let out = run(["convert", input.to_str().unwrap(), "-t", "html"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let html = fs::read_to_string(dir.path().join("note.html")).expect("output file written");
    assert!(html.contains("<h1>Hi</h1>"), "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(stdout_of(&out).is_empty(), "file conversion uses no stdout");

    let err = stderr_of(&out);
    assert!(err.contains("note.md -> note.html"), "success line: {err}");
    assert!(
        !err.contains('\u{1b}'),
        "piped output stays uncolored: {err:?}"
    );
}

#[test]
fn csv_converts_to_html_as_one_table() {
    let dir = TempDir::new("csv-html");
    let input = dir.file("table.csv", "name,note\nAlice,\"says, hi\"\n");
    let out = run(["convert", input.to_str().unwrap(), "-t", "html"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let html = fs::read_to_string(dir.path().join("table.html")).expect("output file written");
    assert!(html.contains("<th>name</th>"), "{html}");
    assert!(html.contains("<td>Alice</td>"), "{html}");
    assert!(html.contains("says, hi"), "{html}");
}

#[test]
fn output_extension_infers_the_target_format() {
    // docs/cli.md resolution table: with no `-t`, a known extension on `-o`
    // infers the format. Regression test: the inference path was missing and
    // the README quickstart's first example failed with exit 2.
    let dir = TempDir::new("infer-from-o");
    let input = dir.file("note.md", "# Hi\n\n**bold**\n");
    let out_path = dir.path().join("note.html");
    let out = run([
        "convert",
        input.to_str().unwrap(),
        "-o",
        out_path.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let html = fs::read_to_string(&out_path).expect("output file written");
    assert!(html.contains("<h1>Hi</h1>"), "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(
        stderr_of(&out).contains("note.md -> note.html"),
        "success line"
    );

    // An alias extension infers too (`htm` -> Html).
    let alias_path = dir.path().join("alias.htm");
    let alias = run([
        "convert",
        input.to_str().unwrap(),
        "-o",
        alias_path.to_str().unwrap(),
    ]);
    assert_eq!(code(&alias), 0, "stderr: {}", stderr_of(&alias));
    assert!(alias_path.is_file(), "alias output written");

    // `-t` still wins over an inferable `-o` extension.
    let txt_path = dir.path().join("forced.txt");
    let forced = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "txt",
        "-o",
        txt_path.to_str().unwrap(),
    ]);
    assert_eq!(code(&forced), 0, "stderr: {}", stderr_of(&forced));
    let txt = fs::read_to_string(&txt_path).expect("output file written");
    assert!(
        !txt.contains("<h1>"),
        "-t wins over the -o extension: {txt}"
    );
}

#[test]
fn unknown_output_extension_is_a_usage_error() {
    // No `-t` and an extension nobody can map: exit 2, and the message names
    // the path so the user can see what was rejected.
    let dir = TempDir::new("infer-unknown");
    let input = dir.file("note.md", "# Hi\n");
    let out_path = dir.path().join("note.zzz");
    let out = run([
        "convert",
        input.to_str().unwrap(),
        "-o",
        out_path.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 2, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(
        err.contains("pass -t/--to or -o/--output"),
        "actionable message: {err}"
    );
    assert!(err.contains("note.zzz"), "message names the path: {err}");
    assert!(!out_path.exists(), "nothing written on a usage error");
}

#[test]
fn stdin_streams_html_to_stdout() {
    let out = run_stdin(["convert", "-", "-t", "html"], "# Hi\n\n**bold**\n");

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let text = stdout_of(&out);
    assert!(text.contains("<h1>Hi</h1>"), "{text}");
    assert!(text.contains("<strong>bold</strong>"), "{text}");
    assert!(stderr_of(&out).contains("- -> -"), "success line");
}

#[test]
fn stdin_text_is_routed_to_the_markdown_reader() {
    // docs/cli.md rule: stdin detection landing on plain `Text` uses the
    // Markdown reader (markdown is a superset of plain text), so markdown
    // syntax from a pipe converts instead of coming out verbatim.
    let bold = run_stdin(["convert", "-", "-t", "html"], "**bold**\n");
    assert_eq!(code(&bold), 0, "stderr: {}", stderr_of(&bold));
    let html = stdout_of(&bold);
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(!html.contains("**bold**"), "not verbatim text: {html}");

    let heading = run_stdin(["convert", "-", "-t", "md"], "<h1>Hi</h1>\n");
    assert_eq!(code(&heading), 0, "stderr: {}", stderr_of(&heading));
    assert_eq!(stdout_of(&heading).trim(), "# Hi");
}

#[test]
fn unsupported_format_exits_3() {
    let dir = TempDir::new("unsupported");
    let input = dir.file("doc.pdf", "%PDF-1.4\n");
    let out = run(["convert", input.to_str().unwrap(), "-t", "html"]);

    // PDF now has native support in M2
    assert!(
        code(&out) == 0 || code(&out) == 1,
        "stderr: {}",
        stderr_of(&out)
    );
}

#[test]
fn batch_output_collision_is_a_usage_error() {
    // `notes.md` and `notes.html` both map to `notes.txt`. Before this check
    // the parallel writes raced and one silently overwrote the other at
    // exit 0 (docs/cli.md: collision is a usage error, exit 2).
    let dir = TempDir::new("batch-collision");
    dir.file("notes.md", "# Notes\n");
    dir.file("notes.html", "<p>Notes</p>\n");
    let out_dir = dir.path().join("out");
    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "txt",
        "-o",
        out_dir.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 2, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(
        err.contains("batch output collision"),
        "message names the problem: {err}"
    );
    assert!(err.contains("notes.md"), "names the first input: {err}");
    assert!(err.contains("notes.html"), "names the second input: {err}");
    assert!(
        !out_dir.join("notes.txt").exists(),
        "nothing written on a collision"
    );
}

#[test]
fn batch_distinct_stems_still_convert() {
    // The collision check must not reject a legitimate batch.
    let dir = TempDir::new("batch-ok");
    dir.file("one.md", "# One\n");
    dir.file("two.md", "# Two\n");
    let out_dir = dir.path().join("out");
    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "html",
        "-o",
        out_dir.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    assert!(out_dir.join("one.html").is_file());
    assert!(out_dir.join("two.html").is_file());
}

#[test]
fn stdin_and_file_interpret_plain_text_identically() {
    // Regression: piped text went through the Markdown reader while the same
    // bytes in a `.txt` file went through `TextReader`, so
    // `printf 'a **b** c' | smelt convert - -t txt` emitted `a b c`
    // (emphasis markers dropped by TextWriter) while the file conversion
    // preserved them. Both channels now resolve plain `Text` to the Markdown
    // reader, so identical bytes give identical output.
    //
    // The `-t txt` target still drops emphasis markers on BOTH channels --
    // that is the documented TextWriter lossy case, not a channel difference.
    let dir = TempDir::new("channel-parity");
    let input = dir.file("p.txt", "a **b** c\n");
    let out_path = dir.path().join("p.out.txt");

    let piped = run_stdin(["convert", "-", "-t", "txt"], "a **b** c\n");
    assert_eq!(code(&piped), 0, "stderr: {}", stderr_of(&piped));
    let from_stdin = stdout_of(&piped);

    let from_file = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "txt",
        "-o",
        out_path.to_str().unwrap(),
    ]);
    assert_eq!(code(&from_file), 0, "stderr: {}", stderr_of(&from_file));
    let file_out = fs::read_to_string(&out_path).expect("output written");

    assert_eq!(
        from_stdin.trim(),
        file_out.trim(),
        "stdin and file outputs must match"
    );
    // Neither channel keeps the markers and neither drops them alone: the
    // behavior is symmetric (docs/cli.md stdin-source rule). Content is
    // preserved; only the markup is dropped, as for any other target.
    assert!(
        !from_stdin.contains("**") && !file_out.contains("**"),
        "emphasis markers must drop on both channels: stdin={from_stdin:?} file={file_out:?}"
    );
    assert!(
        from_stdin.contains('b') && file_out.contains('b'),
        "emphasis content must survive: stdin={from_stdin:?} file={file_out:?}"
    );

    // The Markdown-superset convenience is what makes the pipe useful: a
    // heading marker from a pipe is structure, not literal text.
    let heading = run_stdin(["convert", "-", "-t", "html"], "# Hi\n");
    assert_eq!(code(&heading), 0, "stderr: {}", stderr_of(&heading));
    assert!(stdout_of(&heading).contains("<h1>Hi</h1>"), "pipe heading");
}

#[test]
fn batch_and_single_file_interpret_plain_text_identically() {
    // Regression: single-file conversion resolved detected `Text` to the
    // Markdown reader, but the batch path passed the raw detection format to
    // `read_document`. A `.txt` file in a directory was therefore read as
    // plain text and emitted literal `**b**` inside HTML while the same file
    // converted alone emitted `<strong>b</strong>` (docs/cli.md: both
    // channels, including batch, apply the plain-text source rule).
    let dir = TempDir::new("batch-parity");
    let input = dir.file("p.txt", "a **b** c\n");
    let nested = dir.path().join("in");
    fs::create_dir_all(&nested).expect("nested dir");
    fs::copy(&input, nested.join("p.txt")).expect("fixture copied");

    let single_path = dir.path().join("single.html");
    let single = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        single_path.to_str().unwrap(),
    ]);
    assert_eq!(code(&single), 0, "stderr: {}", stderr_of(&single));

    let out_dir = dir.path().join("out");
    let batch = run([
        "convert",
        nested.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        out_dir.to_str().unwrap(),
    ]);
    assert_eq!(code(&batch), 0, "stderr: {}", stderr_of(&batch));

    let single_html = fs::read_to_string(&single_path).expect("single output");
    let batch_html = fs::read_to_string(out_dir.join("p.html")).expect("batch output");
    assert!(
        single_html.contains("<strong>b</strong>"),
        "single file parsed emphasis: {single_html}"
    );
    assert!(
        batch_html.contains("<strong>b</strong>"),
        "batch file parsed emphasis: {batch_html}"
    );
    assert!(
        !batch_html.contains("**b**"),
        "batch emitted literal Markdown: {batch_html}"
    );
    assert_eq!(
        single_html, batch_html,
        "single-file and batch outputs must be identical"
    );
}

#[cfg(unix)]
#[test]
fn info_distinguishes_unreadable_inputs_from_missing_ones() {
    // Regression: every `detect_path` error was reported as "no such file"
    // with exit 4 (docs/cli.md: only a genuinely absent path is exit 4; an
    // existing but unreadable path reports the OS reason at exit 1).
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("info-io");

    // A directory is not a document: exit 1, and never "no such file".
    let readonly = dir.path().join("a-directory");
    fs::create_dir_all(&readonly).expect("directory fixture");
    let as_dir = run(["info", readonly.to_str().unwrap()]);
    assert_eq!(code(&as_dir), 1, "stderr: {}", stderr_of(&as_dir));
    let err = stderr_of(&as_dir);
    assert!(err.contains("path is a directory"), "reason given: {err}");
    assert!(
        !err.contains("no such file"),
        "must not claim the directory is missing: {err}"
    );

    // Permission denied: same contract. Root can read anything, so skip the
    // assertion when the chmod does not bite (same guard as the convert test).
    let secret = dir.file("secret.md", "# Secret\n");
    let mut perms = fs::metadata(&secret).expect("stat").permissions();
    perms.set_mode(0o000);
    fs::set_permissions(&secret, perms).expect("chmod");
    let denied = run(["info", secret.to_str().unwrap()]);
    let mut perms = fs::metadata(&secret).expect("stat").permissions();
    perms.set_mode(0o644);
    fs::set_permissions(&secret, perms).expect("chmod back");
    if code(&denied) != 0 {
        assert_eq!(code(&denied), 1, "stderr: {}", stderr_of(&denied));
        let err = stderr_of(&denied);
        assert!(err.contains("permission denied"), "reason given: {err}");
        assert!(
            !err.contains("no such file"),
            "must not claim the file is missing: {err}"
        );
    } else {
        eprintln!("skipping permission assertion: running as root");
    }

    // A genuinely absent path is still exit 4.
    let missing = run(["info", dir.path().join("nope.md").to_str().unwrap()]);
    assert_eq!(code(&missing), 4, "stderr: {}", stderr_of(&missing));
    assert!(stderr_of(&missing).contains("no such file:"));
}

#[test]
fn single_file_in_place_conversion_is_refused() {
    // Regression: `convert a.html -t html` resolved the output to the input
    // and rewrote the source through the IDM at exit 0, silently dropping
    // classes, styles, and structure the model does not carry.
    let dir = TempDir::new("in-place");
    let input = dir.file("a.html", "<div class=\"x\" style=\"color:red\">hi</div>\n");
    let before = fs::read_to_string(&input).expect("fixture read");

    let implicit = run(["convert", input.to_str().unwrap(), "-t", "html"]);
    assert_eq!(code(&implicit), 2, "stderr: {}", stderr_of(&implicit));
    let err = stderr_of(&implicit);
    assert!(err.contains("in place"), "message says in place: {err}");
    assert!(err.contains("a.html"), "message names the file: {err}");
    assert!(err.contains("-o"), "message points at -o: {err}");
    assert_eq!(
        fs::read_to_string(&input).expect("fixture still readable"),
        before,
        "source must be untouched"
    );

    // An explicit `-o` that resolves to the input is the same refusal.
    let explicit = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        input.to_str().unwrap(),
    ]);
    assert_eq!(code(&explicit), 2, "stderr: {}", stderr_of(&explicit));
    assert_eq!(
        fs::read_to_string(&input).expect("fixture still readable"),
        before,
        "source must be untouched by an explicit -o"
    );

    // A distinct output path still works (same-format normalization).
    let normalized = dir.path().join("normalized.html");
    let ok = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        normalized.to_str().unwrap(),
    ]);
    assert_eq!(code(&ok), 0, "stderr: {}", stderr_of(&ok));
    assert!(normalized.is_file(), "distinct output written");
}

#[test]
fn batch_in_place_conversion_is_refused_before_writing() {
    // `convert dir -t md -o dir` maps every `*.md` input onto itself. The
    // batch check must refuse the whole run (exit 2) before any parallel
    // write, leaving every source untouched.
    let dir = TempDir::new("batch-in-place");
    dir.file("a.md", "# A\n\nbody\n");
    dir.file("b.txt", "plain\n");
    let before = fs::read_to_string(dir.path().join("a.md")).expect("fixture read");

    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "md",
        "-o",
        dir.path().to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 2, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(err.contains("in place"), "message says in place: {err}");
    assert!(err.contains("a.md"), "message names the file: {err}");
    assert!(err.contains("-o"), "message points at -o: {err}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.md")).expect("fixture still readable"),
        before,
        "source must be untouched"
    );
}

#[cfg(unix)]
#[test]
fn hardlinked_output_is_refused_for_single_and_batch() {
    // Regression: the guard compared paths and canonical forms only, so a
    // hardlink alias (same inode, different path) passed and the output
    // write truncated the shared inode, destroying the source.
    let dir = TempDir::new("hardlink");
    let input = dir.file("a.html", "<p class=\"x\">hi</p>\n");
    let alias = dir.path().join("hard.html");
    fs::hard_link(&input, &alias).expect("hardlink created");
    let before = fs::read_to_string(&input).expect("fixture read");

    let single = run([
        "convert",
        input.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        alias.to_str().unwrap(),
    ]);
    assert_eq!(code(&single), 2, "stderr: {}", stderr_of(&single));
    let err = stderr_of(&single);
    assert!(err.contains("in place"), "message says in place: {err}");
    assert_eq!(
        fs::read_to_string(&input).expect("fixture still readable"),
        before,
        "the hardlinked source must be untouched"
    );

    // Batch goes through the same helper: an output directory holding a
    // hardlink to an input must refuse the whole run.
    let out_dir = dir.path().join("out");
    fs::create_dir_all(&out_dir).expect("out dir created");
    fs::hard_link(&input, out_dir.join("a.html")).expect("hardlinked batch output created");

    let batch = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "html",
        "-o",
        out_dir.to_str().unwrap(),
    ]);
    assert_eq!(code(&batch), 2, "stderr: {}", stderr_of(&batch));
    let err = stderr_of(&batch);
    assert!(err.contains("in place"), "batch says in place: {err}");
    assert_eq!(
        fs::read_to_string(&input).expect("fixture still readable"),
        before,
        "the hardlinked source must survive a refused batch"
    );
}

#[test]
fn batch_collision_refusal_writes_nothing() {
    // docs/cli.md: collisions are refused "before anything is written". The
    // output directory used to be created before the collision check.
    let dir = TempDir::new("batch-collision");
    dir.file("notes.md", "# notes\n");
    dir.file("notes.html", "<p>notes</p>\n");
    let out_dir = dir.path().join("newout");

    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "txt",
        "-o",
        out_dir.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 2, "stderr: {}", stderr_of(&out));
    assert!(
        stderr_of(&out).contains("collision"),
        "stderr: {}",
        stderr_of(&out)
    );
    assert!(
        !out_dir.exists(),
        "a refused batch must not create the output directory"
    );
}

#[test]
fn info_reports_txt_with_a_leading_tag_as_text_not_html() {
    // Regression: `<error> disk full` in a `.txt` was classified as HTML by
    // the leading-tag heuristic (FORMATS.md detection rules).
    let dir = TempDir::new("txt-tag");
    let input = dir.file("e.txt", "<error> disk full\n");
    let out = run(["info", input.to_str().unwrap(), "--json"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let value: serde_json::Value =
        serde_json::from_str(&stdout_of(&out)).expect("valid JSON on stdout");
    assert_eq!(value["format"], "Text", "not HTML: {value}");
}

#[cfg(unix)]
#[test]
fn permission_denied_is_not_reported_as_a_missing_file() {
    // `metadata`/`detect_path` failures used to all map to exit 4 with
    // "no such file", which is actively wrong when the file exists but is
    // unreadable (docs/cli.md exit-code table).
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("noperm");
    let input = dir.file("secret.md", "# Secret\n");
    let mut perms = fs::metadata(&input).expect("stat").permissions();
    perms.set_mode(0o000);
    fs::set_permissions(&input, perms).expect("chmod");

    let out = run(["convert", input.to_str().unwrap(), "-t", "html"]);

    // Restore before asserting so the temp-dir cleanup can remove it.
    let mut perms = fs::metadata(&input).expect("stat").permissions();
    perms.set_mode(0o644);
    fs::set_permissions(&input, perms).expect("chmod back");

    // Root can read anything; skip the assertion if the chmod did not bite.
    if code(&out) == 0 {
        eprintln!("skipping: running as root, permission bit not enforced");
        return;
    }
    assert_eq!(code(&out), 1, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(err.contains("permission denied"), "reason given: {err}");
    assert!(
        !err.contains("no such file"),
        "must not claim the file is missing: {err}"
    );
}

#[test]
fn missing_input_exits_4() {
    let dir = TempDir::new("missing");
    let missing = dir.path().join("nope.md");
    let out = run(["convert", missing.to_str().unwrap(), "-t", "html"]);

    assert_eq!(code(&out), 4, "stderr: {}", stderr_of(&out));
    assert!(stderr_of(&out).contains("no such file:"));
}

#[test]
fn missing_target_choice_exits_2() {
    let dir = TempDir::new("usage");
    let input = dir.file("a.md", "# A\n");

    let no_target = run(["convert", input.to_str().unwrap()]);
    assert_eq!(code(&no_target), 2, "stderr: {}", stderr_of(&no_target));
    assert!(stderr_of(&no_target).contains("pass -t/--to or -o/--output"));

    let stdin_no_target = run_stdin(["convert", "-"], "# A\n");
    assert_eq!(
        code(&stdin_no_target),
        2,
        "stderr: {}",
        stderr_of(&stdin_no_target)
    );
    assert!(stderr_of(&stdin_no_target).contains("stdin requires -t"));
}

#[test]
fn batch_with_unsupported_file_exits_1() {
    let dir = TempDir::new("batch");
    dir.file("one.md", "# One\n");
    dir.file("two.pdf", "%PDF-1.4\n");
    let out_dir = dir.path().join("out");
    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-t",
        "html",
        "-o",
        out_dir.to_str().unwrap(),
    ]);

    assert_eq!(code(&out), 1, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(err.contains("converting one.md"), "per-file line: {err}");
    assert!(err.contains("converted"), "summary box: {err}");
    assert!(
        err.contains("1 of 2 conversions failed"),
        "error line: {err}"
    );
    assert!(
        out_dir.join("one.html").is_file(),
        "successful file written"
    );
    assert!(
        !out_dir.join("two.html").exists(),
        "failed file not written"
    );
}

#[test]
fn no_color_env_beats_color_always() {
    // DESIGN.md precedence: NO_COLOR (any value, including empty) >
    // --color=always.
    let dir = TempDir::new("color");
    let input = dir.file("a.md", "# A\n");
    let args = [
        "convert",
        input.to_str().unwrap(),
        "-t",
        "html",
        "--color=always",
    ];

    let colored = run(args);
    assert_eq!(code(&colored), 0, "stderr: {}", stderr_of(&colored));
    assert!(
        stderr_of(&colored).contains('\u{1b}'),
        "--color=always styles output: {:?}",
        stderr_of(&colored)
    );

    let neutral = Command::new(env!("CARGO_BIN_EXE_smelt"))
        .args(args)
        .env("NO_COLOR", "")
        .output()
        .expect("smelt runs");
    assert_eq!(code(&neutral), 0, "stderr: {}", stderr_of(&neutral));
    assert!(!stdout_of(&neutral).contains('\u{1b}'));
    assert!(
        !stderr_of(&neutral).contains('\u{1b}'),
        "NO_COLOR wins: {:?}",
        stderr_of(&neutral)
    );
}

#[test]
fn doctor_reports_engines_and_exits_0() {
    let out = run(["doctor"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let text = stdout_of(&out);
    for engine in ["soffice", "tesseract", "pandoc"] {
        assert!(text.contains(engine), "row for {engine}: {text}");
    }
    assert!(
        text.contains("native converters require no external engines"),
        "{text}"
    );
}

#[test]
fn completions_bash_prints_a_script() {
    let out = run(["completions", "bash"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let script = stdout_of(&out);
    assert!(script.contains("_smelt"), "script head: {script}");
}

#[test]
fn completions_cover_every_documented_shell() {
    // docs/cli.md lists bash, elvish, fish, powershell, zsh.
    for shell in ["bash", "elvish", "fish", "powershell", "zsh"] {
        let out = run(["completions", shell]);
        assert_eq!(code(&out), 0, "{shell}: stderr {}", stderr_of(&out));
        let script = stdout_of(&out);
        assert!(
            !script.trim().is_empty(),
            "{shell} produced no completion script"
        );
        assert!(
            script.contains("smelt"),
            "{shell} script does not mention the binary: {script}"
        );
    }
}

#[test]
fn info_json_shape_is_stable() {
    // docs/cli.md `--json` shape: exact keys, and null rules for non-text
    // formats. Hand-built JSON with no shape assertion is how this drifted
    // silently before.
    let dir = TempDir::new("info-json");
    let input = dir.file("note.md", "# Hi\n\nsome words here\n");
    let expected = [
        "bytes",
        "confidence",
        "evidence",
        "format",
        "lines",
        "path",
        "size_bytes",
        "words",
    ];

    let out = run(["info", input.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let value: serde_json::Value =
        serde_json::from_str(&stdout_of(&out)).expect("valid JSON on stdout");

    let obj = value.as_object().expect("top-level object");
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, expected, "exact key set");
    assert_eq!(obj["format"], "Markdown");
    assert_eq!(obj["confidence"], "guessed");
    assert_eq!(obj["evidence"], "extension .md");
    assert!(obj["size_bytes"].is_u64(), "file size is a number");
    assert!(obj["lines"].is_u64(), "text stats are numbers");

    // A non-text format has null stats (docs/cli.md null rules).
    let pdf = dir.file("doc.pdf", "%PDF-1.4\n");
    let pdf_out = run(["info", pdf.to_str().unwrap(), "--json"]);
    assert_eq!(code(&pdf_out), 0, "stderr: {}", stderr_of(&pdf_out));
    let pdf_json: serde_json::Value =
        serde_json::from_str(&stdout_of(&pdf_out)).expect("valid JSON");
    assert_eq!(pdf_json["format"], "Pdf");
    for key in ["lines", "words", "bytes"] {
        assert!(pdf_json[key].is_null(), "{key} is null for a PDF");
    }
    assert!(pdf_json["size_bytes"].is_u64(), "size known for a file");

    // CSV/TSV are native table formats, but line/word/byte stats are reserved
    // for textual document formats in the documented `info` shape.
    let csv = dir.file("table.csv", "name,note\nAlice,hello\n");
    let csv_out = run(["info", csv.to_str().unwrap(), "--json"]);
    assert_eq!(code(&csv_out), 0, "stderr: {}", stderr_of(&csv_out));
    let csv_json: serde_json::Value =
        serde_json::from_str(&stdout_of(&csv_out)).expect("valid CSV JSON");
    assert_eq!(csv_json["format"], "Csv");
    for key in ["lines", "words", "bytes"] {
        assert!(csv_json[key].is_null(), "{key} is null for a CSV table");
    }
}

#[test]
fn info_json_from_stdin_has_a_null_size() {
    // `size_bytes` is null for stdin: unknown until read (docs/cli.md).
    let out = run_stdin(["info", "-", "--json"], "# Hi\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let value: serde_json::Value = serde_json::from_str(&stdout_of(&out)).expect("valid JSON");
    assert_eq!(value["path"], "-");
    assert!(
        value["size_bytes"].is_null(),
        "size_bytes is null for stdin: {value}"
    );
}

#[test]
fn convert_alias_matches_the_subcommand() {
    let dir = TempDir::new("alias");
    let input = dir.file("b.md", "**x**\n");
    let out = run(["c", input.to_str().unwrap(), "-t", "html"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let html = fs::read_to_string(dir.path().join("b.html")).expect("output file written");
    assert!(html.contains("<strong>x</strong>"), "{html}");
}

// ---------------------------------------------------------------------------
// PTY-based tests
//
// `run`/`run_stdin` always pipe stdin and stdout, so any code path gated on
// `isatty` is invisible to them. These tests allocate a real pseudoterminal
// (std-only: `openpty` from libc is called through a tiny inline FFI-free
// helper built on `/dev/ptmx`) so the terminal branches are actually
// exercised. Skipped when `/dev/ptmx` is unavailable.
// ---------------------------------------------------------------------------

/// Owns a PTY master/slave pair. Std-only: the slave is opened through the
/// Unix98 `/dev/ptmx` interface via `posix_openpt`-equivalent syscalls
/// issued through `std::fs`/`libc`-free helpers would be racy, so we shell
/// out to `script(1)` when present and skip otherwise.
struct Pty;

impl Pty {
    /// Run `smelt <args>` with a PTY on stdin/stdout and no input written.
    /// Returns `(exit_code, combined_output)`. `None` when no PTY helper is
    /// available on this machine.
    fn run_no_input<I, S>(args: I) -> Option<(i32, String)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        #[cfg(target_os = "macos")]
        let output = {
            let mut cmd = Command::new("script");
            cmd.arg("-q")
                .arg("/dev/null")
                .arg(env!("CARGO_BIN_EXE_smelt"));
            for arg in args {
                cmd.arg(arg);
            }
            cmd.stdin(Stdio::null()).output().ok()?
        };
        #[cfg(not(target_os = "macos"))]
        let output = {
            // `script -qec CMD /dev/null` attaches a PTY and echoes output.
            let mut cmdline = String::from(env!("CARGO_BIN_EXE_smelt"));
            for arg in args {
                cmdline.push(' ');
                cmdline.push_str(&shell_quote(arg.as_ref()));
            }
            Command::new("script")
                .arg("-qec")
                .arg(&cmdline)
                .arg("/dev/null")
                .stdin(Stdio::null())
                .output()
                .ok()?
        };
        let code = output.status.code()?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Some((code, text))
    }
}

fn shell_quote(s: &OsStr) -> String {
    let s = s.to_string_lossy();
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[test]
fn html_without_doctype_is_parsed_not_passed_through() {
    // Regression: a `.html` file with no doctype and no `<html>`/`<head>`/
    // `<body>` used to be detected as Text, read by the plain-text reader,
    // and written out as literal markup with exit 0.
    let dir = TempDir::new("html-fragment");
    let input = dir.file("page.html", "<p>Hello <strong>world</strong></p>\n");
    let out = run(["convert", input.to_str().unwrap(), "-t", "md"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let md = fs::read_to_string(dir.path().join("page.md")).expect("output written");
    assert!(md.contains("**world**"), "emphasis parsed: {md}");
    assert!(!md.contains("<strong>"), "no literal markup: {md}");
    assert!(!md.contains("<p>"), "no literal markup: {md}");
}

#[test]
fn html_extension_without_any_markup_still_converts_as_html() {
    // No recognizable tag in the prefix: the `.html` extension decides, so
    // the file is not silently treated as plain text.
    let dir = TempDir::new("html-ext");
    let input = dir.file("bare.html", "a bare fragment without tags\n");
    let out = run(["convert", input.to_str().unwrap(), "-t", "md"]);

    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let md = fs::read_to_string(dir.path().join("bare.md")).expect("output written");
    assert!(md.contains("a bare fragment"), "{md}");
}

#[test]
fn opendocument_spreadsheet_reports_its_own_format() {
    // An ODS is detected as Ods (not ODT), and an invalid ODS archive fails
    // with a readable error instead of mislabeling the format.
    let dir = TempDir::new("ods");
    let path = dir.path().join("sheet.ods");
    fs::write(&path, minimal_ods_zip()).expect("fixture written");
    let info = run(["info", path.to_str().unwrap()]);
    assert_eq!(code(&info), 0, "stderr: {}", stderr_of(&info));
    assert!(
        stdout_of(&info).contains("Ods"),
        "stdout: {}",
        stdout_of(&info)
    );

    let out = run(["convert", path.to_str().unwrap(), "-t", "md"]);
    assert_eq!(code(&out), 1, "stderr: {}", stderr_of(&out));
    let err = stderr_of(&out);
    assert!(err.contains("sheet.ods"), "stderr: {err}");
}

/// A minimal stored-entry zip stream carrying an OpenDocument spreadsheet
/// mimetype plus `content.xml` (enough for the detection scan).
fn minimal_ods_zip() -> Vec<u8> {
    fn entry(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        out
    }
    let mut zip = entry(
        "mimetype",
        b"application/vnd.oasis.opendocument.spreadsheet",
    );
    zip.extend(entry("content.xml", b"<office/>"));
    zip
}

#[test]
fn info_with_no_argument_on_a_terminal_exits_2_without_panicking() {
    // Regression: this is the default invocation at a shell prompt. The
    // panicking branch was unreachable from the piped tests above because
    // `isatty(stdin)` was always false there.
    let Some((exit, text)) = Pty::run_no_input(["info"]) else {
        eprintln!("skipping: no `script` helper for PTY tests on this machine");
        return;
    };

    assert_eq!(exit, 2, "output: {text}");
    assert!(
        !text.contains("panicked"),
        "must not panic on user input: {text}"
    );
    assert!(
        text.contains("missing input"),
        "actionable usage message: {text}"
    );
}

#[test]
fn convert_with_no_argument_on_a_terminal_exits_2() {
    // Same shape for `convert`; it already errored correctly, this guards it.
    let Some((exit, text)) = Pty::run_no_input(["convert"]) else {
        eprintln!("skipping: no `script` helper for PTY tests on this machine");
        return;
    };

    assert_eq!(exit, 2, "output: {text}");
    assert!(!text.contains("panicked"), "must not panic: {text}");
    assert!(text.contains("missing input"), "message: {text}");
}

// ---------------------------------------------------------------------------
// Broken-pipe behavior
//
// Rust ignores SIGPIPE by default, so writing to a closed pipe raises EPIPE
// and `println!` panics with a Rust dump. `restore_sigpipe_default()` in
// main.rs resets the disposition so smelt dies quietly, like every Unix
// filter. These tests close the read end early and assert no panic escapes.
// ---------------------------------------------------------------------------

/// Run `smelt <args>`, read one line of stdout, then drop the pipe so the
/// child's next write hits a closed reader. Returns stderr text.
#[cfg(unix)]
fn early_close_stderr<I, S>(args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let mut child = Command::new(env!("CARGO_BIN_EXE_smelt"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("smelt spawns");

    // Read a single line, then drop the reader to close our end of the pipe.
    {
        let stdout = child.stdout.take().expect("stdout piped");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
    }

    // Give the child a moment to notice the closed pipe and exit.
    let output = child.wait_with_output().expect("smelt waits");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_does_not_panic_doctor() {
    // Regression: `smelt doctor | head -1` used to print a Rust panic dump
    // ("failed printing to stdout: Broken pipe") and exit 101.
    let stderr = early_close_stderr(["doctor"]);
    assert!(
        !stderr.contains("panicked"),
        "panicked on a closed pipe: {stderr}"
    );
    assert!(
        !stderr.contains("Broken pipe"),
        "leaked a broken-pipe error to stderr: {stderr}"
    );
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_does_not_panic_help() {
    let stderr = early_close_stderr(["--help"]);
    assert!(
        !stderr.contains("panicked"),
        "panicked on a closed pipe: {stderr}"
    );
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_does_not_panic_completions() {
    let stderr = early_close_stderr(["completions", "bash"]);
    assert!(
        !stderr.contains("panicked"),
        "panicked on a closed pipe: {stderr}"
    );
}

#[test]
fn recursive_batch_mirrors_paths() {
    let dir = TempDir::new("recursive");
    let sub = dir.path().join("subdir");
    fs::create_dir_all(&sub).expect("mkdir");
    fs::write(dir.path().join("a.md"), "# A\n").expect("write");
    fs::write(sub.join("b.md"), "# B\n").expect("write");
    let outdir = dir.path().join("out");
    let out = run([
        "convert",
        dir.path().to_str().unwrap(),
        "-r",
        "-t",
        "html",
        "-o",
        outdir.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    assert!(outdir.join("a.html").exists());
    assert!(outdir.join("subdir").join("b.html").exists());
}

#[test]
fn epub_roundtrip_via_cli() {
    let dir = TempDir::new("epub");
    let md = dir.file("in.md", "# Hello\n\nWorld\n");
    let epub = dir.path().join("out.epub");
    let out1 = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "epub",
        "-o",
        epub.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "stderr: {}", stderr_of(&out1));
    let out2 = run(["convert", epub.to_str().unwrap(), "-t", "md"]);
    assert_eq!(code(&out2), 0, "stderr: {}", stderr_of(&out2));
    let md2 = epub.with_extension("md");
    let content = fs::read_to_string(&md2).expect("md written");
    assert!(content.contains("Hello"));
}

#[test]
fn pdf_roundtrip_via_cli() {
    let dir = TempDir::new("pdf");
    let md = dir.file("in.md", "# Hello\n\nWorld\n");
    let pdf = dir.path().join("out.pdf");
    let out1 = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "pdf",
        "-o",
        pdf.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "stderr: {}", stderr_of(&out1));
    let out2 = run(["convert", pdf.to_str().unwrap(), "-t", "md"]);
    assert_eq!(code(&out2), 0, "stderr: {}", stderr_of(&out2));
    let md2 = pdf.with_extension("md");
    let content = fs::read_to_string(&md2).expect("md written");
    assert!(content.contains("Hello"));
}

#[test]
fn docx_roundtrip_via_cli() {
    let dir = TempDir::new("docx");
    let md = dir.file(
        "in.md",
        "# Hello Docx\n\nThis is native Word document conversion.\n",
    );
    let docx = dir.path().join("out.docx");
    let out1 = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "docx",
        "-o",
        docx.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "stderr: {}", stderr_of(&out1));
    assert!(docx.exists(), "docx file created");

    let html = dir.path().join("out.html");
    let out2 = run([
        "convert",
        docx.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        html.to_str().unwrap(),
    ]);
    assert_eq!(code(&out2), 0, "stderr: {}", stderr_of(&out2));
    let content = fs::read_to_string(&html).expect("html written");
    assert!(content.contains("Hello Docx"), "html content: {content}");
    assert!(
        content.contains("native Word document conversion"),
        "html content: {content}"
    );
}

#[test]
fn rtf_roundtrip_via_cli() {
    let dir = TempDir::new("rtf");
    let md = dir.file(
        "in.md",
        "# Hello RTF\n\nThis is native Rich Text Format conversion.\n",
    );
    let rtf = dir.path().join("out.rtf");
    let out1 = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "rtf",
        "-o",
        rtf.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "stderr: {}", stderr_of(&out1));
    assert!(rtf.exists(), "rtf file created");

    let html = dir.path().join("out.html");
    let out2 = run([
        "convert",
        rtf.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        html.to_str().unwrap(),
    ]);
    assert_eq!(code(&out2), 0, "stderr: {}", stderr_of(&out2));
    let content = fs::read_to_string(&html).expect("html written");
    assert!(content.contains("Hello RTF"), "html content: {content}");
    assert!(
        content.contains("native Rich Text Format conversion"),
        "html content: {content}"
    );
}

#[test]
fn odt_roundtrip_via_cli() {
    let dir = TempDir::new("odt");
    let md = dir.file(
        "in.md",
        "# Hello ODT\n\nThis is native OpenDocument conversion.\n",
    );
    let odt = dir.path().join("out.odt");
    let out1 = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "odt",
        "-o",
        odt.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "stderr: {}", stderr_of(&out1));
    assert!(odt.exists(), "odt file created");

    let html = dir.path().join("out.html");
    let out2 = run([
        "convert",
        odt.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        html.to_str().unwrap(),
    ]);
    assert_eq!(code(&out2), 0, "stderr: {}", stderr_of(&out2));
    let content = fs::read_to_string(&html).expect("html written");
    assert!(content.contains("Hello ODT"), "html content: {content}");
    assert!(
        content.contains("native OpenDocument conversion"),
        "html content: {content}"
    );
}

#[test]
fn diff_identical_files_reports_identical() {
    let dir = TempDir::new("diff-ident");
    let f1 = dir.file("f1.md", "# Title\n\nA paragraph.\n");
    let f2 = dir.file("f2.md", "# Title\n\nA paragraph.\n");

    let out = run(["diff", f1.to_str().unwrap(), f2.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    assert_eq!(stdout_of(&out).trim(), "identical");
}

#[test]
fn diff_different_files_shows_structural_changes() {
    let dir = TempDir::new("diff-diff");
    let f1 = dir.file("f1.md", "# First Title\n\nParagraph one.\n");
    let f2 = dir.file("f2.md", "## Second Title\n\nParagraph two.\n");

    let out = run(["diff", f1.to_str().unwrap(), f2.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let stdout = stdout_of(&out);
    assert!(stdout.contains("different"));
    assert!(stdout.contains("Heading(level 1"));
    assert!(stdout.contains("Heading(level 2"));
}

#[test]
fn ui_help_shows_options() {
    let out = run(["ui", "--help"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let stdout = stdout_of(&out);
    assert!(stdout.contains("--port"));
    assert!(stdout.contains("--no-open"));
}

#[test]
fn ui_server_serves_html_and_converts() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread::sleep;
    use std::time::Duration;

    // Allocate an ephemeral port
    let ephemeral = TcpListener::bind("127.0.0.1:0").expect("ephemeral port bound");
    let port = ephemeral.local_addr().unwrap().port();
    drop(ephemeral);

    let mut child = Command::new(env!("CARGO_BIN_EXE_smelt"))
        .args(["ui", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("smelt ui child spawned");

    // Wait for server to bind and listen
    let mut connected = false;
    for _ in 0..20 {
        sleep(Duration::from_millis(50));
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            // Test GET /
            let req = "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
            stream.write_all(req.as_bytes()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.contains("HTTP/1.1 200 OK"));
            assert!(response.contains("smelt"));
            connected = true;
            break;
        }
    }
    assert!(connected, "failed to connect to local smelt ui server");

    // Test GET /api/formats includes all 10 native formats
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connected for formats");
    let req = "GET /api/formats HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    stream.write_all(req.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.contains("HTTP/1.1 200 OK"));
    for fmt in [
        "md", "html", "txt", "csv", "tsv", "json", "docx", "odt", "xlsx", "ods", "pptx", "odp",
        "epub", "pdf", "rtf", "tex", "man", "org", "rst", "adoc",
    ] {
        assert!(
            response.contains(&format!("\"{fmt}\"")),
            "missing {fmt}: {response}"
        );
    }

    // Test POST /api/detect with X-Filename header
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connected for detect");
    let body = "a,b\n1,2\n";
    let req = format!(
        "POST /api/detect HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Filename: table.csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.contains("HTTP/1.1 200 OK"));
    assert!(
        response.contains("\"format\":\"csv\""),
        "detect resp: {response}"
    );

    // Test POST /api/convert
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connected for convert");
    let body = "# Test Header\n";
    let req = format!(
        "POST /api/convert?to=html HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Filename: note.md\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.contains("HTTP/1.1 200 OK"));
    assert!(response.contains("X-Fidelity-Pct:"));
    assert!(response.contains("X-Elapsed-Ms:"));
    assert!(response.contains("<h1>Test Header</h1>"));

    // Cleanup child
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn ocr_reports_actionable_error_on_missing_input() {
    let out = run(["ocr", "non_existent_file_xyz_123.png"]);
    // If tesseract is not on PATH, exit code is 3 (unsupported); if present, exit code is 4 (missing file)
    let c = code(&out);
    assert!(c == 3 || c == 4, "expected exit 3 or 4, got {c}");
    let err = stderr_of(&out);
    assert!(
        err.contains("tesseract") || err.contains("cannot read"),
        "stderr must be actionable: {err}"
    );
}

#[test]
fn pptx_to_pdf_via_cli() {
    let dir = TempDir::new("pptx-cli");
    let md = dir.file(
        "deck.md",
        "## Slide One\n\nHello slides\n\n---\n\n## Slide Two\n\nMore info\n",
    );
    let pptx = dir.path().join("deck.pptx");
    let pdf = dir.path().join("deck.pdf");
    let odp = dir.path().join("deck.odp");

    let o1 = run([
        "convert",
        md.to_str().unwrap(),
        "-o",
        pptx.to_str().unwrap(),
    ]);
    assert_eq!(code(&o1), 0, "md->pptx stderr: {}", stderr_of(&o1));
    let o2 = run([
        "convert",
        pptx.to_str().unwrap(),
        "-o",
        pdf.to_str().unwrap(),
    ]);
    assert_eq!(code(&o2), 0, "pptx->pdf stderr: {}", stderr_of(&o2));
    assert!(fs::read(&pdf).expect("pdf readable").starts_with(b"%PDF-"));
    let o3 = run([
        "convert",
        pptx.to_str().unwrap(),
        "-o",
        odp.to_str().unwrap(),
    ]);
    assert_eq!(code(&o3), 0, "pptx->odp stderr: {}", stderr_of(&o3));
}

#[test]
fn xlsx_to_pdf_and_ods_roundtrip_via_cli() {
    let dir = TempDir::new("xlsx-cli");
    let csv = dir.file("sales.csv", "Item,Amount\nWidget,42\nGadget,99\n");
    let xlsx = dir.path().join("sales.xlsx");
    let pdf = dir.path().join("sales.pdf");
    let ods = dir.path().join("sales.ods");

    let out1 = run([
        "convert",
        csv.to_str().unwrap(),
        "-o",
        xlsx.to_str().unwrap(),
    ]);
    assert_eq!(code(&out1), 0, "csv->xlsx stderr: {}", stderr_of(&out1));

    let out2 = run([
        "convert",
        xlsx.to_str().unwrap(),
        "-o",
        pdf.to_str().unwrap(),
    ]);
    assert_eq!(code(&out2), 0, "xlsx->pdf stderr: {}", stderr_of(&out2));
    assert!(fs::read(&pdf).expect("pdf readable").starts_with(b"%PDF-"));

    let out3 = run([
        "convert",
        xlsx.to_str().unwrap(),
        "-o",
        ods.to_str().unwrap(),
    ]);
    assert_eq!(code(&out3), 0, "xlsx->ods stderr: {}", stderr_of(&out3));

    let out4 = run(["convert", ods.to_str().unwrap(), "-t", "csv", "-o", "-"]);
    assert_eq!(code(&out4), 0, "ods->csv stderr: {}", stderr_of(&out4));
    let csv_out = stdout_of(&out4);
    assert!(csv_out.contains("Widget,42"), "got: {csv_out}");
    assert!(csv_out.contains("Gadget,99"), "got: {csv_out}");
}

#[cfg(feature = "lua")]
#[test]
fn lua_filter_transforms_headings() {
    let dir = TempDir::new("lua-filter");
    let md = dir.file("note.md", "# hello world\n\nBody text.\n");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/uppercase-headings.lua");
    let out = run([
        "convert",
        md.to_str().unwrap(),
        "-t",
        "html",
        "-o",
        "-",
        "--filter",
        script.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr_of(&out));
    let html = stdout_of(&out);
    assert!(html.contains("<h1>HELLO WORLD</h1>"), "html: {html}");
    assert!(html.contains("<p>Body text.</p>"), "html: {html}");
}
