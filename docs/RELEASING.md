# Releasing a new version

How to publish a new version of the track analyzer, so existing installs see **Update now…** on their Setup tab.
`main` is protected, so the version change goes through a pull request; publishing is pushing a tag.

Run the commands from the project folder (the repository root) in a terminal.

## 1. Pick the number

Versions look like `1.1.0`: major.minor.patch.

| What changed since the last release | Raise | Example from 1.1.0 |
|---|---|---|
| Fixes only | the last number | **1.1.1** |
| New features | the middle number, last back to 0 | **1.2.0** |
| Something that breaks how people use it | the first number, the others back to 0 | **2.0.0** |

The `## Unreleased` section at the top of `CHANGELOG.md` lists what changed.

## 2. Make the version pull request

```bash
git checkout main && git pull
git checkout -b release-1.2.0
```

Edit two files:

- `pyproject.toml`: `version = "1.1.0"` → `version = "1.2.0"`. (Since 2.0 this file is only the 1.x shim's stub, but it
  still holds the app's version: the release workflow and `update` read it.)
- `CHANGELOG.md`: `## Unreleased` → `## 1.2.0 (YYYY-MM-DD)`. This section becomes the release notes on GitHub, so
  read it through as a user would.

**Only if this release changes the genre list, the analysis or the models:** add a line to `AFTER` in
`crates/app/src/webjobs.rs` (and raise its length), so people who update get a button for the step they need:

```rust
const AFTER: [(&str, &[&str]); 3] = [("1.3.0", &["regenre"]), ("1.4.1", &["regenre"]), ("1.2.0", &["regenre"])];
```

| Step | Use it when the release… |
|---|---|
| `"regenre"` | changes the genre list or `dj_genres.json` (seconds) |
| `"rescan"` | changes the analysis itself (about half an hour per 500 tracks) |
| `"models"` | needs new or different analysis models |
| `"train"` | changes what the colour scale learns from |

Then commit and open the pull request:

```bash
git add pyproject.toml CHANGELOG.md
git commit -m "Version 1.2.0"
git push -u origin release-1.2.0
gh pr create --base main --title "Version 1.2.0" --body "Version 1.2.0"
```

(Add `crates/app/src/webjobs.rs` to the `git add` line if you changed `AFTER`.)

Wait for the checks (Windows, Linux, Docker) to pass (macOS runs too, but isn't required), then merge the pull request on GitHub.

## 3. Publish: push the tag

```bash
git checkout main && git pull
git tag v1.2.0 && git push origin v1.2.0
```

The **release** workflow (repository › **Actions**) runs the tests again, checks that the tag matches
`pyproject.toml` and that `CHANGELOG.md` has a `## 1.2.0` section, builds the program for macOS (Apple silicon), Linux and Windows
(`app.yml`), then publishes the release as **Latest**, with that section as its notes and a zip of the analyzer: the
launchers, `resources/`, and each system's program with its FFmpeg libraries in `bin/<system>/`. Beside the zip go
the three installers `app.yml` makes from the same programs (`scripts/package.sh`): `…-setup.exe`,
`…-macos-arm64.dmg` and `…_amd64.deb`; the release stops if one is missing. A macOS build can
wait a while for one of GitHub's Apple silicon runners. The Setup tab of existing installs asks
GitHub at most every 6 hours, so they see the update within that time.

## If the release workflow fails

Its log in **Actions** says why. Usually the tag doesn't match `version` in `pyproject.toml`, or `CHANGELOG.md` has
no `## 1.2.0 ` section (the space after the number matters: `## 1.2.0 (date)`). To try again:

```bash
git push --delete origin v1.2.0 && git tag -d v1.2.0
```

Fix the files in a new pull request, merge it, and push the tag again (step 3).

## Other releases on GitHub

- **`models-demucs-1`**: `htdemucs.onnx`, the Demucs model the app downloads the first time a track's loop ideas
  open (`DEMUCS_URL` and `DEMUCS_SHA256` in `crates/library/src/model_files.rs`). It's a prerelease, so it never
  becomes **Latest** (installs look for updates there). A new export goes up under a new tag (`models-demucs-2`), with
  both constants changed, so installs that point at the old file keep working.
- **`models-essentia-1`**: Essentia's model files (EffNet, MAEST and the heads), unchanged from essentia.upf.edu,
  with Essentia's LICENSE; Setup downloads them from here first (`MIRROR_BASE` and `MODEL_SHA256` in
  `crates/library/src/model_files.rs`). A prerelease, like Demucs'. New or changed model files go up under a new tag
  (`models-essentia-2`), with both constants changed.
- **`dsp-v…`**: 1.x's Rust module, which 1.x installs download by themselves. 2.0 doesn't use them, and there are no
  new ones; keep them while anyone may still run 1.x.
