//! Event-driven watch command using OS filesystem notifications (`notify`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use smelt_detect::Format;

use crate::SmeltError;
use crate::cli::{ConvertArgs, WatchArgs};
use crate::commands::convert;
use crate::ui::{ColorChoice, Theme};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(150);

pub fn run(args: &WatchArgs) -> Result<(), SmeltError> {
    let dir = &args.dir;
    if !dir.is_dir() {
        return Err(SmeltError::usage(format!(
            "watch: not a directory: {}",
            dir.display()
        )));
    }
    let to = args
        .to
        .as_deref()
        .ok_or_else(|| SmeltError::usage("watch requires -t/--to target format"))?;
    let target =
        Format::from_name(to).ok_or_else(|| SmeltError::usage(format!("unknown format: {to}")))?;

    let root = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
    let out_dir = args
        .output
        .as_ref()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
    if let Some(ref od) = out_dir {
        std::fs::create_dir_all(od).map_err(|e| {
            SmeltError::new(1, format!("cannot create output dir {}: {e}", od.display()))
        })?;
    }

    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher: RecommendedWatcher = notify::recommended_watcher(tx)
        .map_err(|e| SmeltError::new(1, format!("watch init failed: {e}")))?;

    let mode = if args.recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    watcher
        .watch(&root, mode)
        .map_err(|e| SmeltError::new(1, format!("cannot watch {}: {e}", root.display())))?;

    let theme = Theme::new(ColorChoice::Auto);
    eprintln!(
        "watching {} -> .{}{}",
        dir.display(),
        target.ext(),
        if args.recursive { " (recursive)" } else { "" }
    );

    let mut pending: HashMap<PathBuf, Instant> = HashMap::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(75)) {
            Ok(Ok(event)) => {
                if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    continue;
                }
                for path in event.paths {
                    if should_convert(&path, &root, out_dir.as_deref(), target) {
                        pending.insert(path, Instant::now());
                    }
                }
            }
            Ok(Err(e)) => {
                eprintln!("watch: error: {e}");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        let now = Instant::now();
        let ready: Vec<PathBuf> = pending
            .iter()
            .filter(|(_, ts)| now.duration_since(**ts) >= DEBOUNCE_WINDOW)
            .map(|(p, _)| p.clone())
            .collect();

        for path in ready {
            pending.remove(&path);
            let output = out_dir
                .as_deref()
                .map(|od| resolve_output_path(&path, &root, od, target));
            if let Some(ref out_path) = output
                && let Some(parent) = out_path.parent()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            let cargs = ConvertArgs {
                input: Some(path.clone()),
                to: Some(to.to_string()),
                output,
                quiet: true,
                verbose: false,
                recursive: false,
                fidelity: false,
                filter: None,
            };
            match convert::run(&cargs, &theme, ColorChoice::Auto) {
                Ok(()) => eprintln!("converted: {}", path.display()),
                Err(e) => eprintln!("watch: {}: {}", path.display(), e.message),
            }
        }
    }

    Ok(())
}

/// Filter out directories, hidden files, files inside `out_dir`, and files
/// that already match the target extension (preventing infinite watch loops).
pub fn should_convert(path: &Path, root: &Path, out_dir: Option<&Path>, target: Format) -> bool {
    if !path.is_file() {
        return false;
    }
    if let Some(od) = out_dir
        && path.starts_with(od)
    {
        return false;
    }
    let rel = path.strip_prefix(root).unwrap_or(path);
    for comp in rel.components() {
        if let std::path::Component::Normal(s) = comp
            && s.to_string_lossy().starts_with('.')
        {
            return false;
        }
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && ext.eq_ignore_ascii_case(target.ext())
        && out_dir.is_none()
    {
        return false;
    }
    true
}

/// Compute the mirrored output path inside `out_dir` preserving relative dirs.
pub fn resolve_output_path(path: &Path, root: &Path, out_dir: &Path, target: Format) -> PathBuf {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let mut out = out_dir.to_path_buf();
    if let Some(parent) = rel.parent()
        && !parent.as_os_str().is_empty()
    {
        out.push(parent);
    }
    let stem = rel.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
    out.push(format!("{stem}.{}", target.ext()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn resolves_mirrored_output_path() {
        let root = Path::new("/tmp/src");
        let out_dir = Path::new("/tmp/out");
        let file = Path::new("/tmp/src/sub/notes.md");
        assert_eq!(
            resolve_output_path(file, root, out_dir, Format::Html),
            PathBuf::from("/tmp/out/sub/notes.html")
        );
    }

    #[test]
    fn skips_hidden_output_dir_and_same_extension() {
        let base = std::env::temp_dir().join(format!("smelt-watch-test-{}", std::process::id()));
        let out = base.join("out");
        let hidden = base.join(".hidden.md");
        let same = base.join("a.html");
        let good = base.join("b.md");
        let inside_out = out.join("c.md");
        let _ = fs::create_dir_all(&out);
        for f in [&hidden, &same, &good, &inside_out] {
            fs::write(f, "x").expect("write test file");
        }

        assert!(!should_convert(&hidden, &base, None, Format::Html));
        assert!(!should_convert(&same, &base, None, Format::Html));
        assert!(!should_convert(
            &inside_out,
            &base,
            Some(&out),
            Format::Html
        ));
        assert!(should_convert(&good, &base, Some(&out), Format::Html));
        assert!(should_convert(&same, &base, Some(&out), Format::Html));

        let _ = fs::remove_dir_all(&base);
    }
}
