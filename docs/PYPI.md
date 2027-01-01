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

1. Create a PyPI account at https://pypi.org/account/register/ (and optionally
   a TestPyPI account at https://test.pypi.org/account/register/).
2. Under **Your account -> Publishing -> Add a new pending publisher**, enter:
   - PyPI Project Name: `smelt-doc`
   - Owner: `mhdztr`
   - Repository name: `smelt`
   - Workflow name: `release.yml`
   - Environment name: `pypi`
3. In GitHub repository **Settings -> Environments**, create an environment
   named `pypi` (optionally requiring manual approval before publishing).

## Local wheel smoke test

```sh
pip install maturin
maturin build --release --out dist
pip install --force-reinstall dist/smelt_doc-*.whl
smelt --version
```

## TestPyPI dry run

```sh
maturin build --release --out dist
twine upload --repository testpypi dist/smelt_doc-*
```

## Release flow

1. Bump `version` in root `Cargo.toml` and update `Cargo.lock`.
2. Commit and push a `vX.Y.Z` tag.
3. `.github/workflows/release.yml` builds:
   - Linux `x86_64` / `aarch64` glibc and static `musl` tarballs
   - `smelt-wasm-web-pkg.tar.gz`
   - PyPI wheels (Linux manylinux `x86_64`/`aarch64`, macOS `aarch64`, Windows `x64`, and `sdist`)
4. `publish-pypi` uploads the wheels to PyPI via OIDC Trusted Publishing.
