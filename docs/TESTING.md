# Verification

GitHub Actions is the build and test environment. The workflow checks the manifest, license, lockfile, source formatting, all Rust targets and Clippy. A separate job builds an x86_64 Flatpak from the locked crates, installs it, checks its permissions and launches its exported desktop entry with two synthetic files through GIO under Sway on a headless Wayland output. The runner checks the screenshot for the two-file count, the selected filename and the previewed camera comment using Tesseract. It also checks that the original file hashes are unchanged. Tesseract runs only on GitHub and is excluded from the Flatpak. The build ZIP contains just the Flatpak. Published releases offer the checksum as a separate download. The idle sample, when available, covers a short period on a CI runner.

The [fixture directory](../tests/fixtures) stores tiny hex-encoded images and silent FLAC, MP3, Opus and Vorbis clips. The tests insert synthetic tags, compare the filtered bytes with the expected payload and verify a second cleaning pass changes nothing. The filesystem tests use disposable directories. The Office tests construct synthetic packages for all supported document, template and slideshow types, compare retained content, and reject risky entries. They do not validate rendering in desktop office suites.

The integration tests start the same preview worker as the app using synthetic files and check that an input changed after discovery is rejected. An isolated test process installs the syscall filter and checks that opening a path and creating a socket fail. Other tests cover malformed and excessive replies, cancellation, skipped entries, deduplication and unchanged replacements. The Flatpak check verifies the worker under the installed sandbox.

## Scan and preview measurements

Two GitHub test runs compared the scan against commit `e800aa7` on the same runner within each run. Each version scanned a local folder of 2,500 small synthetic PGM files 13 times in the default Cargo test profile. [Run one](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/runs/53053639437/job/164281699612) measured median times of 30.47 ms before and 23.84 ms after. [Run two](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/runs/53054139657/job/164283325271) measured 43.09 ms and 30.54 ms. The second run also timed 21 isolated previews of one tiny PGM file, including process startup and shutdown. The median was 2.54 ms.

These are local filesystem measurements using synthetic files. Real portal I/O, whole-file processing and rendering costs vary. The benchmarks ran on a review branch and add no work to regular builds.

## Real desktop checks

Use only disposable copies. Test on a Wayland desktop with a working file chooser backend.

1. Run `flatpak info --show-permissions io.github.secure_code_jpg.plain-clean`. Confirm Wayland is the only requested socket and no home, device, network or IPC grant appears.
2. Use **Open With → plain-clean** on a single image and then a multiple selection. Verify the files appear directly without another chooser or a write. Open two images from inside the app. Check camera, comment or GPS fields in the sidebar. Cancel the destination dialog and confirm no files changed.
3. Save a single copy under a new name. Try an existing name and confirm the app refuses to overwrite it. Reopen the saved file, inspect tags and check rotation, colors and playback.
4. Open a folder with nested media, hidden files, an unsupported document and a symlink. Save to a different folder. Check relative names, skip counts and duplicate handling. Cancel a large batch and check that finished files remain.
5. Decline the in-place prompt, then confirm on a disposable writable file. Reopen and compare it with the backup. Repeat on a read-only grant and confirm the original survives.
6. Check that a missing portal causes a clear error. Confirm no direct file browser opens. Repeat the flow with GNOME and KDE backends.

Headless startup does not exercise a human granting or denying a portal request. Record backend and portal versions when reporting problems.

## Document templates and media

- Use an artificial OTT, OTS, OTP, OTG, DOTX, XLTX, POTX or PPSX with an author property. Save a copy, check that its type is unchanged, and reopen it in the authoring application. Check the styles and slide show behavior as applicable.
- Compare the decoded image before and after saving synthetic HEIC and AVIF files. Check a second pass for zero targeted blocks. The cleaner must refuse items that share bytes with metadata.
- Select a GPX file and confirm that **What stays** mentions coordinates. Inspect a template next and check that the note changes to describe document revisions.
- For the measured preview read count, run the GitHub test named `preview_skips_media_and_still_finds_metadata_after_it` with output enabled. The fixture uses a 4 KiB buffer and a 4 MiB audio payload. The test measures bytes read. It does not measure elapsed time.

## Cleanup controls

- Use a generated portrait with EXIF orientation 6, a camera name and an ICC profile. Keep ICC, remove EXIF and confirm the sidebar updates. Check rotation, retained ICC and removed camera name after saving. Repeat with orientation retention disabled.
- Check the independent toggles for PDF document information and XMP, then for Office core, application and custom properties. Cancel the options dialog and confirm that it leaves the current selection intact.
- Mix a tagged file, a clean file and a malformed file. Check that verified, skipped and failed counts match the row details. Cancel a longer batch and compare the cancelled count with pending rows.
- Confirm an excluded format is skipped even with forced rewriting enabled. Confirm changing options or selecting files does not grant additional Flatpak access.

## Additional formats

The extended integration suite creates all twenty sample types from scratch. It checks the sidebar worker, folder discovery with mixed-case extensions, preservation of the original, verified copies and a stable second pass. Additional cases cover wrong media lengths, damaged Ogg pages, oversized APEv2 tags, invalid OpenEXR offsets, concatenated SVGZ members, signed or malformed XML and macro-enabled Visio declarations.

For manual checks use disposable samples. Open cleaned files in their native applications. Inspect a Visio master and a Krita layer, compare an OBJ mesh with its MTL textures, and check that TCX routes, XSPF track locations and CUE indexes still match. The activity data and file paths in these formats may still identify the user.
