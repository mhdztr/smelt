# docs/PYPI.md -- PyPI publish runbook

`smelt` is distributed on PyPI as **`smelt-doc`** (because `smelt` and
`smelt-cli` are already claimed by unrelated packages). It uses `maturin` with
`bindings = "bin"` to ship the compiled Rust `smelt` binary directly inside
platform wheels with zero Python runtime code.

Installing `smelt-doc` puts the `smelt` command on `PATH`:

```sh
uv tool install smelt-doc
# or
pipx install smelt-doc
# or
pip install smelt-doc
```

## One-time PyPI Trusted Publishing (OIDC) setup

1. Sign in at https://pypi.org/manage/account/publishing/ (or TestPyPI at
   https://test.pypi.org/manage/account/publishing/).
2. Under **Add a new pending publisher**, enter:
   - PyPI Project Name: `smelt-doc`
   - Owner: `mhdztr`
   - Repository name: `smelt`
   - Workflow name: `release.yml`
   - Environment name: `pypi`
3. Confirm the GitHub repository environment `pypi` exists under
   **Settings -> Environments** (optionally add a required reviewer).

## Local wheel & sdist smoke test

```sh
uvx --from maturin maturin build --release --locked --out /tmp/smelt-dist
uvx --from maturin maturin sdist --out /tmp/smelt-dist
python3 -m venv /tmp/smelt-venv
/tmp/smelt-venv/bin/pip install --no-deps /tmp/smelt-dist/smelt_doc-*.whl
/tmp/smelt-venv/bin/smelt --version
```

## TestPyPI dry run

```sh
uvx twine upload --repository testpypi /tmp/smelt-dist/smelt_doc-*
```

## Release flow

1. Update `version` in root `Cargo.toml`, sync `Cargo.lock`
   (`cargo metadata --format-version 1 > /dev/null`), and add a matching
   `## [X.Y.Z] - YYYY-MM-DD` section to `CHANGELOG.md`.
2. Commit and push `main`, then push an annotated `vX.Y.Z` tag
   (`git tag -a vX.Y.Z -m "smelt vX.Y.Z" && git push origin vX.Y.Z`).
   You can also trigger a dry run manually via **Actions -> Release -> Run workflow**.
3. `.github/workflows/release.yml` runs:
   - `preflight`: verifies tag matches `Cargo.toml`, `CHANGELOG.md` has the
     section, and `Cargo.lock` is in sync.
   - `build-linux`: builds `x86_64`/`aarch64` glibc and static `musl` tarballs.
   - `build-wasm`: builds `smelt-wasm-web-pkg.tar.gz`.
   - `publish-release`: generates and checks `checksums.sha256` and publishes
     the GitHub Release with notes extracted from `CHANGELOG.md`.
   - `build-pypi-wheels`: builds Linux (`manylinux` x86_64/aarch64 +
     `musllinux_1_2` x86_64), macOS (`aarch64`), and Windows (`x64`) wheels and
     smoke-tests the native Linux wheels in a fresh venv.
   - `build-pypi-sdist`: builds the source distribution tarball.
   - `publish-pypi`: uploads wheels and sdist to PyPI via OIDC Trusted Publishing
     with `skip-existing: true`.
