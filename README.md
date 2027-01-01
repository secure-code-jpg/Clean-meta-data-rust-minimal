# plain-clean

A small offline metadata cleaner for **Linux, Wayland and Flatpak**. Written in Rust with egui’s dark theme, independent of the desktop theme. Licensed under [GPL-3.0-only](LICENSE).

The only additional Flatpak permission is `--socket=wayland`. The desktop file portal handles both input and output. The app has no network, home, host filesystem, device, X11 or shared IPC permission.

## Install

Download `plain-clean.flatpak` and `plain-clean.flatpak.sha256` from the [latest release](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/releases/latest). Save them together and run `sha256sum -c plain-clean.flatpak.sha256` before installation.

On Mondays, [Weekly Flatpak](.github/workflows/weekly.yml) publishes the verified `main` build and its SHA-256 checksum if the build is new. Tuesday is a retry. Cleanup runs even without a new build and removes published releases older than two calendar months, keeping the latest release and every Git tag.

For a development build, open [Build Flatpak](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml) and select **Run workflow**. Leave **release_tag** blank. Extract the single `plain-clean.flatpak` file from the resulting ZIP within one day. Maintainers can publish both release downloads by running the workflow on `main` with a new version tag such as `v2.0`.

```sh
flatpak install --user flathub org.freedesktop.Platform//26.08
flatpak install --user --bundle ./plain-clean.flatpak
flatpak run io.github.secure_code_jpg.plain-clean
```

This assumes you have Flatpak, a configured Flathub remote, a Wayland session and a working XDG Desktop Portal file chooser. There is no published Flathub app. Check the GitHub repository, run and revision before trusting a build.

## Open from your file manager

Select one or more supported files, right-click and choose **Open With → plain-clean**. The first file in the list opens in the metadata sidebar without another file picker. Your originals stay unchanged until you explicitly confirm replacement. This does not change your default applications.

## Clean a file or folder

1. Select **Open files** for one or more files, or **Open folder** to scan visible files recursively. Each new selection replaces the list. The scan checks signatures and, for ZIP-based files, the filename extension. It skips unsupported entries, hidden descendants and symlinks.
2. Select a row. **Current metadata** shows the source size, removable blocks and readable fields. Binary or compressed fields may show only their type and size. For some formats, **What stays** explains which details can remain after cleaning, such as GPS tracks or document revisions. **Remove selected** drops a row from the list without deleting the file.
3. **Save clean copies** opens another portal. Pick a fresh filename for one file or an output folder for a batch. Batch copies preserve relative subfolders and add `-clean`, then a number if needed. Existing files are never overwritten in this mode.
4. Alternatively, **Replace originals** asks for confirmation and affects every listed file. Keep backups. A read-only grant, a hard link or a portal that cannot rename a temporary sibling can prevent replacement. Use copies in that case.
5. Check the batch summary for verified outputs, removed blocks, skipped files, failures and any cancelled work. Select a row for details. The sidebar shows the source after saving a copy and reloads the selected original after replacement.

Cancel stops pending work. Completed files stay saved.

## Cleanup options

Open **Options** to choose which tags to remove. **Apply** refreshes the preview and applies the selection to the whole list. **Defaults** selects all removal categories and keeps orientation. Settings last for this session. Unchecked fields may contain private information.

| Files | Controls |
| --- | --- |
| JPEG, PNG, WebP and PNG inside ICO/CUR | EXIF and GPS, XMP and IPTC, ICC color profiles, JPEG comments and PNG text, other image tags |
| TIFF, DNG and TIFF-based camera RAW | Identifying tags and GPS, or XMP and IPTC |
| PDF | Document information and catalog XMP independently |
| Modern Office, Visio and OpenDocument | Core properties including OpenDocument metadata, Office application properties and custom properties |
| Remaining formats | One switch applies the standard cleaner to these files or skips them entirely |

Tags are selected as groups. For example, keeping EXIF can also retain camera serial numbers and GPS. A format-specific control applies only to the families listed above. Rewriting an Office package can also reset ZIP timestamps and comments.

**Keep EXIF rotation and mirroring** is on by default. For JPEG, PNG and WebP, plain-clean keeps a minimal tag if the image needs a non-default orientation. It does not rotate or re-encode pixels. TIFF retains the existing orientation field. Color may change if an ICC profile is removed.

**Rewrite files with no selected metadata** is off by default. Enable it only if you need a copy or replacement even when no selected tags are present. Rewriting can change bytes, permissions or timestamps. Excluded formats are always skipped.

Every saved file is checked before the application reports success or replaces an original. A second pass checks the detected format, retained orientation values and absence of selected blocks. It adds read and parsing work. It cannot guarantee that an image renders identically, a document opens in all readers or every identifying detail was found.

## Coverage

The table lists what each cleaner removes and what it preserves. Some entries are recognized only so the app can explain why it cannot clean them. Unsupported variants can appear in the list and return an error when inspected or cleaned.

| Input | Removed | Preserved or declined |
| --- | --- | --- |
| JPEG, including progressive | EXIF and GPS, XMP, IPTC, ICC, comments, embedded thumbnails and other application data | Preserves coded scans, color transform and orientation by default. Rejects MPF and trailing data. |
| PNG | Text, XMP, EXIF, ICC, physical dimensions, time and unrecognized ancillary chunks | Checks CRCs. Preserves image, palette, transparency, standard rendering and animation chunks. |
| Still and animated WebP | EXIF, XMP, ICC and private chunks | Rewrites RIFF length and feature flags. Keeps animation frames. A still image marked as animated is rejected. |
| GIF | Comments and application extensions other than recognized loop controls | Keeps frames, delays, looping and rendered text. |
| Native FLAC | Vorbis comments, pictures, application blocks, padding and seek tables | Keeps STREAMINFO and coded audio. Declines cue sheets and common appended tags. Removing seek tables may slow seeking. |
| PBM, PGM, PPM, PAM | Netpbm comments | Keeps raster bytes and rendering fields. Accepts a single image. |
| AU | Header annotation | Keeps the encoded audio. |
| WAV | INFO and associated-data lists, Broadcast Wave metadata, XML, ID3 and known ancillary chunks | Keeps format, samples and unrecognized chunks. Rejects unsupported list types. |
| AIFF, AIFC | Name, author, copyright, comments, annotations, application and ID3 chunks | Keeps the sound data, format, markers and loop information. |
| MP2, MP3 | Leading ID3v2 tags, trailing ID3v1 and APE tags | Checks the layer, rate and length of MPEG Layer II or III frames. Rejects unrecognized trailers and free-format streams. |
| Ogg Opus, Ogg Vorbis, Ogg Speex (.spx) | Vendor, comments and pictures in the comment packet | Uses empty fields and zero padding to preserve page offsets. Checks page CRCs. Rejects chained and multiplexed streams. |
| WavPack (.wv), Monkey’s Audio (.ape) | Trailing APEv2 and ID3v1 tags | Checks the audio boundary first. WavPack 4.x block layout and modern APE descriptors only. Embedded wrappers remain. |
| XSPF | Playlist creator, annotation and date | Preserves track artists, titles, locations, extensions and links. |
| CUE audio sheets | Performer, songwriter, ISRC, catalog and selected REM fields including comments | Keeps track numbers, titles, filenames, index timing and playback directives. |
| DOCX, XLSX, PPTX, DOTX, XLTX, POTX, PPSX | Standard core, app and custom properties in `docProps/` | Preserves other package contents. Resets ZIP entry timestamps when repacking. |
| ODT, ODS, ODP, ODG, ODF, ODC, ODI, ODM, OTT, OTS, OTP, OTG | Properties in `meta.xml` | Preserves the document content, styles and embedded objects. |
| Visio drawings (.vsdx), stencils (.vssx) and templates (.vstx) | Core, application and custom properties using the Office options | Checks the content type. Pages, shapes, masters and embedded data remain. |
| Flat LibreOffice documents (.fodt, .fods, .fodp, .fodg) | Top-level document metadata using the Office core option | Preserves the XML body, styles, annotations and embedded content. |
| draw.io (.drawio) | Editor host, agent, modification time and etag on the file wrapper | Keeps page names, IDs, links and compressed or plain diagram data. |
| Krita (.kra) | Author fields, initial creator, editing time, edit count, dates and ZIP metadata | Preserves layers, previews, title, license and embedded image tags. |
| OpenEXR (.exr) | Zeroes selected text, location and time attributes including owner, comments and capture date | Single-part scanline files only. Pixels, channel layouts and offsets stay intact. Zero coordinates are placeholders. |
| BMP | Resolution fields, an embedded ICC profile that does not overlap the pixels, and trailing bytes | Uncompressed and bitfield bitmaps only. Pixels are copied. |
| ICO, CUR | Metadata chunks inside embedded PNG images | Rebuilds the directory when a PNG shrinks. Bitmap images inside the icon are copied. |
| TGA | Image identifier, extension area, developer data and footer pointers | Requires a Truevision footer. Keeps the image, colormap and footer signature. |
| SVG | Comments, `<metadata>` elements, and Inkscape or Sodipodi editor attributes | Leaves drawing elements and their other attributes byte for byte. |
| Compressed SVG (.svgz) | SVG metadata and gzip header fields | Recompresses one recognized SVG member. Links, embedded files and scripts remain. |
| HTML | Comments outside scripts and styles, plus author, generator and similar meta tags | Does not reformat the page or change visible text. |
| RTF | Info, user, generator, revision, template and password groups | Copies the document body, including escaped braces. |
| MIDI | Text, copyright, track name, lyrics, markers, cue points and sequencer-specific events | Keeps notes, tempo, time signature and timing. |
| Gzip | Original filename, comment, extra field, modification time and source operating system | Ordinary gzip validates one member and keeps its compressed payload and trailer (512 MiB compressed and expanded limits). Concatenated members and trailing data are refused. Recognized SVG drawings use the SVGZ filter. |
| TAR | User and group ids and names, modification time, and selected pax records | POSIX ustar only. File contents, names and modes stay. Sparse archives are rejected. |
| EML | Transport and client headers such as `Received`, `Return-Path`, `Message-ID`, `User-Agent` and `X-*` | Keeps From, To, Subject, Date, MIME structure and the body. |
| MBOX | The same transport headers in each message | Keeps `From ` separators, message headers that are not in that list, and bodies. |
| ICS, vCard | `PRODID` and `X-*` properties, including folded lines | Keeps events, UIDs, names, phone numbers and addresses. |
| RSS | `generator`, `managingEditor`, `webMaster`, `lastBuildDate` and comments | Keeps titles, items and other elements. |
| Atom | `generator` and comments | Keeps entries and other elements. |
| Debian control, `.dsc` | `Maintainer`, `Uploaders`, `Changed-By` and `X-*` | Keeps package, version, file lists and checksums. Signed PGP armor is rejected. |
| ZIP | Archive and entry comments, extra fields and modification times | Stored and Deflate only. Names and payloads stay. A second pass copies the rewritten archive. |
| EPUB | Those ZIP fields, OPF comments, and creator, contributor, publisher, date, rights and selected `meta` properties | Keeps the package layout, text, images and the required EPUB 3 modification date. |
| JAR, CBZ | ZIP comments, extra fields and modification times | Does not edit manifests or `ComicInfo.xml`. A `.cbr` file that is a ZIP is cleaned the same way. |
| APK | None. Recognized and refused | ZIP metadata changes invalidate modern Android APK signatures. Archives containing a root `AndroidManifest.xml` are refused even if renamed. |
| bzip2, xz | None. These streams have no filename or time field | The header is checked and the compressed bytes are copied. They are not decompressed. |
| Zstd | Skippable frames | Compressed frames are copied without decompression. |
| MP4, MOV, M4A, M4B | `udta`, `meta` and XMP `uuid` boxes, plus creation and modification times | Boxes become `free` so sample offsets stay valid. Protected M4P, 3GP and M4V are refused. Audio and video samples stay encoded. Chapter markers stored in user data may be lost. |
| PDF | Document info and catalog XMP | Rewrites the file. Encrypted and signed PDFs are refused. Page content stays. |
| TIFF, DNG | Identifying tags, GPS and selected EXIF values | Tag entries and pixel offsets stay. BigTIFF is refused. |
| CR2, NEF, ARW, ORF, RW2, PEF, SRW | The same identifying TIFF values | Pixel offsets stay. The camera label remains when the brand bytes are not one of those values. |
| RAF | The camera id, and APP1, APP2, APP13 and comment data in the embedded JPEG | Sensor bytes stay. |
| CR3 | `udta` and XMP `uuid` boxes, plus creation and modification times | The `meta` box and samples stay at the same offsets. |
| PSD, PSB | IPTC, XMP, EXIF, thumbnail, caption and similar image resources | Pixel and layer sections stay. |
| XCF | Tattoo and parasite properties | Other properties and pixels stay. |
| HDR, PFM | Header comments, and the Radiance `SOFTWARE` line | Resolution and samples stay. |
| XPM, XBM | C comments | The bitmap text stays. |
| JPEG 2000 | Top-level `xml ` and `uuid` boxes | Those boxes become `free`. The codestream stays. |
| FITS | Author, creator, origin, observer, object, date, telescope, instrument and reference cards | Other cards and the data unit stay. |
| ILBM, 8SVX | Annotation, author, name, text and copyright chunks | Those chunks become `PAD `. Samples stay. |
| AVI | `INFO` lists and `IDIT` | Renamed to `JUNK` in place, so index offsets stay. |
| CAF | `info` and `umid` chunks | Renamed to `free`. Audio stays. |
| DSF | A trailing ID3 or TAG block | The file ends at the metadata pointer. Samples stay. |
| DSDIFF | `DIIN` and `ID3` payloads | Chunk headers and samples stay. |
| MOD, XM, S3M, IT | The module title | Patterns and samples stay. |
| SWF | Metadata tags | Frames stay. An LZMA-compressed SWF is refused. |
| PostScript, EPS | Creator, recipient, dates, copyright, contact and operator comments | The page program stays. |
| ASS, SSA | Original script, translation, editing, timing and update fields | Dialogue and cues stay. |
| WebVTT | `NOTE` blocks | Cues stay. |
| SubRip `.srt` | Preamble notes and a cue whose text is only a short creation, author or generator line | Cue times and the remaining dialogue stay. Cues are not renumbered. |
| LRC | Artist, title, album, author and tool tags | Timed lyric lines stay. |
| OPML | Owner name, email, id and dates | Outlines stay. |
| Garmin TCX v2 | Recording application and activity device details | **Routes, times, health data and activity notes remain.** |
| Wavefront OBJ and MTL | Standalone comments | Geometry, materials, texture paths, inline comments and vertex color directives remain. |
| GPX | Author, email, link, copyright, time and keywords inside the first metadata block | Tracks and waypoints stay. |
| KML, KMZ | Author and email elements, and `href` on `link` | Placemarks and `when` times stay. KMZ also clears ZIP times and comments. |
| FictionBook | Author, program, source and history elements | Body text stays. |
| AbiWord | Creator, date, contributor, publisher, identifier and source metadata | Document text stays. |
| COLLADA | Author, tool, copyright, comments and source data | Geometry stays. |
| PLY | `comment` and `obj_info` lines | The vertex body stays. |
| STL | The ASCII solid name and the 80-byte binary header | Facets and triangle counts stay. |
| 3MF | Designer, author, copyright, application, dates and similar `metadata` values | Title and the mesh stay. ZIP times are cleared. |
| glTF, GLB | `generator`, `copyright` and `author` strings | Values are blanked in place so binary chunks do not move. |
| MOBI | The database name, Palm dates and selected EXTH fields | The book text stays. |
| Torrent | `comment`, `created by` and `creation date` | The `info` dictionary is copied unchanged. |
| ar, Debian binary package | Owner, group and modification time | Member bytes stay. |
| CPIO | User, group and modification time | File bytes stay. newc and odc only. |
| JPEG XL | Exif, XML and JUMBF boxes, including brob-wrapped copies | Codestream boxes stay at the same offsets. Raw codestreams are copied. |
| HEIC, AVIF | EXIF, XMP and XML items, plus `udta` and XMP boxes | The `meta` box and image items stay. Refuses external item references and metadata that overlaps other items or falls outside media data. |
| MKV, WebM | Titles, writing tools, tags, attachment names and covers, chapter names and dates | Clusters are copied. A leading parent CRC-32 is recomputed in little-endian order when its contents change. |
| AAC | Leading ID3 and trailing ID3v1 or APE tags | ADTS frames are copied. |
| WOFF | Copyright, designer and similar name IDs, plus metadata and private blocks | Family, subfamily and the other font tables stay. |
| TTF, OTF | The same name IDs | Family, subfamily, glyph outlines and other tables stay. The font checksum is updated. |
| WOFF2 | Metadata and private blocks | Name tables stay compressed and are not rewritten. |
| SQLite | None. Recognized and refused | Application identifiers and version fields can control file compatibility and schema migrations. |
| ISO 9660 | Volume, publisher, preparer, application and file-id fields, and the four volume dates | Primary and Joliet descriptors only. File names, directory records and the Joliet escape bytes stay. |
| DOC, XLS, PPT | Summary property streams and directory timestamps | The document stream is copied. Property streams keep their length. Other compound files are declined. |
| Outlook `.msg` | Sender, creator, transport and client property streams, plus matching fixed properties and directory times | Subject and body streams stay. Lengths stay. |
| Pages, Numbers, Keynote | Author, creator, comment and copyright strings in property lists | Title stays. Protobuf `.iwa` members and a nested `Index.zip` are not opened. |
| 7z | File creation, access and modification times, and the archive comment | Packed file bytes stay. Supported encoded headers (Copy, Deflate, LZMA or LZMA2) are rewritten uncompressed. LZMA2 chunks are checked against the declared expansion budget. |
| WMA, WMV, ASF | The file creation date, content description and extended attribute values | Packets and play duration stay. |
| DjVu | Author, creator, producer, dates, contributor and email in plain `ANTa` and `TXTa` chunks | Page chunks stay. BZZ-compressed `ANTz` and `TXTz` annotations are kept. |
| SHA256 | `#` comment lines | Hash lines are copied unchanged. |
| Patch | Format-patch sender, From, Date, Author, Message-ID, MIME, `Content-*` and `X-*` headers, plus file-header timestamps | Keeps the subject, commit message and diff body. |
| Shell | Full-line author, copyright, maintainer, generated, `$Id`, `$Header` and “written by” comments | Keeps the shebang and the script. |
| TXT | None | Printable text is skipped unless forced. Folder scans accept `.txt` only. |
| Open Board `.obf` | Non-empty `author_name`, `author_url`, `author_email` and `email` strings | Keeps the board name, buttons and labels. |
| Flatpak, KDBX, RAR, 3GP, M4V | None. These files are recognized and declined | Rewriting a bundle, a KeePass database or a RAR archive would break its checksums. 3GP and M4V are refused rather than cleaned as MP4. A RAR-based `.cbr` is declined; a ZIP-based `.cbr` is cleaned as CBZ. |

**Office cleaning is limited to document properties.** Comments, tracked changes, author names in revisions, previews, hidden cells, macros outside recognized locations and embedded media can still expose information. Use copies and open the results before sharing. Signed, encrypted and macro-enabled documents are outside the supported subset.

The new filters keep encoded audio samples and image pixels intact. **This tool targets embedded tags.** Filenames, visible content, audio, filesystem history, backups and hidden data in the media itself may still identify someone. Other formats are skipped. See [security and limits](SECURITY.md).

## Implementation

The preview skips untouched audio, video and image payloads in supported box-based containers. It checks edit ranges before reporting success. One background job handles portal dialogs and streaming I/O. It wakes the UI when it finishes. Progress is sampled at most once per second, with no idle polling timer. The file list draws only rows in view. Cleaning uses 4–64 KiB input and output buffers. Replacement records file identity changes without duplicating the queue.

When you select a file, a short-lived process reads its metadata under Linux seccomp and resource limits. It receives a read-only file and returns up to 48 rows of plain text. If isolation fails or a limit is exceeded, the preview stops. File identification and explicit cleaning still run in the main app’s Flatpak sandbox. A preview is not a safety check for the file. See [preview isolation](SECURITY.md#preview-isolation).

All compilation, testing and Flatpak packaging run on GitHub Actions. The [workflow](.github/workflows/check.yml) checks the locked dependencies, formats, tests and lints the Rust code. The Flatpak job vendors the pinned sources, builds offline, installs the bundle and checks its permissions and startup under a headless Wayland compositor.

[Packages and design](PLAN.md) · [Progress](PROGRESS.md) · [Manual checks](docs/TESTING.md) · [Contributor instructions](AGENTS.md)
