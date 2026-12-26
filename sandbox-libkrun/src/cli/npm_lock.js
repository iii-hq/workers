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

const remove = (file) => {
  try {
    // A link goes, not its target.
    fs.unlinkSync(file);
  } catch {
    // There is none.
  }
};

// Changes a lock, or tells why it stays as it is. null: npm finds each folder.
const change = (folder, file, tries = 10) => {
  const old = fs.lstatSync(file);
  const { size, mode, uid, gid } = old;
  if (!old.isFile()) return null;
  if (size > MOST) return "it is over 16 MiB";
  let text = fs.readFileSync(file, "utf8");
  try {
    // npm reads past a byte order mark.
    const lock = JSON.parse(text.startsWith("\ufeff") ? text.slice(1) : text);
    const before = JSON.stringify(lock);
    const packages = Object.entries(lock.packages);
    for (const [, one] of packages) if (one.link === true) one.resolved = inGuest(folder, one.resolved);
    lock.packages = Object.fromEntries(packages.map(([name, one]) => [inGuest(folder, name), one]));
    if (Object.keys(lock.packages).length !== packages.length) return "two of its folders have one place here";
    if (JSON.stringify(lock) === before) return null;
    text = JSON.stringify(lock, null, 2) + "\n";
  } catch {
    return "it does not read as a lock of npm";
  }
  const next = file + ".iii-new";
  // Of a guest that stopped before the rename.
  remove(next);
  try {
    const fd = fs.openSync(next, "wx", 0o600);
    try {
      fs.writeFileSync(fd, text);
      fs.fchownSync(fd, uid, gid);
      fs.fchmodSync(fd, mode);
    } finally {
      fs.closeSync(fd);
    }
    // The source sync can put an edit of the host here. That text stays, and changes too.
    const now = fs.lstatSync(file);
    if (now.ino === old.ino && now.ctimeMs === old.ctimeMs) {
      fs.renameSync(next, file);
      return null;
    }
  } catch (error) {
    remove(next);
    return `it cannot be written (${error.code})`;
  }
  remove(next);
  return tries > 1 ? change(folder, file, tries - 1) : "it changes again and again";
};

// Whether a lock has a path of the host. In parts, for a large one.
const hasHostPath = (folder, file) => {
  const words = [];
  for (let i = 0; i < pairs.length; i += 2) {
    const name = JSON.stringify(join(relative(folder, root), pairs[i])).slice(0, -1);
    words.push(Buffer.from(name + "/"), Buffer.from(name + '"'));
  }
  const longest = Math.max(...words.map((word) => word.length));
  const part = Buffer.alloc(1 << 20);
  const fd = fs.openSync(file, "r");
  try {
    let kept = 0;
    for (;;) {
      const read = fs.readSync(fd, part, kept, part.length - kept, null);
      if (read === 0) return false;
      const text = part.subarray(0, kept + read);
      if (words.some((word) => text.includes(word))) return true;
      // A path can start in this part and end in the next one.
      kept = Math.min(longest, text.length);
      text.copy(part, 0, text.length - kept);
    }
  } finally {
    fs.closeSync(fd);
  }
};

const entriesOf = (folder) => {
  try {
    return fs.readdirSync(folder, { withFileTypes: true });
  } catch {
    // It does not open, or it is gone: the other folders still count.
    return [];
  }
};

// A link is no folder and no file here: only the copy of the worker is read and written.
const folders = fs.realpathSync(root) === root ? [root] : [];
for (const folder of folders) {
  for (const entry of entriesOf(folder)) {
    const path = join(folder, entry.name);
    if (entry.isDirectory() && entry.name !== "node_modules") folders.push(path);
    if (!entry.isFile() || !LOCKS.includes(entry.name)) continue;
    try {
      const why = change(folder, path);
      // The same line as in npm_lock.rs.
      if (why !== null && hasHostPath(folder, path)) {
        console.log(
          `iii: ${relative(root, path)} is not changed for this guest: ${why}. It names a mounted folder ` +
            "by its path on the host, so npm can stop with EUSAGE or EMISSINGTARGET.",
        );
      }
    } catch {
      // It cannot be read, or it is gone: npm tells why.
    }
  }
}
