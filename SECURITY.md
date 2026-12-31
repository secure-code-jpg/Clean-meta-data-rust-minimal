# Security and privacy

## Access boundary

The packaged application requests only the Wayland socket. It uses [FileChooser](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html) for input files, recursive input folders, a fresh output file or a batch destination directory. Choosing a folder grants access to its contents. The desktop [Documents portal](https://flatpak.github.io/xdg-desktop-portal/docs/documents-and-fuse.html) may retain grants between sessions. Clearing the in-memory list does not revoke them.

When you use **Open With**, Flatpak forwards selected local files via the Documents portal. The launcher passes each path separately. Startup only scans and previews files. Saving copies or replacing originals still requires an explicit action.

No drag-and-drop import, recent-file database, telemetry, shell-based cleaner, file content log or network permission. The desktop environment may independently keep recent selections. The application sees the fields it previews. Avoid sharing screenshots containing personal tags.

## File safety

- Use copies for valuable originals. New outputs use exclusive creation with mode 0600. Relative subdirectories are created with mode 0700. The filesystem and portal may impose additional restrictions.
- When the runtime document directory resolves to Flatpak’s fixed `/run/flatpak/doc` mount, open that mount directly. Open every user-selected directory component and file without following symlinks. Skip special files and symlinks. Check file identity, size, modification time and change time before writing and before accepting a result.
- For in-place work, refuse read-only modes and hard links. Write a random sibling, flush and sync, recheck both objects, then rename. There is no fallback to truncating the original. Ownership, access controls, extended attributes and times may change. There is no undo.
- Batch operations commit one file at a time. Cancelling stops future work. A crash, power loss or denied cleanup can leave an incomplete copy or temporary file. Never use in-place mode in a directory being modified by another program or an untrusted writer. A final identity check cannot eliminate every race with another writer.
- Keep originals until you verify saved media. The parser checks container structure, not every bit of the compressed stream. This is not secure deletion, redaction or a guarantee of anonymity.

## Resource limits

A scan accepts at most 10,000 files and 4 MiB of stored path bytes. It counts up to 50,000 visited entries and descends at most 32 levels. Too many accepted files or path bytes aborts the new selection. Hidden descendants and deeper folders are skipped. A large collection can be split by subfolder.

The app processes one file at a time with 64 KiB read and write buffers. Container filters cap segment or page counts where applicable. Metadata samples are at most 64 KiB per sampled block. The preview displays at most 48 rows and 240 characters per field. Compressed text is identified without inflating it. Preview limits do not limit the length of a targeted block removed from the file.

## Reporting

Use GitHub private vulnerability reporting if available. Reproduce with a synthetic sample. Never attach a personal original or real location data to an issue.

Office support is limited to ordinary unsigned packages. Reject ZIPs over 256 MiB, more than 4,096 entries, directories over 4 MiB, members over 128 MiB, more than 512 MiB total expanded data, and property XML over 1 MiB or 64 levels. The app never extracts archive paths. It checks common signature, macro and encryption markers. It does not scan for malware or remove personal information from document content.

Gzip, bzip2 and xz cleaning checks the stream header and copies the compressed bytes. It does not inflate the payload or split concatenated gzip members. Zstd cleaning drops skippable frames and copies compressed frames without decompressing them. TAR cleaning accepts POSIX ustar, rejects sparse layouts, and can leave file names in place. HTML, SVG and feed scanners remove a narrow set of tags, comments and editor attributes; scripts are copied until their end tag and are not executed. Email and mbox cleaning changes top-level headers only. Calendar and vCard cleaning removes `PRODID` and `X-*` properties. Debian control text removes maintainer fields and rejects OpenPGP armor. ZIP cleaning accepts archives from 22 bytes through 256 MiB, at most 4,096 entries, a central directory of at most 4 MiB, members of at most 128 MiB and 512 MiB of expanded data. It allows Stored and Deflate only, rejects encryption, symlinks, ZIP64, multi-volume archives and unsafe names, and rewrites timestamps rather than unpacking to disk. MP4 cleaning accepts files through 1 GiB and 100,000 boxes, turns `udta`, `meta` and XMP boxes into `free` without moving samples, and rejects HEIF and AVIF brands. ISO 9660 cleaning blanks identity fields in the first 32 volume descriptors and does not rewrite directory records; files may be up to 8 GiB. Legacy Office cleaning accepts compound files through 64 MiB, replaces summary streams with an empty property set of the same length, and does not rewrite the document stream. Checksum, patch, shell and plain-text files are capped at 32 MiB. Open Board files are capped at 8 MiB. Flatpak bundles and KeePass databases are detected and refused because their metadata is authenticated. These passes are not a malware scan, a signature check or a claim that visible content is anonymous.
