#!/usr/bin/env bun
// tests/run.ts: the one entry point of every check of Kawaro (S-170, ADR 0019).
//
//   bun tests/run.ts <target>[,<target>...] [--dry-run] [--keep-going]
//
//   fmt       cargo fmt --all -- --check
//   clippy    cargo clippy --workspace --all-targets -- -D warnings
//   test      cargo test --workspace --no-fail-fast
//   lint      scripts/design-lint.sh
//   site      the site build, its generator and privacy tests, the tokens file
//   release   tests/release/run_all.sh and tests/docs/test_launch_assets.sh
//   e2e       the daemon and CLI end to end, after a debug build
//   rig       the compositor rig: a release build, then layer, 1.5 and e2e
//   all       fmt clippy test lint site release e2e rig
//   changed   the tests of the crates that changed since main and of every
//             crate that depends on them
//   list      print the targets
//
// Every target writes tests/out/<time>/<target>.log and the run ends with a
// summary. The exit status is 1 when any target failed. One suite runs at a
// time on the machine: a pid lock refuses a second instance, every test
// harness is capped with RUST_TEST_THREADS (4 by default, override with
// KAWARO_SUITE_TEST_THREADS), and a load check refuses to start on a busy
// machine (S-173). Built-in Bun APIs
// only: there is no package.json. The command line names targets and nothing
// else: every command is written out in full where it starts, as an
// argument list, never through a shell. Nothing here compiles on the
// maintainer's workstation; there it runs on pc2 through
// `kb -- bun tests/run.ts <target>`. The tests of one crate go through
// cargo directly (`kb test -p <crate> <name>`).

import { mkdirSync, readFileSync } from "node:fs";
import { cpus } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
process.chdir(root);

type Process = ReturnType<typeof Bun.spawn>;
type Log = (text: string) => void;
type Target = { what: string; run: (log: Log) => Promise<number> };

// How every command starts: in the repository, without a terminal, with
// plain cargo output and without desktop notifications. The two report
// only scenarios of the end to end script count (S-171: S-152 and S-157
// merged).
const io = {
  cwd: root,
  stdin: "ignore",
  stdout: "pipe",
  stderr: "pipe",
  env: {
    ...process.env,
    CARGO_TERM_COLOR: "never",
    KAWARO_NO_NOTIFY: "1",
    KAWARO_E2E_STRICT: "1",
    // Every cargo test harness spawns threads per core; the cap keeps one
    // suite bounded on the second machine (S-173). Override with
    // KAWARO_SUITE_TEST_THREADS.
    RUST_TEST_THREADS: process.env.KAWARO_SUITE_TEST_THREADS ?? "4",
  },
} as const;
const decoder = new TextDecoder();

// ---------------------------------------------------------------- guards
// The suite melted the second machine on 2026-12-29: two instances ran at
// once and the load passed 250 until systemd killed the units (S-173).
// Two guards keep one bounded suite alone on the machine: the suite re runs
// itself under a kernel flock, so a second instance is refused and the lock
// survives exactly as long as its holder, and a load check refuses to start
// on an already busy machine. Bun refuses process.kill with signal 0 and
// the kb layers hide /proc pids, so a pid file check is impossible here and
// the kernel lock is the honest primitive.

const lockPath = join(root, "tests", "out", "suite.lock");

// Probe the lock, then run the same command under it. The probe turns a
// busy machine into a clear refusal; the small window between probe and
// run only makes a racing instance queue on the blocking lock, never run
// in parallel.
async function execUnderLock(): Promise<number> {
  mkdirSync(join(root, "tests", "out"), { recursive: true });
  const probe = Bun.spawn(["flock", "--nonblock", lockPath, "-c", "true"], {
    cwd: root,
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
  });
  if ((await probe.exited) !== 0) {
    console.error("tests/run.ts: another suite holds the lock; not stacking. Wait for it, stop it, or check kb status.");
    return 2;
  }
  const proc = Bun.spawn(
    ["flock", lockPath, process.execPath, join("tests", "run.ts"), ...process.argv.slice(2)],
    {
      cwd: root,
      stdin: "inherit",
      stdout: "inherit",
      stderr: "inherit",
      env: { ...process.env, KAWARO_SUITE_LOCKED: "1" },
    },
  );
  return await proc.exited;
}

// Refuse to start while the machine still runs hot from something else.
function guardLoad(): void {
  let one = 0;
  try {
    one = parseFloat(readFileSync("/proc/loadavg", "utf8").split(" ")[0]);
  } catch {
    return; // no /proc/loadavg: nothing to check
  }
  const limit = Math.max(4, cpus().length * 1.5);
  if (one > limit && !process.env.KAWARO_SUITE_ALLOW_OVERLOAD) {
    console.error(`tests/run.ts: the machine is busy (load ${one} over ${limit.toFixed(1)}); let it settle first, or set KAWARO_SUITE_ALLOW_OVERLOAD=1 to run anyway.`);
    process.exit(2);
  }
}

// Streams one started process to the terminal and to the log, and returns
// its exit status.
async function finish(proc: Process, log: Log): Promise<number> {
  const copy = async (stream: ReadableStream<Uint8Array>, to: (text: string) => void) => {
    for await (const chunk of stream) {
      const text = decoder.decode(chunk);
      to(text);
      log(text);
    }
  };
  await Promise.all([copy(proc.stdout, (t) => process.stdout.write(t)), copy(proc.stderr, (t) => process.stderr.write(t))]);
  return proc.exited;
}

// One target with several commands: the first failure ends it.
async function chain(log: Log, ...starts: (() => Promise<number>)[]): Promise<number> {
  for (const start of starts) {
    const code = await start();
    if (code !== 0) return code;
  }
  return 0;
}

// The output of the two commands whose result the runner reads.
async function text(proc: Process): Promise<string> {
  const [out] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
  await proc.exited;
  return out;
}

// The workspace packages that changed since main, plus every package that
// depends on one of them. A build wide file (Cargo.toml, Cargo.lock, the
// toolchain file, .cargo, vendor) selects every package.
async function changedPackages(): Promise<string[]> {
  const files = (await text(Bun.spawn(["git", "diff", "--name-only", "main...HEAD"], io))).split("\n").filter(Boolean);
  const buildWide = files.some((f) => /^(Cargo\.(toml|lock)|rust-toolchain|\.cargo\/|vendor\/)/.test(f));
  const touched = new Set(files.filter((f) => f.startsWith("crates/")).map((f) => f.split("/")[1]));
  if (!buildWide && touched.size === 0) return [];

  const meta = JSON.parse(await text(Bun.spawn(["cargo", "metadata", "--no-deps", "--format-version", "1"], io)));
  const member = meta.packages.map((p: { name: string; manifest_path: string }) => ({
    name: p.name,
    dir: p.manifest_path.replace(/\/Cargo\.toml$/, "").split("/").pop(),
  }));
  const namesOf = new Set(member.map((m) => m.name));
  const dependents = new Map<string, string[]>();
  for (const p of meta.packages) {
    for (const dep of p.dependencies) {
      const name = dep.package ?? dep.name;
      if (!namesOf.has(name)) continue;
      dependents.set(name, [...(dependents.get(name) ?? []), p.name]);
    }
  }
  const selected = new Set(buildWide ? namesOf : member.filter((m) => touched.has(m.dir)).map((m) => m.name));
  const queue = [...selected];
  while (queue.length > 0) {
    for (const dependent of dependents.get(queue.pop() ?? "") ?? []) {
      if (!selected.has(dependent)) {
        selected.add(dependent);
        queue.push(dependent);
      }
    }
  }
  return [...selected].sort();
}

// The six packages of the workspace, each with its own command.
function packageTest(name: string, log: Log): Promise<number> | null {
  switch (name) {
    case "kawaro-core":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-core", "--no-fail-fast"], io), log);
    case "kawaro-engines":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-engines", "--no-fail-fast"], io), log);
    case "kawaro-ui":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-ui", "--no-fail-fast"], io), log);
    case "kawaro-daemon":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-daemon", "--no-fail-fast"], io), log);
    case "kawaro-cli":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-cli", "--no-fail-fast"], io), log);
    case "kawaro-mcp":
      return finish(Bun.spawn(["cargo", "test", "-p", "kawaro-mcp", "--no-fail-fast"], io), log);
    default:
      return null;
  }
}

const targets: Record<string, Target> = {
  fmt: {
    what: "cargo fmt --all -- --check",
    run: (log) => finish(Bun.spawn(["cargo", "fmt", "--all", "--", "--check"], io), log),
  },
  clippy: {
    what: "cargo clippy --workspace --all-targets -- -D warnings",
    run: (log) => finish(Bun.spawn(["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], io), log),
  },
  test: {
    what: "cargo test --workspace --no-fail-fast",
    run: (log) => finish(Bun.spawn(["cargo", "test", "--workspace", "--no-fail-fast"], io), log),
  },
  lint: {
    what: "scripts/design-lint.sh",
    run: (log) => finish(Bun.spawn(["bash", "scripts/design-lint.sh"], io), log),
  },
  site: {
    what: "the site build and its tests",
    run: (log) =>
      chain(
        log,
        () => finish(Bun.spawn(["bash", "scripts/site/check-deploy.sh", "--build"], io), log),
        () => finish(Bun.spawn(["python3", "-I", "tests/site/test_s167_static.py"], io), log),
        () => finish(Bun.spawn(["python3", "-I", "tests/site/test_s167_privacy.py"], io), log),
        () => finish(Bun.spawn(["git", "diff", "--exit-code", "--", "site/tokens.css"], io), log),
      ),
  },
  release: {
    what: "the release script tests",
    run: (log) =>
      chain(
        log,
        () => finish(Bun.spawn(["bash", "tests/release/run_all.sh"], io), log),
        () => finish(Bun.spawn(["bash", "tests/docs/test_launch_assets.sh"], io), log),
      ),
  },
  e2e: {
    what: "the daemon and CLI end to end, after a debug build",
    run: (log) =>
      chain(
        log,
        () => finish(Bun.spawn(["cargo", "build", "--workspace"], io), log),
        () => finish(Bun.spawn(["dbus-run-session", "--", "xvfb-run", "-a", "tests/e2e/daemon-cli.sh", "target/debug"], io), log),
      ),
  },
  rig: {
    what: "the compositor rig: a release build, then layer, 1.5 and e2e",
    run: (log) =>
      chain(
        log,
        () => finish(Bun.spawn(["cargo", "build", "--release", "--workspace"], io), log),
        () => finish(Bun.spawn(["cargo", "build", "--release", "--manifest-path", "tests/drop/kwin-input/Cargo.toml"], io), log),
        () => finish(Bun.spawn(["bash", "tests/overlay/kwin.sh", "layer"], io), log),
        () => finish(Bun.spawn(["bash", "tests/overlay/kwin.sh", "1.5"], io), log),
        () => finish(Bun.spawn(["bash", "tests/e2e/run.sh", "target/release"], io), log),
      ),
  },
  changed: {
    what: "the tests of the crates that changed since main, and of their dependents",
    run: async (log) => {
      const packages = await changedPackages();
      if (packages.length === 0) {
        log("nothing changed in the crates since main\n");
        return 0;
      }
      log(`changed packages: ${packages.join(", ")}\n`);
      let code = 0;
      for (const name of packages) {
        const result = packageTest(name, log);
        if (result === null) {
          log(`unknown package ${name}, skipped\n`);
          continue;
        }
        code = Math.max(code, await result);
      }
      return code;
    },
  },
};

const all = ["fmt", "clippy", "test", "lint", "site", "release", "e2e", "rig"];

// The command line names targets and nothing else.
let dryRun = false;
let keepGoing = false;
const names: string[] = [];
for (const arg of process.argv.slice(2)) {
  if (arg === "--dry-run") dryRun = true;
  else if (arg === "--keep-going") keepGoing = true;
  else if (arg === "list") {
    for (const [name, target] of Object.entries(targets)) console.log(`${name.padEnd(8)} ${target.what}`);
    process.exit(0);
  } else names.push(...arg.split(",").filter(Boolean));
}
if (names.length === 0) {
  console.log("usage: bun tests/run.ts <target>[,<target>...] [--dry-run] [--keep-going]");
  console.log(`targets: ${[...Object.keys(targets), "all"].join(", ")}`);
  process.exit(2);
}
for (const name of names) {
  if (name !== "all" && !Object.hasOwn(targets, name)) {
    console.error("tests/run.ts: unknown target, the targets are: " + Object.keys(targets).join(", "));
    process.exit(2);
  }
}
if (!dryRun && !process.env.KAWARO_SUITE_LOCKED) {
  guardLoad();
  process.exit(await execUnderLock());
}

const stamp = new Date().toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15);
const outDir = join(root, "tests/out", stamp);
const results: { name: string; ok: boolean; seconds: number; note: string }[] = [];

for (const name of names.length === 1 && names[0] === "all" ? all : names) {
  const target = targets[name];
  if (dryRun) {
    console.log(`${name.padEnd(8)} ${target.what}`);
    continue;
  }
  mkdirSync(outDir, { recursive: true });
  const logPath = join(outDir, `${name}.log`);
  const file = Bun.file(logPath).writer();
  const log: Log = (text) => file.write(text);
  console.log(`== ${name}: ${target.what}`);
  const started = Date.now();
  const code = await target.run(log);
  await file.end();
  const seconds = Number(((Date.now() - started) / 1000).toFixed(0));
  const note = code === 0 ? "" : `exit ${code}, see ${logPath}`;
  results.push({ name, ok: code === 0, seconds, note });
  console.log(`== ${name}: ${code === 0 ? "ok" : "FAIL"}, ${seconds} s, log ${logPath}`);
  if (code !== 0 && !keepGoing) break;
}

console.log(`=== tests/run.ts summary (${outDir}) ===`);
for (const r of results) console.log(`${r.name.padEnd(8)} ${(r.ok ? "ok" : "FAIL").padEnd(5)} ${String(r.seconds).padStart(6)} s  ${r.note}`);
process.exit(results.some((r) => !r.ok) ? 1 : 0);
