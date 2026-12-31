# plain-clean contributor entry point

The project rules are in [AGENTS.md](AGENTS.md). Start with [PROGRESS.md](PROGRESS.md) and the latest [GitHub Actions checks](https://github.com/secure-code-jpg/Clean-meta-data-rust-minimal/actions/workflows/check.yml).

| Area | Entry point |
| --- | --- |
| Window and sidebar | [src/app.rs](src/app.rs) |
| Commands and worker | [src/commands.rs](src/commands.rs) |
| Portal requests | [src/portal.rs](src/portal.rs) |
| File selection and replacement | [src/files.rs](src/files.rs) |
| Container filters | [src/formats/mod.rs](src/formats/mod.rs) |
| Test fixtures and assertions | [tests/engine.rs](tests/engine.rs) |
| Packaging | [Flatpak manifest](io.github.secure_code_jpg.plain-clean.json) |
