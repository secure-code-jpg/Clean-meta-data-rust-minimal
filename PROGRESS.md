# plain-clean progress

## Format safety follow-up

- Retain the required EPUB 3 modification timestamp; refuse SQLite rewrites and concatenated or damaged ordinary gzip streams. Bound gzip validation to 512 MiB compressed and expanded, preserving compressed bytes for supported single members.
- Reject overflowing PAX lengths without panicking. Added synthetic parser and file-preservation regressions; GitHub checks pending.

## Twenty additional file types

- Added flat LibreOffice text, spreadsheet, presentation and drawing files, plus Visio drawings, stencils and templates. These use the existing Office property choices.
- Added draw.io, Krita, OpenEXR, SVGZ, Wavefront OBJ and MTL, Garmin TCX, XSPF, CUE, MP2, Ogg Speex, WavPack and Monkey’s Audio.
- Added desktop associations, retained-content notes, malformed input checks, repeated-cleanup tests and a mixed-folder test through the isolated preview worker and verified copy path.
- Reused the existing dependencies and kept the Wayland-only Flatpak permissions.
- [GitHub checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/runs/53147325856) passed all 110 tests. LibreOffice reopened the four generated flat documents with their text, cell or shape contents intact. Decoded MP2, Speex and WavPack audio and the pixels of generated Krita and OpenEXR images matched after cleaning. The remaining eleven types were tested with constructed fixtures.

## Cleanup controls and verification

- Added session-only category controls for common image formats, TIFF-based photos, PDFs, Office and OpenDocument, with a separate switch for the remaining formats.
- Preserved valid primary EXIF rotation and mirroring by default in JPEG, PNG and WebP. Added both byte orders, invalid tags, opt-out and repeat-pass checks.
- Added a verification pass before committing each output, with no preview text collection. Batch results distinguish verified writes, removed blocks, skips, failures and cancellation.
- Integrated the additional format filters and the optional forced rewrite. Aggregate archive property budgets now cover KMZ, 3MF and iWork. Bounded encoded 7z headers and checked LZMA2 expansion before decoding. ICO and CUR previews now discard filtered pixels and cap the aggregate image size.

## Format review

- Added OpenDocument templates (OTT, OTS, OTP, OTG), Office templates (DOTX, XLTX, POTX) and PowerPoint slide shows (PPSX). Recognition uses package declarations. M4B audiobooks have their own label.
- Added format-specific **What stays** notes and bounded UTF-16BE PDF text previews.
- Shared the box size checks and fixed-size edits across media formats. Preview skips untouched payloads. HEIC and AVIF readers check local data references and ranges before clearing metadata. Matroska and WebM checksums use little-endian storage.
- Capped EPUB property processing and removed duplicate comment buffers. No new dependencies or permissions.
- Regression tests cover synthetic containers and Office packages. Real-device photo and Office application compatibility checks are still pending.

## Implemented

- Dark-only Rust and egui window with a virtualized file list, a current metadata sidebar and cancellable work.
- A restricted process for selected metadata previews with bounded replies, time and memory.
- Reduced folder scan system calls, variable I/O buffers and queue updates limited to changed files. Completed jobs wake the UI immediately. Progress stays at one update per second.
- File manager **Open With** support for one or more files using Flatpak document forwarding.
- Portal-only selection, recursive folder scanning, save-copy and confirmed replacement commands.
- Documents include DOCX, XLSX, PPTX, ODT, ODS, ODP, ODG, ODF, ODC, ODI, ODM, DOC, XLS, PPT, PDF, RTF, HTML, EML, MBOX, ICS, vCard, RSS, Atom, Debian control text, patches, shell scripts, checksum notes, plain text, Open Board files, PostScript, subtitles, lyrics, SubRip, OPML, GPX, KML, FictionBook, AbiWord, COLLADA, PLY, STL, glTF, MOBI, torrents, ar and cpio. Outlook messages clear sender fields and keep the body.
- Images include JPEG, PNG, still and animated WebP, GIF, BMP, ICO, CUR, TGA, TIFF, DNG, camera RAW, RAF, JPEG XL, HEIC, AVIF, JPEG 2000, PSD, XCF, HDR, PFM, XPM, XBM, FITS, ILBM, DjVu, SVG, PBM, PGM, PPM and PAM.
- Audio includes native FLAC, AU, WAV, AIFF, AIFC, MP3, AAC, MIDI, Ogg Opus, Ogg Vorbis, CAF, DSF, DSDIFF, WMA and MOD, XM, S3M and IT titles. AVI, WMV and SWF are included with the containers.
- ZIP, EPUB, JAR, CBZ, KMZ, 3MF and iWork packages have container timestamps and comments removed. APKs are recognized and refused because rewriting ZIP metadata can invalidate their signatures. EPUB, KMZ, 3MF and iWork also clear selected property text. Ordinary gzip validates a bounded single member without storing decompressed bytes; bzip2, xz, zstd, ustar and 7z do not unpack payloads. MP4, MOV and M4A user-data boxes are cleared in place. 3GP and M4V are refused. Matroska and WebM tags are blanked without entering clusters. ISO 9660 volume names are blanked. TTF, OTF and WOFF names are cleared. SQLite databases, Flatpak bundles, KeePass databases and RAR archives are recognized and declined.
- Automated media and file-safety tests, locked dependencies, desktop metadata and Wayland-only Flatpak packaging.

## Verification

The [combined sample run](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/runs/53106850427) passed 97 Rust tests. GitHub compared decoded pixels for generated JPEG, PNG, WebP, HEIC and AVIF files, checked EXIF rotation and artist removal for the first three, reopened OTT, DOCX and ODT samples with LibreOffice and compared decoded MP4 and MKV frames. These generated examples do not cover every camera or office application.

See [Build Flatpak](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) for results by revision. The workflows run on GitHub. Manual desktop portal checks are tracked in [the verification guide](docs/TESTING.md).

## Remaining coverage

- Exercise real GNOME and KDE portal backends with writable and read-only selections.
- Expand unusual photo and audio fixtures. Keep multi-picture JPEG and FLAC cue sheets disabled until their contents can be preserved.
- Evaluate [candidate libraries](PLAN.md) before taking on more audio tag families. `lzma-rs` is used only to decode 7z headers. Lofty is still research only.
