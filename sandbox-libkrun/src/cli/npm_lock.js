const fs = require("fs");
const { join, relative } = require("path").posix;
// The folder of the worker, then pairs: a name from there, and its place here.
const [root, ...pairs] = process.argv.slice(1);
const LOCKS = ["package-lock.json", "npm-shrinkwrap.json"];
// The change has the whole file in memory.
const MOST = 16 << 20;

const inGuest = (folder, path) => {
  if (!path.startsWith("../")) return path;
  const name = join(relative(root, folder), path);
  for (let i = 0; i < pairs.length; i += 2) {
    if (name === pairs[i] || name.startsWith(pairs[i] + "/")) {
      return relative(folder, pairs[i + 1] + name.slice(pairs[i].length));
    }
  }
  return path;
};

const change = (folder, file) => {
  const { size, mode, uid, gid } = fs.statSync(file);
  if (size > MOST) return;
  const text = fs.readFileSync(file, "utf8");
  // npm reads past a byte order mark.
  const lock = JSON.parse(text.startsWith("\ufeff") ? text.slice(1) : text);
  const before = JSON.stringify(lock);
  const packages = Object.entries(lock.packages);
  for (const [, one] of packages) if (one.link === true) one.resolved = inGuest(folder, one.resolved);
  lock.packages = Object.fromEntries(packages.map(([name, one]) => [inGuest(folder, name), one]));
  // Two folders of the host with one place in the guest: npm tells what is wrong.
  if (Object.keys(lock.packages).length !== packages.length || JSON.stringify(lock) === before) return;
  const next = file + ".iii-new";
  try {
    // Of a guest that stopped before the rename. A link goes, not its target.
    fs.unlinkSync(next);
  } catch {
    // There is none.
  }
  const fd = fs.openSync(next, "wx", 0o600);
  try {
    fs.writeFileSync(fd, JSON.stringify(lock, null, 2) + "\n");
    fs.fchownSync(fd, uid, gid);
    fs.fchmodSync(fd, mode);
    fs.renameSync(next, file);
  } catch {
    fs.unlinkSync(next);
  }
};

// A link is no folder and no file here: only the copy of the worker is read and written.
const folders = fs.realpathSync(root) === root ? [root] : [];
for (const folder of folders) {
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    const path = join(folder, entry.name);
    if (entry.isDirectory() && entry.name !== "node_modules") folders.push(path);
    if (!entry.isFile() || !LOCKS.includes(entry.name)) continue;
    try {
      change(folder, path);
    } catch {
      // Not a lock that reads: it stays as it is.
    }
  }
}
