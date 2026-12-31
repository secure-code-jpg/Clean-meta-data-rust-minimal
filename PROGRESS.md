# plain-clean progress

## Implemented

- Dark-only Rust and egui window with a virtualized file list, a current metadata sidebar and cancellable work.
- Portal-only selection, recursive folder scanning, save-copy and confirmed replacement commands.
- JPEG, PNG, still WebP, GIF and native FLAC filters.
- Automated media and file-safety tests, locked dependencies, desktop metadata and Wayland-only Flatpak packaging.

## Verification

See [Linux checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) for results by revision. The workflows run on GitHub. Manual desktop portal checks are tracked in [the verification guide](docs/TESTING.md).

## Remaining coverage

- Exercise real GNOME and KDE portal backends with writable and read-only selections.
- Expand unusual photo and audio fixtures. Keep multi-picture JPEG, animated WebP and FLAC cue sheets disabled until their contents can be preserved.
- Evaluate [candidate libraries](PLAN.md) for MP3, documents and video in that order.
