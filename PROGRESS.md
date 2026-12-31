# plain-clean progress

## Implemented

- Dark-only Rust and egui window with a virtualized file list, a current metadata sidebar and cancellable work.
- File manager **Open With** support for one or more files using Flatpak document forwarding.
- Portal-only selection, recursive folder scanning, save-copy and confirmed replacement commands.
- Documents include DOCX, XLSX, PPTX, ODT, ODS, ODP, DOC, XLS, PPT, PDF, RTF, HTML, EML, MBOX, ICS, vCard, RSS, Atom, Debian control text, patches, shell scripts, checksum notes, plain text and Open Board files.
- Audio includes native FLAC, AU, WAV, AIFF, AIFC, MP3, AAC, MIDI, Ogg Opus and Ogg Vorbis.
- Images include JPEG, PNG, still and animated WebP, GIF, BMP, ICO, CUR, TGA, TIFF, DNG, JPEG XL, HEIC, AVIF, SVG, PBM, PGM, PPM and PAM.
- ZIP, EPUB, JAR, APK and CBZ have container timestamps and comments removed. EPUB also drops selected OPF properties. Gzip, bzip2, xz, zstd and ustar are handled without unpacking their payloads. MP4, MOV and M4A user-data boxes are cleared in place. Matroska and WebM tags are blanked without entering clusters. ISO 9660 volume names are blanked. WOFF names and SQLite header ids are cleared. Flatpak bundles and KeePass databases are recognized and declined.
- Automated media and file-safety tests, locked dependencies, desktop metadata and Wayland-only Flatpak packaging.

## Verification

See [Linux checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) for results by revision. The workflows run on GitHub. Manual desktop portal checks are tracked in [the verification guide](docs/TESTING.md).

## Remaining coverage

- Exercise real GNOME and KDE portal backends with writable and read-only selections.
- Expand unusual photo and audio fixtures. Keep multi-picture JPEG and FLAC cue sheets disabled until their contents can be preserved.
- Evaluate [candidate libraries](PLAN.md) before taking on more audio tag families. PDF, TIFF, JPEG XL, HEIC, AVIF, Matroska, AAC, WOFF and SQLite now have a bounded cleaner.
