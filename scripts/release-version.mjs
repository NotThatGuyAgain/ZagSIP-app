import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

function versionParts(version) {
  if (typeof version !== "string" || !versionPattern.test(version)) {
    throw new Error(
      `Expected a numeric major.minor.patch version, got ${version}`,
    );
  }
  const parts = version.split(".").map(Number);
  if (!parts.every(Number.isSafeInteger)) {
    throw new Error("Version components must be safe integers");
  }
  return parts;
}

function jsonDocument(directory, filename) {
  const raw = fs.readFileSync(path.join(directory, filename), "utf8");
  return {
    filename,
    value: JSON.parse(raw),
    serialize(value) {
      const text = `${JSON.stringify(value, null, 2)}\n`;
      return raw.includes("\r\n") ? text.replaceAll("\n", "\r\n") : text;
    },
  };
}

function tomlDocument(directory, filename, lockfile) {
  const raw = fs.readFileSync(path.join(directory, filename), "utf8");
  const sections = raw.split(/(?=^\[)/m);
  const candidates = sections.flatMap((section, index) => {
    const matches = lockfile
      ? section.startsWith("[[package]]") &&
        /^name\s*=\s*"zagsip"\s*$/m.test(section)
      : section.startsWith("[package]");
    return matches ? [index] : [];
  });
  if (candidates.length !== 1) {
    throw new Error(`Expected one application package in ${filename}`);
  }
  const index = candidates[0];
  const pattern = /^(version\s*=\s*")([^"]+)("[^\r\n]*)/m;
  const match = sections[index].match(pattern);
  if (!match) throw new Error(`Missing application version in ${filename}`);
  return {
    filename,
    version: match[2],
    serialize(version) {
      const updated = [...sections];
      updated[index] = updated[index].replace(
        pattern,
        (_, prefix, previous, suffix) => `${prefix}${version}${suffix}`,
      );
      return updated.join("");
    },
  };
}

function documents(directory) {
  const pkg = jsonDocument(directory, "package.json");
  const lock = jsonDocument(directory, "package-lock.json");
  const cargo = tomlDocument(directory, "native/Cargo.toml", false);
  const cargoLock = tomlDocument(directory, "native/Cargo.lock", true);
  const version = pkg.value.version;
  versionParts(version);
  const versions = [
    lock.value.version,
    lock.value.packages?.[""]?.version,
    cargo.version,
    cargoLock.version,
  ];
  if (versions.some((other) => other !== version)) {
    throw new Error(
      "Versions in package.json, package-lock.json, native/Cargo.toml and native/Cargo.lock must agree",
    );
  }
  return { version, pkg, lock, cargo, cargoLock };
}

export function checkVersion(directory) {
  return documents(directory).version;
}

export function bumpVersion(directory, bump) {
  const index = ["major", "minor", "patch"].indexOf(bump);
  if (index === -1) throw new Error("Choose patch, minor or major");
  const { version, pkg, lock, cargo, cargoLock } = documents(directory);
  const parts = versionParts(version);
  parts[index] += 1;
  parts.fill(0, index + 1);
  const next = parts.join(".");
  versionParts(next);
  pkg.value.version = next;
  lock.value.version = next;
  lock.value.packages[""].version = next;
  const updates = [
    [pkg.filename, pkg.serialize(pkg.value)],
    [lock.filename, lock.serialize(lock.value)],
    [cargo.filename, cargo.serialize(next)],
    [cargoLock.filename, cargoLock.serialize(next)],
  ];
  for (const [filename, content] of updates) {
    fs.writeFileSync(path.join(directory, filename), content);
  }
  return next;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    if (process.argv.length !== 3) {
      throw new Error(
        "Usage: node scripts/release-version.mjs patch|minor|major|--check",
      );
    }
    const command = process.argv[2];
    const version =
      command === "--check"
        ? checkVersion(process.cwd())
        : bumpVersion(process.cwd(), command);
    console.log(
      `${command === "--check" ? "Verified" : "Prepared"} version ${version}`,
    );
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
