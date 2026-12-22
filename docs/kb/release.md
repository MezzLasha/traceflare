# How this project ships

## Where work happens

These points are the maintainer's working agreement for agents. They are not stated in the repo's other
docs.

- Work happens in the fork **MezzLasha/traceflare** (git remote `fork`). Branch from `master`, push to
  `fork`, and open pull requests inside the fork with base `master`.
- The git remote `origin` is upstream **TraceFlareDev/traceflare**. Treat it as read only. A pull request
  to upstream needs the user's explicit go each time. Never push there.
- Refer to an issue in a pull request without a closing keyword (no `Fixes #N`), so merging does not close
  it. The repo's [PR template](../../.github/pull_request_template.md) suggests `Fixes #12`; the
  maintainer's instruction wins.
- Do not merge pull requests unless asked.
- Commit and PR conventions from the repo: [code-style.md](code-style.md), CONTRIBUTING.md. Checks to run
  first: [testing.md](testing.md).

## Branches and CI triggers

- `master` is the default branch and the only supported line (SECURITY.md: "Fixes go into the `master`
  branch"). CI runs on pull requests and on pushes to `main` and `master`
  ([`ci.yml`](../../.github/workflows/ci.yml)).
- Release workflow secrets are only available to `master` and `v*` tags
  ([releasing.md](../releasing.md), "Protecting the signing secrets").

## What a release is

Full procedure: [`docs/releasing.md`](../releasing.md). Design:
[release-builds design](../design/2026-12-15-release-builds-design.md). Summary:

- The version is `version` under `[workspace.package]` in the root `Cargo.toml`. A release tag is
  `vMAJOR.MINOR.PATCH` and must equal it. `scripts/release-version.sh [vX.Y.Z]` prints or checks it.
- Pushing a `v*` tag runs [`release.yml`](../../.github/workflows/release.yml): it builds macOS,
  Windows and Linux and creates a **draft pre-release**. It never publishes; a person reviews and
  publishes the draft. Every release is marked pre-release.
- A manual run of the workflow is a dry run: it builds, signs and notarizes, uploads workflow artifacts
  and creates no release. Do the dry run on `master` first.
- Files per release: `traceflare-<version>-macos-universal.dmg` (Developer ID signed, notarized,
  stapled), `traceflare-<version>-windows-x86_64.zip` (unsigned), `traceflare-<version>-linux-x86_64.tar.gz`
  (glibc 2.39 or newer), and `SHA256SUMS`.
- Signing secrets live in the `release` environment (see [security.md](security.md)). The maintainer
  reviews and publishes the draft, and a tag ruleset limits who may create `v*` tags (releasing.md). As a
  working agreement, an agent does not tag, publish or touch secrets unless asked.
- Release notes: GitHub generates them for the draft (`--generate-notes` in `release.yml`). A changelog
  file: none in the repo.
- The 0.1.0 pre-release was built under the name IsolateScope; the project was then renamed to TraceFlare
  (README "Install", [decisions.md](decisions.md)). The version in `Cargo.toml` today is still 0.1.0.

## Unknown

- When to cut the next release and who decides: unknown.
- Version bump policy beyond the tag format: unknown.
- Windows signing, MSI or MSIX, AppImage, `.deb`, Homebrew and an in-app update check are planned and not
  built (design §12.2, release-builds design non-goals).
- Whether the fork has its own Actions secrets or runs `release.yml`: unknown.
