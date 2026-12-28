# Daemon and CLI end to end (S-171)

`daemon-cli.sh` drives the real `kawarod` and `kawaro` binaries as a black
box, over the real Unix socket, with the real image engine and the real
ffmpeg. It proves:

1. the daemon starts under a throwaway profile and answers `kawaro ping`
   (the milliseconds to the first ping are printed),
2. adversarial file names (`?`, `#`, a leading dash in the path, a leading
   space, an Arabic name, a 200 character name, a semicolon, `$HOME` in the
   name) convert beside their inputs with the inputs byte identical,
3. a pre-existing output is never overwritten: the result gets the ` (1)`
   collision suffix and the old file keeps its bytes,
4. a batch with one broken file reports per file outcomes through
   `kawaro jobs` and `kawaro results`,
5. `kawaro cancel` stops a long ffmpeg encode and no child process survives,
6. a second `kawarod` exits reporting that a service already runs and the
   first one keeps serving,
7. a 2 MiB request line without a newline does not take the daemon down
   (S-152),
8. a broken user action TOML does not hide a valid user action from
   `kawaro actions` (S-157).

Scenarios 7 and 8 only fail the script when `KAWARO_E2E_STRICT=1`, which
`tests/run.ts` sets.

## Running it by hand

```
cargo build --workspace
dbus-run-session -- xvfb-run -a tests/e2e/daemon-cli.sh target/debug
```

The one argument is the directory that holds `kawaro` and `kawarod`
(`target/release` also works). The `e2e` target of `tests/run.ts` runs the
same command on the second machine (`kb -- bun tests/run.ts e2e`).

## Isolation

The script never touches the live session or the real profile: HOME, config,
data, cache, state and the XDG runtime directory are temporary directories;
DISPLAY comes from `xvfb-run`, the session bus from `dbus-run-session`;
`tests/no_portal.sh` keeps the real portal off that bus and notifications
off; the update poll is off. On failure the sandbox is kept and its path is
printed; on success it is removed.
