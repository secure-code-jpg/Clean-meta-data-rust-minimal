# plain-clean progress

## Implemented

- Dark-only Rust and egui window with a virtualized file list, a current metadata sidebar and cancellable work.
- File manager **Open With** support for one or more files using Flatpak document forwarding.
- Portal-only selection, recursive folder scanning, save-copy and confirmed replacement commands.
- Images include JPEG, PNG, still and animated WebP, GIF, BMP, ICO, CUR, TGA, SVG, PBM, PGM, PPM and PAM.
- Audio includes native FLAC, AU, WAV, AIFF, AIFC, MP3, MIDI, Ogg Opus and Ogg Vorbis.
- Documents include DOCX, XLSX, PPTX, ODT, ODS, ODP, DOC, XLS, PPT, RTF, HTML, EML, MBOX, ICS, vCard, RSS, Atom, Debian control text, patches, shell scripts, checksum notes, plain text and Open Board files.
- ZIP, EPUB, JAR, APK and CBZ have container timestamps and comments removed. EPUB also drops selected OPF properties. Gzip, bzip2, xz, zstd and ustar are handled without unpacking their payloads. MP4 user-data boxes are cleared in place. ISO 9660 volume names are blanked. Flatpak bundles and KeePass databases are recognized and declined.
- Automated media and file-safety tests, locked dependencies, desktop metadata and Wayland-only Flatpak packaging.

## Verification

See [Linux checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) for results by revision. The workflows run on GitHub. Manual desktop portal checks are tracked in [the verification guide](docs/TESTING.md).

## Remaining coverage

- Exercise real GNOME and KDE portal backends with writable and read-only selections.
- Expand unusual photo and audio fixtures. Keep multi-picture JPEG and FLAC cue sheets disabled until their contents can be preserved.
- Evaluate [candidate libraries](PLAN.md) for additional audio variants and PDF. MP4 metadata is handled locally; other video containers are still unsupported.
