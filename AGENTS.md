# Working on plain-clean

- Keep this application Rust, Linux, Wayland, Flatpak and GPL-3.0-only. Use egui through eframe.
- **GitHub Actions is the only build and test runner for Rust and Flatpak.** Do not compile locally. Use the Linux checks workflow, examine the logs and fix failures. Local review may use static checks such as `python3 scripts/verify.py` and `desktop-file-validate data/*.desktop`.
- Keep exactly one finish argument, `--socket=wayland`. Never add filesystem, device, IPC, network, X11 or arbitrary D-Bus grants. Keep host selection in the XDG portal and reject nonlocal responses.
- Save copies by default. Require explicit confirmation before replacement. Never truncate an original. Fail safely if the portal denies the write.
- Schedule progress at most once a second while busy. Do I/O off the UI thread, use bounded memory, process one item at a time and stop polling when idle.
- Add a dependency only for a concrete benefit. Prefer maintained safe Rust. Update the lockfile, [package rationale](PLAN.md) and tests with each dependency change.
- Keep media formats isolated in `src/formats`. Use one parser for preview and cleaning. Validate sizes and structure. Document retained information. Test media preservation, malformed input, cancellation and idempotence.
- Use artificial fixtures and no user data in commits, screenshots, logs or CI artifacts.
- Keep [progress](PROGRESS.md) honest. Separate automated results from untested desktop behavior. Do not publish releases without authorization.
