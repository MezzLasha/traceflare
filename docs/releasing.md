# Releasing TraceFlare

A release is made by the Release workflow, [`.github/workflows/release.yml`](../.github/workflows/release.yml).
It builds the app for macOS, Windows and Linux and attaches the files to a GitHub release.

| File | What it is |
| --- | --- |
| `traceflare-<version>-macos-universal.dmg` | Universal (arm64 and x86_64) app, signed with a Developer ID, notarized and stapled |
| `traceflare-<version>-windows-x86_64.zip` | `traceflare.exe`, `LICENSE` and a README. Not signed |
| `traceflare-<version>-linux-x86_64.tar.gz` | Binary, desktop entry, icons and a README. Needs glibc 2.39 or newer |
| `SHA256SUMS` | SHA-256 of the three files above |

The workflow has two ways to start:

- **Push a tag `vX.Y.Z`.** The tag must equal the Cargo workspace version (`v0.1.0` for version
  `0.1.0`). The workflow builds everything, then creates a draft release.
  It never publishes: you review the draft and publish it yourself.
- **Run it by hand** (Actions tab, Release, Run workflow, or `gh workflow run Release --ref master`).
  This is a dry run: it builds, signs and notarizes everything and uploads the files as workflow
  artifacts, but it never creates a release. A manual run works only once the workflow file is on
  the default branch.

Published releases are full releases, so GitHub shows the newest one as "Latest" on the repository
page. To publish a test build without that, tick "Set as a pre-release" on the draft first.

## Cut a release

1. Set `version` under `[workspace.package]` in `Cargo.toml` (also update `Cargo.lock`, for example
   with `cargo check`), and merge the change to `master`. `scripts/release-version.sh` prints the
   version the workflow will use, and `scripts/release-version.sh vX.Y.Z` checks a tag against it.
2. Run the workflow by hand on `master` (the dry run above) and wait for the macOS, Windows and Linux jobs to pass.
   If GitHub cannot allocate an Apple silicon runner, use
   `gh workflow run Release --ref master -f intel_runner=true`. This builds and signs the same
   universal app. Intel runners can only execute the Intel slice, so on an Apple silicon Mac
   mount the resulting DMG and run
   `arch -arm64 "/Volumes/TraceFlare X.Y.Z/TraceFlare.app/Contents/MacOS/traceflare" --version`
   before publishing. Tag builds still use Apple silicon.
3. Download the `macos`, `windows` and `linux` artifacts from the run and check them:

   ```
   spctl --assess --type open --context context:primary-signature -v traceflare-X.Y.Z-macos-universal.dmg
   xcrun stapler validate traceflare-X.Y.Z-macos-universal.dmg
   codesign -dvv "/Volumes/TraceFlare X.Y.Z/TraceFlare.app"      # with the DMG mounted
   ```

   `spctl` should say `accepted` with `source=Notarized Developer ID`, `stapler` should say the
   validate action worked, and `codesign` should show an `Authority=Developer ID Application` line
   and the `runtime` flag. The workflow already checks these, so this is a second look at the
   files you will publish. Also open the app once, and run `traceflare --version` from the Windows and
   Linux files.
4. Tag and push:

   ```
   git tag vX.Y.Z && git push origin vX.Y.Z
   ```

5. When the workflow finishes, open the draft release on the Releases page. Check the generated
   notes and the four files, then publish it.

## Secrets

The macOS job runs in the `release` environment (see "Protecting the signing secrets" below) and
reads five of these secrets. Their values are never printed and never written to the workspace; the
keychain and the key file are deleted at the end of the job.

| Secret | What it holds | Where it comes from |
| --- | --- | --- |
| `MACOS_CERT_P12` | The Developer ID Application certificate with its private key, exported as a `.p12` file and base64 encoded | Keychain Access: select the certificate with its key, File, Export Items |
| `MACOS_CERT_PASSWORD` | The password chosen for that `.p12` export | Chosen at export time |
| `APPLE_API_KEY_P8` | The text of the App Store Connect API key (`.p8` file) used for notarization | App Store Connect, Users and Access, Integrations |
| `APPLE_API_KEY_ID` | The ID of that API key | The same page |
| `APPLE_API_ISSUER_ID` | The issuer ID of the account | The same page |
| `APPLE_TEAM_ID` | The Apple Developer team ID | Apple Developer account, Membership details. The workflow does not read it today, so it is not one of the five |

The name of the certificate holder is what Gatekeeper shows as the developer when someone opens the
app.

To encode the certificate for `MACOS_CERT_P12`, run `base64 -i cert.p12 | pbcopy` and paste the
result into the secret.

## Protecting the signing secrets

Repository-level secrets can be read by a workflow run on any branch that can push. To limit them to
releases, do this once in the repository settings:

1. Create an environment named `release` (Settings, Environments). The macOS job declares
   `environment: release`, so it is the only job that can read the secrets stored there.
2. In the environment's deployment branches and tags rules, allow only the branch `master` and the
   tag pattern `v*`.
3. Store the five macOS secrets (`MACOS_CERT_P12`, `MACOS_CERT_PASSWORD`, `APPLE_API_KEY_P8`,
   `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`) as environment secrets of `release`, then delete the
   repository-level copies.
4. Add a tag ruleset (Settings, Rules, Rulesets) for the pattern `v*` that restricts who can create
   those tags, so only maintainers can start a release build.

## Renewing the certificate

A Developer ID certificate lasts five years. Before it expires, create a new Developer ID
Application certificate in your Apple Developer account, export it again from Keychain Access with
its private key, and update `MACOS_CERT_P12` and `MACOS_CERT_PASSWORD`. Releases already published
keep working: the notarization ticket is stapled to the DMG. Run the dry run before the next tag.

## Troubleshooting

- **The Version job fails with "tag ... does not match Cargo version".** The tag must be
  `v` plus the version in `Cargo.toml`. Fix the version or the tag; to move a tag, delete it
  (`git tag -d vX.Y.Z && git push origin :refs/tags/vX.Y.Z`) and push it again.
- **Notarization is rejected.** The job prints the `notarytool` log. Read it for the files Apple
  objects to, usually a binary that is not signed with the hardened runtime and a secure timestamp.
  To read it again later, run `xcrun notarytool log <submission-id>` with the same API key.
- **The release job fails because the tag already has a release.** The workflow never overwrites a
  release, so the create step fails when a published release for the tag exists. Delete that release
  (and the tag if you want to rebuild from a new commit), then run it again. Re-running the workflow
  for a tag whose draft already exists may create a second draft; delete the extra one.
- **The signing step fails before the build.** Check that `MACOS_CERT_P12` is base64 of the `.p12`
  and that it holds the private key as well as the certificate. A certificate without its key
  cannot sign.
