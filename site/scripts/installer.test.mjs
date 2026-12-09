import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

const installer = readFileSync(new URL("../dist/install.sh", import.meta.url), "utf8");
const release = JSON.parse(readFileSync(new URL("../release.json", import.meta.url)));

function fixture(t, os, arch) {
  const root = mkdtempSync(join(tmpdir(), "tell-tail install-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const mocks = join(root, "commands");
  mkdirSync(mocks);
  const shim = (name, body) => writeFileSync(join(mocks, name), "#!/bin/sh\n" + body, { mode: 0o755 });
  shim("uname", 'case "$1" in -s) echo "$TEST_OS";; -m) echo "$TEST_ARCH";; esac');
  shim("sysctl", 'echo "$TEST_TRANSLATED"');
  shim("sw_vers", 'echo "$TEST_MACOS"');
  shim("curl", `set -eu
while [ "$1" != --output ]; do shift; done
case "$3" in
  "${release.repositoryUrl}/releases/download/${release.releaseRef}/"*) cp "$FIXTURES/\${3##*/}" "$2";;
  *) exit 22;;
esac`);
  const env = { HOME: root, PATH: mocks + ":/usr/bin:/bin",
    FIXTURES: root, TEST_OS: os, TEST_ARCH: arch, TEST_TRANSLATED: "0", TEST_MACOS: "14.0" };
  const script = join(root, "install.sh");
  writeFileSync(script, installer);
  const source = (shell, code) => spawnSync(shell, ["-c", code], {
    env: { ...env, INSTALLER: script }, encoding: "utf8",
  });
  return { root, env, source, destination: join(root, ".local/bin/tell-tail"),
    run: (input = installer) => spawnSync("bash", [], { input, env, encoding: "utf8" }) };
}

function makeArchive(root, target) {
  const name = `tell-tail-${release.version}-${target}`;
  const archive = name + ".tar.gz";
  mkdirSync(join(root, name));
  writeFileSync(join(root, name, "tell-tail"), target);
  execFileSync("tar", ["-czf", archive, name + "/tell-tail"], { cwd: root });
  const sha = createHash("sha256").update(readFileSync(join(root, archive))).digest("hex");
  writeFileSync(join(root, "SHA256SUMS"), sha + "  " + archive + "\n");
  return archive;
}

for (const [os, arch, target, translated] of [
  ["Darwin", "arm64", "aarch64-apple-darwin", "0"],
  ["Darwin", "x86_64", "aarch64-apple-darwin", "1"],
  ["Linux", "aarch64", "aarch64-unknown-linux-musl", "0"],
  ["Linux", "x86_64", "x86_64-unknown-linux-musl", "0"],
]) {
  test(`piped installer selects the published archive for ${os} ${arch}`, t => {
    const { root, env, destination, run } = fixture(t, os, arch);
    env.TEST_TRANSLATED = translated;
    makeArchive(root, target);
    const result = run();
    assert.equal(result.status, 0, result.stderr);
    assert.ok(result.stdout.includes("From your project directory, run: ~/.local/bin/tell-tail ."));
    assert.equal(readFileSync(destination, "utf8"), target);
    assert.equal(existsSync(join(root, ".bash_profile")), false);
    assert.deepEqual(readdirSync(join(root, ".local/bin")), ["tell-tail"]);
  });
}

test("a failed upgrade preserves the installed binary and cleans up staging", t => {
  const { root, destination, run } = fixture(t, "Linux", "x86_64");
  const archive = makeArchive(root, "x86_64-unknown-linux-musl");
  assert.equal(run().status, 0);
  writeFileSync(join(root, archive), "corrupt archive");
  const result = run();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /SHA-256 mismatch/);
  assert.equal(readFileSync(destination, "utf8"), "x86_64-unknown-linux-musl");
  assert.deepEqual(readdirSync(join(root, ".local/bin")), ["tell-tail"]);
});

test("Intel Macs, older macOS and unsupported Linux CPUs stop before downloading", t => {
  for (const [os, arch, macOS, message] of [
    ["Darwin", "x86_64", "14.0", /Apple Silicon/],
    ["Darwin", "arm64", "13.6", /macOS 14/],
    ["Linux", "i686", "", /Unsupported Linux architecture/],
  ]) {
    const { root, env, run } = fixture(t, os, arch);
    env.TEST_MACOS = macOS;
    const result = run();
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, message);
    assert.equal(existsSync(join(root, ".local")), false);
  }
});

for (const [shell, startup] of [["bash", ".bash_profile"], ["zsh", ".zshrc"]]) {
  const missing = spawnSync(shell, ["-c", "true"]).error?.code === "ENOENT";
  test(`sourced installer activates ${shell} immediately and on the next Mac login`, { skip: missing }, t => {
    const { root, destination, source } = fixture(t, "Darwin", "arm64");
    makeArchive(root, "aarch64-apple-darwin");
    const profile = join(root, startup);
    writeFileSync(profile, "# keep this line");
    const result = source(shell, `
      set -- original
      before=$-
      source /dev/stdin <<<"$(cat "$INSTALLER")" || exit 10
      [ "$1" = original ] && [ "$before" = "$-" ] || exit 11
      [ "$(command -v tell-tail)" = "$HOME/.local/bin/tell-tail" ] || { echo "$PATH" >&2; exit 12; }
      first=$PATH
      source /dev/stdin <<<"$(cat "$INSTALLER")" || exit 13
      [ "$PATH" = "$first" ] || exit 14
      ! command -v install_tell_tail && ! command -v fail
    `);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    const saved = readFileSync(profile, "utf8");
    assert.ok(saved.startsWith("# keep this line\n"));
    assert.equal(saved.split("# Tell-Tail").length, 2);
    const next = source(shell, 'source "$HOME/' + startup + '"; command -v tell-tail');
    assert.equal(next.stdout.trim(), destination);
    assert.equal(source(shell, 'source "$INSTALLER"').status, 0);
    assert.equal(readFileSync(profile, "utf8"), saved);
  });

  test(`failed ${shell} install preserves PATH, startup files and the caller`, { skip: missing }, t => {
    const { root, source } = fixture(t, "Darwin", "arm64");
    const archive = makeArchive(root, "aarch64-apple-darwin");
    writeFileSync(join(root, archive), "bad checksum");
    const result = source(shell, `
      before=$PATH
      source "$INSTALLER" && exit 10
      [ "$PATH" = "$before" ] && echo alive
    `);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /alive/);
    assert.match(result.stderr, /SHA-256 mismatch/);
    assert.equal(existsSync(join(root, startup)), false);
  });
}

test("Bash respects existing login files and never follows a profile symlink", t => {
  const { root, destination, source } = fixture(t, "Darwin", "arm64");
  makeArchive(root, "aarch64-apple-darwin");
  writeFileSync(join(root, ".profile"), "# existing\n");
  symlinkSync(".profile", join(root, ".bash_login"));
  const result = source("bash", 'source "$INSTALLER"; command -v tell-tail');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim().split("\n").at(-1), destination);
  assert.equal(existsSync(join(root, ".bash_profile")), false);
  assert.equal(readFileSync(join(root, ".profile"), "utf8"), "# existing\n");
  assert.match(result.stderr, /unchanged/);
});

test("Linux sourcing uses the current shell without changing profiles", t => {
  const { root, destination, source } = fixture(t, "Linux", "x86_64");
  makeArchive(root, "x86_64-unknown-linux-musl");
  writeFileSync(join(root, "commands/tell-tail"), "#!/bin/sh\nexit 1", { mode: 0o755 });
  const result = source("bash", 'tell-tail || :; source "$INSTALLER"; command -v tell-tail');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim().split("\n").at(-1), destination);
  assert.equal(existsSync(join(root, ".bash_profile")), false);
});

test("Mac installation leaves a working PATH and profile alone", t => {
  const { root, env, source } = fixture(t, "Darwin", "arm64");
  makeArchive(root, "aarch64-apple-darwin");
  env.PATH += ":" + join(root, ".local/bin");
  const result = source("bash", `
    before=$PATH
    source "$INSTALLER" && [ "$before" = "$PATH" ] &&
      [ "$(command -v tell-tail)" = "$HOME/.local/bin/tell-tail" ]
  `);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(existsSync(join(root, ".bash_profile")), false);
});
