# plain-clean design and libraries

## Implementation order

1. Draw the egui window with file selection on the left, current metadata on the right and actions below.
2. Wire open files, recursive folder selection, preview, remove from list, clear, save copies, confirm replacement and cancel.
3. Add one streaming filter per container. Start with JPEG and PNG, then still WebP, GIF and native FLAC.
4. Verify each format with tagged media, malformed files and a second pass. Exercise file operations, the Wayland window and the installed Flatpak permission set on GitHub Actions.

## Batch and selection rules

The options dialog sends the same category flags to the restricted preview process, the writer and the verification pass. A small local TIFF reader extracts orientation from EXIF without invoking a pixel decoder. Each file is rechecked through its open destination descriptor before commit. An unsuccessful check leaves an in-place source untouched. Per-file outcomes provide the batch totals.

## Direct dependencies

| Package | Purpose | Limits |
| --- | --- | --- |
| [eframe 0.38.1](https://docs.rs/eframe/0.38.1/eframe/) | Re-exports egui, hosts the window and draws via Glow | Default features disabled. Enable the standard font, Wayland and Glow. Mesa uses software rendering. |
| [ashpd 0.14.3](https://docs.rs/ashpd/0.14.3/ashpd/) | XDG FileChooser requests over the sandbox's portal bus | Only local file URIs are accepted. No picker fallback. |
| [url 2.5.9](https://docs.rs/url/2.5.9/) | Parse the URI returned by ashpd 0.14 | Require a local file URI and reject fragments, queries and relative paths. |
| [futures-lite 2.7.0](https://docs.rs/futures-lite/2.7.0/futures_lite/) | Wait for a portal response on the worker | No UI-thread blocking or separate application async runtime. |
| [rustix 1.1.7](https://docs.rs/rustix/1.1.7/rustix/fs/) | Directory-relative Linux file operations and preview resource limits | Use no-follow opens, exclusive creation, rename and cleanup. |
| [seccompiler 0.5.0](https://docs.rs/seccompiler/0.5.0/) | Install a Linux system call allowlist for the disposable preview worker | No JSON support. The app reports a failed preview if the filter cannot be installed. |
| [libc 0.2.192](https://docs.rs/libc/0.2.192/) | Linux syscall and flag constants for seccompiler | Already present in the lockfile. No direct C calls. |
| [kamadak-exif 0.6.2](https://docs.rs/kamadak-exif/0.6.2/exif/) | Decode common camera, location and time fields for the sidebar | Preview only. Limit input to the first sampled EXIF block. |
| [crc32fast 1.5.6](https://docs.rs/crc32fast/1.5.6/crc32fast/) | Verify PNG checksums while streaming each chunk | Check dropped chunks too. |
| [zip 9.10.1](https://docs.rs/zip/9.10.1/) | Read and rewrite ZIP containers, including Office, Visio and Krita packages | Stored and Deflate entries only, without extraction to disk. |
| [quick-xml 0.43.0](https://docs.rs/quick-xml/0.43.0/) | Read document properties and filter XML documents and playlists | Bound input size and depth. Never fetch external entities. |
| [lopdf 0.48.0](https://docs.rs/lopdf/0.48.0/) | Remove PDF document info and catalog XMP | Default features disabled. Refuse encrypted and signed files. Copy the original when nothing is removed. Cap input at 32 MiB. |
| [flate2 1.2.0](https://docs.rs/flate2/1.2.0/) | Inflate and deflate WOFF name tables, zlib SWF, SVGZ and raw Deflate 7z headers | `zlib-rs` only. WOFF2 name tables stay compressed. LZMA SWF is refused. |
| [lzma-rs 0.3.0](https://docs.rs/lzma-rs/0.3.0/) | Decode an LZMA or LZMA2 7z header so timestamps and the comment can be removed | Default features disabled. Packed file bytes are not decompressed. The cleaned header is stored uncompressed. LZMA2 chunks are preflighted. |

[Cargo.lock](Cargo.lock) pins transitive dependencies. The offline Flatpak build uses Cargo's checksums for every registry crate, including build tools such as `cc` and `find-msvc-tools` and the `thiserror` derive macros. Rust's standard library supplies the worker thread, atomics, bounded buffering and path handling. The project forbids unsafe code in its own crates. The runtime supplies Wayland and Mesa. No external tag-removal executables are invoked.

## Why the filters are local

[img-parts](https://docs.rs/img-parts/) and [metastrip](https://docs.rs/metastrip/) offer convenient whole-buffer APIs. Our filters operate directly on segments and chunks, without loading large media into RAM. Inspecting and cleaning use the same parsers. The preview discards output, decodes a bounded sample and reports the number of matching blocks. A cleaner drops entire selected blocks even if the preview cannot decode their tags.

## Additional formats in increasing order of complexity

1. PBM, PGM, PPM and PAM use a comment scanner that stops at binary raster boundaries.
2. AU uses the declared audio offset to skip the annotation.
3. WAV, AIFF and AIFC share a chunk filter with explicit byte order, alignment and length checks.
4. MP3 checks frame boundaries after removing supported leading and trailing tags.
5. Ogg Opus and Ogg Vorbis use a page checksum and packet parser to replace comments without shifting audio or setup data.
6. DOCX, XLSX, PPTX, ODT, ODS and ODP use bounded ZIP and XML parsing. Clean only standard property files and preserve other member contents.
7. BMP, ICO, CUR, footer-bearing TGA, SVG, HTML, RTF, MIDI, one-member gzip, ustar and RFC 5322 mail use local scanners. No new crates. Each one keeps the bytes that are not metadata and refuses a variant it cannot bound.

## Candidates for later formats

PDF is cleaned with lopdf. MP4, MOV and M4A use the local box walker rather than mp4ameta, so a metadata edit cannot move sample offsets. TIFF, JPEG XL, HEIC, AVIF, Matroska, WebM, AAC, WOFF and SQLite use the same local parsers. Camera RAW, Photoshop, XCF, Radiance, JPEG 2000, FITS, IFF, AVI, CAF, DSD, tracker modules, SWF, PostScript, subtitles, GPS and ebook containers, glTF, torrents, ar and cpio are also local parsers. No crate was added for that set. Zlib SWF reuses flate2. TTF, OTF, Outlook MSG, WMA, WMV, ASF, KML, STL, DjVu and SubRip use local parsers too. 7z headers may be LZMA, so `lzma-rs` decodes only that header. KMZ, 3MF and iWork reuse the ZIP rewriter. RAR, 3GP and M4V are recognized and refused.

Lofty is still research only and is not included in the build.

| Priority | Candidate | Before enabling writes |
| --- | --- | --- |
| More audio variants | [Lofty](https://docs.rs/lofty/) | Account for multiple tag families, album art, prefixes and trailers. Compare decoded sound and seek behavior. |

Each addition needs a supported subset, size and memory limits, exact removal tests, a second clean pass, and an explicit refusal path for variants the app cannot safely rewrite.

## References

[Flatpak sandbox permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html) · [XDG FileChooser](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html) · [PNG](https://www.w3.org/TR/png-3/) · [WebP](https://developers.google.com/speed/webp/docs/riff_container) · [GIF](https://www.w3.org/Graphics/GIF/spec-gif89a.txt) · [FLAC](https://www.rfc-editor.org/rfc/rfc9639.html)
