# Release Bear Player

Run the release checks from the repository root with Python 3.11 or later.
The checker reads local files. Its final readiness check also asks the
Git remote whether the proposed tag exists. It never tags, pushes or
publishes.

## Record changes

Add one file under `changes/` for each user-visible change. Give it a
distinct name such as `changes/023-help.md`. Use the headings below and
omit any empty section. Start each item with a dash and indent wrapped
lines by two spaces.

```markdown
## New

- Search the built-in guide even when offline.

## Changed

- Open the diagnostics folder from Help.

## Fixed

- Closing the update window cancels a download
  before it can open an installer.
```

The release tool groups these entries under New, Changed and Fixed in
filename order. Review the assembled text for repeated or outdated entries.

## Prepare the release

1. Set the version in [Cargo.toml](../Cargo.toml), refresh Cargo.lock and
   commit both. About and the status line use Cargo's version. The Debian
   packager reads the same manifest. The Windows packager passes Cargo
   metadata to Inno Setup and checks both the output and installed version.
2. Run the [full local checks](../DEVELOPMENT.md#verification) against the
   exact clean commit. Retain the test output. Check the tag spelling and
   review the notes.
3. Complete the [performance and redraw review](PLAYBACK-PERFORMANCE.md#pre-release-redraw-checks)
   on the release build of that commit. Retain the measurements with the
   test output. Hold the tag until the review passes. Repeat affected
   checks if the candidate changes.

```sh
tag=v$(python3 -c '
from tools.release import ROOT, version
print(version(ROOT))')
python3 tools/release.py --tag "$tag"
```

3. Check the protected `v*` ruleset, `release` environment restrictions
   and both [signing secrets](../DEVELOPMENT.md#signing-and-update-verification).
   Review the previous installer hashes in `tools/upgrade.py` and manual
   upgrade notice in `tools/publish.py`. Confirm the tag is unused locally
   and on origin. Obtain release approval before pushing the new tag on
   the tested commit. Never move, delete or reuse a version tag.

The production gate uses native test records for the final signed build,
as described below. A local candidate rehearsal can catch packaging errors
earlier. Retain any rehearsal records separately from the final receipts.

## Rehearse a local candidate

1. Follow the [packaging instructions](../DEVELOPMENT.md) on each platform.
   Collect the following files from the same commit in `target/candidate/`.
   Keep the version stamp beside the Windows installer. The packaging script
   writes it after checking the setup executable's version.

| Target | Candidate files |
| --- | --- |
| Windows x64 | `bear-player-setup.exe` and `bear-player-setup.exe.version` |
| Linux amd64 | `bear-player_VERSION_amd64.deb` |
| Linux ARM64 | `bear-player_VERSION_arm64.deb` |

2. On Linux with `dpkg-deb`, create the test record once. The command
   records the commit, tag and each candidate's SHA-256. All test results
   begin as `pending`.

```sh
python3 tools/release.py --tag "$tag" --candidate target/candidate \
  --template > target/release-tests.json
```

3. In disposable environments on each target, record the operating system,
   its version and the older Bear Player version used for the upgrade.
   Confirm a clean install launches and opens a file. Upgrade from the
   older version and check About, playback and saved settings. Uninstall
   and verify removal of the executable and application registration.
   Set `install`, `upgrade` and `uninstall` individually to `pass` only after
   those checks succeed. Set `full_check` to `pass` after the full gate
   passes. Keep the record with the test output outside the Git tree.

```sh
python3 tools/release.py --tag "$tag" --candidate target/candidate \
  --evidence target/release-tests.json --ready > target/notes.md
```

## Verify final files

The [Desktop workflow](../.github/workflows/build.yml) starts on a protected
tag push. Check that the tag exactly matches the version in both Cargo files.
For example, use `v0.6.8` for 0.6.8. Creating a GitHub release manually
would expose incomplete downloads to the stable update checker.

1. Run the Windows and Linux test suites, the native Windows title bar
   check, large media cases and Debian compatibility matrix. On Windows
   also exercise a theme change, Follow system theme, Windows contrast
   mode, fullscreen and return from Alt+Tab in the visual review.
2. The `release` environment signs the Windows binary, installer and
   uninstaller with timestamps and signs the three installer hashes. A
   clean install checks the setup identity, installed player and removal.
3. Separate native Windows x64 and Linux amd64 and ARM64 runners download
   those same assets. Each fetches its pinned 0.6.7 installer from GitHub
   and checks its digest before use. Windows also checks the old signer,
   upgrades a custom installation in place, checks the new signatures,
   verifies playback position, preferences and file associations and
   removes the app. Linux checks clean installation and upgrade, runs
   D-Bus playback controls and checks removal. Saved profiles and playlists
   must survive. Keep all three `native-*` JSON receipts with the run logs.
4. The publisher validates the receipts against the tag, commit and exact
   setup hashes, verifies the signed list and prepares all nine files and
   release notes. It uploads to a draft, checks GitHub's asset names,
   sizes, URLs and SHA-256 digests and then publishes. The final check
   repeats on the public record. Only this job has release write access.

For a transient outage, rerun the failed jobs on the original tag.
The workflow can resume its matching unpublished draft. An unrelated
draft, changes to the release text or assets outside the expected set
stop the operation. Investigate failed checks before retrying. If a code
fix is needed, issue a new tested version. An already published release
is never rewritten by the workflow.

Repeat local checks on the files downloaded from GitHub.

```sh
python3 tools/release.py --tag "$tag" --artifacts target/verified
```

The final check needs OpenSSL and `dpkg-deb`. It requires the setup program,
both Debian packages, the standalone Windows player, the public certificate,
the licence, third-party notices, the signed update list and `SHA256SUMS`.
The public hashes cover every other artifact using its exact release
filename. The signed list must agree with the version, all three installer
hashes and the certificate built into the player. A setup version stamp
belongs only with local candidate evidence.

Check the final release page and download links. Retain the reviewed
notes in the change log, then remove only the included fragments in a
follow-up commit before preparing the next release.

## Preview builds

Use a Cargo version such as `0.6.7-rc.1` with the matching tag
`v0.6.7-rc.1`. The publisher marks the GitHub release as a prerelease
and leaves the latest stable release in place. Describe any outstanding
validation in the notes. A preview does not count as evidence for a stable
release.

The asset filenames keep the Cargo version. The Debian control field
uses `0.6.7~rc.1` so that package managers rank it below `0.6.7`.
Windows uses the numeric core for its fixed version fields and shows
the complete candidate version in the installation record. Update
checks accept only published stable releases, including the final
version of the installed candidate.
