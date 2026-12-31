# plain-clean progress

## Implemented

- Dark-only Rust and egui window with a virtualized file list, a current metadata sidebar and cancellable work.
- File manager **Open With** support for one or more files using Flatpak document forwarding.
- Portal-only selection, recursive folder scanning, save-copy and confirmed replacement commands.
- Documents include DOCX, XLSX, PPTX, ODT, ODS, ODP, ODG, ODF, ODC, ODI, ODM, DOC, XLS, PPT, PDF, RTF, HTML, EML, MBOX, ICS, vCard, RSS, Atom, Debian control text, patches, shell scripts, checksum notes, plain text, Open Board files, PostScript, subtitles, lyrics, SubRip, OPML, GPX, KML, FictionBook, AbiWord, COLLADA, PLY, STL, glTF, MOBI, torrents, ar and cpio. Outlook messages clear sender fields and keep the body.
- Images include JPEG, PNG, still and animated WebP, GIF, BMP, ICO, CUR, TGA, TIFF, DNG, camera RAW, RAF, JPEG XL, HEIC, AVIF, JPEG 2000, PSD, XCF, HDR, PFM, XPM, XBM, FITS, ILBM, DjVu, SVG, PBM, PGM, PPM and PAM.
- Audio includes native FLAC, AU, WAV, AIFF, AIFC, MP3, AAC, MIDI, Ogg Opus, Ogg Vorbis, CAF, DSF, DSDIFF, WMA and MOD, XM, S3M and IT titles. AVI, WMV and SWF are included with the containers.
- ZIP, EPUB, JAR, APK, CBZ, KMZ, 3MF and iWork packages have container timestamps and comments removed. EPUB, KMZ, 3MF and iWork also clear selected property text. Gzip, bzip2, xz, zstd, ustar and 7z are handled without unpacking their payloads. MP4, MOV and M4A user-data boxes are cleared in place. 3GP and M4V are refused. Matroska and WebM tags are blanked without entering clusters. ISO 9660 volume names are blanked. TTF, OTF and WOFF names and SQLite header ids are cleared. Flatpak bundles, KeePass databases and RAR archives are recognized and declined.
- Automated media and file-safety tests, locked dependencies, desktop metadata and Wayland-only Flatpak packaging.

## Verification

See [Linux checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) for results by revision. The workflows run on GitHub. Manual desktop portal checks are tracked in [the verification guide](docs/TESTING.md).

## Remaining coverage

- Exercise real GNOME and KDE portal backends with writable and read-only selections.
- Expand unusual photo and audio fixtures. Keep multi-picture JPEG and FLAC cue sheets disabled until their contents can be preserved.
- Evaluate [candidate libraries](PLAN.md) before taking on more audio tag families. `lzma-rs` is used only to decode 7z headers. Lofty is still research only.
