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

## Check a release candidate

1. Set the version in [Cargo.toml](../Cargo.toml), refresh Cargo.lock and
   commit both. About and the status line use Cargo's version. The Debian
   packager reads the same manifest. The Windows packager passes Cargo
   metadata to Inno Setup and checks both the output and installed version.
2. Run the [full local checks](../DEVELOPMENT.md#verification) against the
   exact clean commit. Retain the test output. Check the tag spelling and
   review the notes.

```sh
tag=v$(python3 -c '
from tools.release import ROOT, version
print(version(ROOT))')
python3 tools/release.py --tag "$tag"
```

3. Follow the [packaging instructions](../DEVELOPMENT.md) on each platform.
   Collect the following files from the same commit in `target/candidate/`.
   Keep the version stamp beside the Windows installer. The packaging script
   writes it after checking the setup executable's version.

| Target | Candidate files |
| --- | --- |
| Windows x64 | `bear-player-setup.exe` and `bear-player-setup.exe.version` |
| Linux amd64 | `bear-player_VERSION_amd64.deb` |
| Linux ARM64 | `bear-player_VERSION_arm64.deb` |

4. On Linux with `dpkg-deb`, create the test record once. The command
   records the commit, tag and each candidate's SHA-256. All test results
   begin as `pending`.

```sh
python3 tools/release.py --tag "$tag" --candidate target/candidate \
  --template > target/release-tests.json
```

5. In disposable environments on each target, record the operating system,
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

6. Review the evidence and obtain release approval before creating the
   approved public tag. Use exactly `v` followed by the Cargo version on
   the tested commit. Never move a tag, force an update or reuse a version.
   If a tag already exists, select a new version and test that build.

## Verify final files

Publishing a release starts the
[Desktop workflow](../.github/workflows/build.yml).
The [signing configuration](../DEVELOPMENT.md#signing-and-update-verification)
uses the `release` environment and Bear Torrent’s public certificate.
Before publishing, check the tag restrictions, both environment secrets and
the one-time manual update note for users on 0.6.7 and earlier.
The production signing environment signs the final builds. Candidate
checks precede publication. Final artifact checks happen before uploading
assets to the published release. These checks also run locally on a
directory containing the downloaded assets.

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
`v0.6.7-rc.1`. Mark the GitHub release as a prerelease and leave the
latest stable release in place. Describe any outstanding validation in
the notes. A preview does not count as evidence for a stable release.

The asset filenames keep the Cargo version. The Debian control field
uses `0.6.7~rc.1` so that package managers rank it below `0.6.7`.
Windows uses the numeric core for its fixed version fields and shows
the complete candidate version in the installation record. Update
checks accept only published stable releases, including the final
version of the installed candidate.
