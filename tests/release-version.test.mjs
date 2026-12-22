import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { bumpVersion, checkVersion } from "../scripts/release-version.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const files = [
  "package.json",
  "package-lock.json",
  "native/Cargo.toml",
  "native/Cargo.lock",
];

function fixture(t) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "zagsip-version-"));
  t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
  fs.mkdirSync(path.join(directory, "native"));
  for (const filename of files) {
    fs.copyFileSync(path.join(root, filename), path.join(directory, filename));
  }
  return directory;
}

function contents(directory) {
  return files.map((filename) =>
    fs.readFileSync(path.join(directory, filename), "utf8"),
  );
}

function replaceApplicationVersion(filename, raw, version) {
  if (filename.endsWith(".json")) {
    const value = JSON.parse(raw);
    value.version = version;
    if (filename === "package-lock.json") value.packages[""].version = version;
    const text = `${JSON.stringify(value, null, 2)}\n`;
    return raw.includes("\r\n") ? text.replaceAll("\n", "\r\n") : text;
  }
  return raw.replace(
    /(name = "zagsip"\r?\nversion = ")[^"]+(".*)/,
    (_, prefix, suffix) => `${prefix}${version}${suffix}`,
  );
}

for (const [bump, expected] of [
  ["patch", "2.3.5"],
  ["minor", "2.4.0"],
  ["major", "3.0.0"],
]) {
  test(`${bump} synchronizes all version files and preserves dependencies`, (t) => {
    const directory = fixture(t);
    for (const filename of files) {
      const file = path.join(directory, filename);
      fs.writeFileSync(
        file,
        replaceApplicationVersion(
          filename,
          fs.readFileSync(file, "utf8"),
          "2.3.4",
        ),
      );
    }
    const before = contents(directory);
    assert.equal(bumpVersion(directory, bump), expected);
    assert.equal(checkVersion(directory), expected);
    const after = contents(directory);
    for (let index = 0; index < files.length; index++) {
      assert.equal(
        replaceApplicationVersion(files[index], after[index], "2.3.4"),
        before[index],
      );
    }
  });
}

test("check is read-only", (t) => {
  const directory = fixture(t);
  const before = contents(directory);
  assert.equal(checkVersion(directory), JSON.parse(before[0]).version);
  assert.deepEqual(contents(directory), before);
});

for (const filename of files.slice(1)) {
  test(`a mismatch in ${filename} fails before writing any files`, (t) => {
    const directory = fixture(t);
    const file = path.join(directory, filename);
    fs.writeFileSync(
      file,
      replaceApplicationVersion(
        filename,
        fs.readFileSync(file, "utf8"),
        "99.0.0",
      ),
    );
    const before = contents(directory);
    assert.throws(() => bumpVersion(directory, "patch"), /must agree/);
    assert.deepEqual(contents(directory), before);
  });
}

test("the package-lock root entry must also match", (t) => {
  const directory = fixture(t);
  const file = path.join(directory, "package-lock.json");
  const lock = JSON.parse(fs.readFileSync(file, "utf8"));
  lock.packages[""].version = "99.0.0";
  fs.writeFileSync(file, JSON.stringify(lock, null, 2));
  const before = contents(directory);
  assert.throws(() => bumpVersion(directory, "patch"), /must agree/);
  assert.deepEqual(contents(directory), before);
});

test("unsupported bump requests fail without changing files", (t) => {
  const directory = fixture(t);
  const before = contents(directory);
  for (const bump of ["none", "prerelease", "0.2.0", "", undefined]) {
    assert.throws(
      () => bumpVersion(directory, bump),
      /Choose patch, minor or major/,
    );
  }
  assert.deepEqual(contents(directory), before);
});

test("invalid versions fail without changing files", (t) => {
  const directory = fixture(t);
  const file = path.join(directory, "package.json");
  for (const version of ["01.0.0", "0.2.0-beta.1", "9007199254740992.0.0"]) {
    const pkg = JSON.parse(fs.readFileSync(file, "utf8"));
    pkg.version = version;
    fs.writeFileSync(file, JSON.stringify(pkg, null, 2));
    const before = contents(directory);
    assert.throws(
      () => bumpVersion(directory, "patch"),
      /numeric|safe integers/,
    );
    assert.deepEqual(contents(directory), before);
  }
});

test("CLI checks and bumps the selected working directory", (t) => {
  const directory = fixture(t);
  const script = path.join(root, "scripts/release-version.mjs");
  const options = { cwd: directory, encoding: "utf8" };
  const current = checkVersion(directory);
  const check = spawnSync(process.execPath, [script, "--check"], options);
  assert.equal(check.status, 0, check.stderr);
  assert.match(check.stdout, /Verified version/);
  const bump = spawnSync(process.execPath, [script, "patch"], options);
  assert.equal(bump.status, 0, bump.stderr);
  assert.notEqual(checkVersion(directory), current);
  const before = contents(directory);
  const invalid = spawnSync(process.execPath, [script, "prerelease"], options);
  assert.equal(invalid.status, 1);
  assert.deepEqual(contents(directory), before);
});
