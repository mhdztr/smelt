//! Packaging regressions for PyPI binary distribution via `maturin`.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

#[test]
fn pyproject_declares_maturin_bin_package_and_matches_workspace() {
    let root = repo_root();
    let raw = fs::read_to_string(root.join("pyproject.toml")).expect("pyproject.toml readable");
    let doc: toml::Value = toml::from_str(&raw).expect("pyproject.toml is valid TOML");

    assert_eq!(
        doc.get("build-system")
            .and_then(|v| v.get("build-backend"))
            .and_then(toml::Value::as_str),
        Some("maturin")
    );
    assert_eq!(
        doc.get("project")
            .and_then(|v| v.get("name"))
            .and_then(toml::Value::as_str),
        Some("smelt-doc")
    );
    assert_eq!(
        doc.get("project")
            .and_then(|v| v.get("readme"))
            .and_then(toml::Value::as_str),
        Some("README.md")
    );
    assert_eq!(
        doc.get("project")
            .and_then(|v| v.get("license"))
            .and_then(|v| v.get("file"))
            .and_then(toml::Value::as_str),
        Some("LICENSE")
    );
    assert_eq!(
        doc.get("tool")
            .and_then(|v| v.get("maturin"))
            .and_then(|v| v.get("bindings"))
            .and_then(toml::Value::as_str),
        Some("bin")
    );
    assert_eq!(
        doc.get("tool")
            .and_then(|v| v.get("maturin"))
            .and_then(|v| v.get("manifest-path"))
            .and_then(toml::Value::as_str),
        Some("crates/smelt-cli/Cargo.toml")
    );
}

#[test]
fn license_is_mitnc_1_1_and_pyproject_matches() {
    let root = repo_root();
    let license = fs::read_to_string(root.join("LICENSE")).expect("LICENSE readable");
    assert!(license.contains("SPDX-License-Identifier: LicenseRef-MITNC-1.1"));
    assert!(license.contains("Copyright (c) 2026 mhdztr"));

    let raw = fs::read_to_string(root.join("pyproject.toml")).expect("pyproject.toml readable");
    assert!(!raw.contains("OSI Approved :: MIT License"));
}

#[test]
fn legacy_aur_artifacts_are_removed() {
    let root = repo_root();
    assert!(!root.join("packaging/aur").exists());
    assert!(!root.join("docs/AUR.md").exists());
    assert!(!root.join("scripts/aur-update.sh").exists());
}
