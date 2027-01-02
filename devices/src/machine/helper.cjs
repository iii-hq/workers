// The helper on a machine that is reached over SSH. Node.js reads it from
// `ssh`'s input there, after a few constants: owner, mode and hubVersion.
//
// From T3 Code (https://github.com/pingdotgg/t3code): deviceToolMaintenance.raw.cjs
// and sshDevice.raw.cjs, without what starts its agent tools, and in a folder
// of its own. Used under this licence:
//
// MIT License
//
// Copyright (c) 2026 T3 Tools Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

const maintenanceFs = require("node:fs");
const maintenancePath = require("node:path");
const maintenanceAlive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code !== "ESRCH";
  }
};
async function withToolMaintenance(root, operation) {
  maintenanceFs.mkdirSync(root, { recursive: true });
  const lock = maintenancePath.join(root, ".maintenance-lock");
  const nonce = require("node:crypto").randomUUID();
  const ownerFile = process.pid + "." + nonce + ".json";
  const candidate = lock + "." + nonce;
  const holder = { pid: process.pid };
  const deadline = Date.now() + 30000;
  const removeEmptyLock = () => {
    try {
      maintenanceFs.rmdirSync(lock);
    } catch (error) {
      if (!["ENOENT", "ENOTEMPTY", "EEXIST", "EPERM"].includes(error.code)) throw error;
    }
  };
  maintenanceFs.mkdirSync(candidate);
  try {
    maintenanceFs.writeFileSync(maintenancePath.join(candidate, ownerFile), JSON.stringify(holder));
    while (true) {
      try {
        // Publish a populated directory atomically; rename cannot replace another populated lock.
        maintenanceFs.renameSync(candidate, lock);
        break;
      } catch (error) {
        if (!["EEXIST", "ENOTEMPTY", "EPERM", "EACCES"].includes(error.code)) throw error;
        let files = [];
        try {
          files = maintenanceFs.readdirSync(lock);
        } catch (error) {
          if (error.code !== "ENOENT") throw error;
        }
        if (files.length === 1) {
          const previousFile = maintenancePath.join(lock, files[0]);
          let previous;
          try {
            previous = JSON.parse(maintenanceFs.readFileSync(previousFile, "utf8"));
          } catch {}
          if (
            Number.isSafeInteger(previous?.pid) &&
            previous.pid > 0 &&
            !maintenanceAlive(previous.pid)
          ) {
            // The unique filename belongs only to that owner. Never unlink a replacement owner's file.
            try {
              maintenanceFs.unlinkSync(previousFile);
            } catch (error) {
              if (error.code !== "ENOENT") throw error;
            }
          }
        }
        // A concurrent acquirer publishes its owner file with the directory, so this cannot remove it.
        removeEmptyLock();
        if (Date.now() >= deadline)
          throw Error(
            "Device tool maintenance is locked. Retry when the other operation finishes.",
            { cause: error },
          );
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
    }
    try {
      return operation();
    } finally {
      maintenanceFs.unlinkSync(maintenancePath.join(lock, ownerFile));
      removeEmptyLock();
    }
  } finally {
    maintenanceFs.rmSync(candidate, { recursive: true, force: true });
  }
}
function pruneTools(root, specs, flat) {
  return withToolMaintenance(root, () => {
    // Keep installs used by any running helper, including older versions.
    const scan = require("node:child_process").spawnSync("ps", ["-ax", "-o", "command="], {
      encoding: "utf8",
      timeout: 10000,
    });
    if (scan.status !== 0 || !scan.stdout) return;
    for (const [name, required] of specs) {
      const parent = flat ? root : maintenancePath.join(root, name);
      let names;
      try {
        names = maintenanceFs.readdirSync(parent);
      } catch {
        continue;
      }
      const completed = [];
      for (const item of names) {
        const version = flat
          ? item.startsWith(name + "@")
            ? item.slice(name.length + 1)
            : ""
          : item;
        if (!/^[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?$/.test(version)) continue;
        const directory = maintenancePath.join(parent, item);
        try {
          if (!maintenanceFs.lstatSync(directory).isDirectory()) continue;
          if (
            maintenanceFs
              .readFileSync(maintenancePath.join(directory, ".install-complete"), "utf8")
              .trim() !== version
          )
            continue;
          completed.push({
            version,
            directory,
            modified: maintenanceFs.statSync(maintenancePath.join(directory, ".install-complete"))
              .mtimeMs,
          });
        } catch {}
      }
      // Never prune until the required install has completed. Retain the last other successful install.
      if (!completed.some((value) => value.version === required)) continue;
      const previous = completed
        .filter((value) => value.version !== required)
        .sort(
          (a, b) =>
            b.modified - a.modified || b.version.localeCompare(a.version, "en", { numeric: true }),
        )[0]?.version;
      for (const { version, directory } of completed) {
        if (
          version === required ||
          version === previous ||
          scan.stdout.includes(directory + maintenancePath.sep)
        )
          continue;
        maintenanceFs.rmSync(directory, { recursive: true, force: true });
      }
    }
  });
}
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const net = require("node:net");
const { spawn, spawnSync } = require("node:child_process");
const root = path.join(os.homedir(), ".iii", "devices");
const state = path.join(root, "hosts", owner);
const run = (command, args, options = {}) =>
  spawnSync(command, args, { encoding: "utf8", timeout: 30000, ...options });
const read = (file) => {
  try {
    return JSON.parse(fs.readFileSync(file, "utf8"));
  } catch {
    return null;
  }
};
const write = (file, value) => {
  const tmp = file + "." + process.pid;
  fs.writeFileSync(tmp, JSON.stringify(value), { mode: 0o600 });
  fs.renameSync(tmp, file);
};
const toolVersions = (name, requiredVersion, entry, record) => {
  const directory = path.join(root, "tools");
  const prefix = name + "@";
  let names = [];
  try {
    names = fs.readdirSync(directory);
  } catch (error) {
    if (error.code !== "ENOENT") return null;
  }
  let unreadable = false;
  const installedVersions = names
    .filter((name) => name.startsWith(prefix))
    .map((name) => name.slice(prefix.length))
    .filter((version) => {
      if (!/^[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?$/.test(version)) return false;
      const dir = path.join(directory, prefix + version);
      try {
        return (
          fs.readFileSync(path.join(dir, ".install-complete"), "utf8").trim() === version &&
          fs.existsSync(path.join(dir, "node_modules", name, entry))
        );
      } catch (error) {
        if (error.code !== "ENOENT") unreadable = true;
        return false;
      }
    })
    .sort();
  if (unreadable) return null;
  let runningVersion = null;
  if (record?.entryPath && record?.pid) {
    const command = run("ps", ["-p", String(record.pid), "-o", "command="]).stdout || "";
    runningVersion =
      installedVersions.find((version) => {
        const install = path.join(directory, prefix + version);
        return (
          record.entryPath === path.join(install, "node_modules", name, entry) &&
          command.includes(install + path.sep)
        );
      }) ?? null;
  }
  return { requiredVersion, installedVersions, runningVersion };
};
const versions = () => {
  const result = {
    hub: toolVersions(
      "expo-device-hub",
      hubVersion,
      "dist/server/cli.mjs",
      read(path.join(state, "hub.json")),
    ),
  };
  return result.hub ? result : undefined;
};
const running = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
};
// Callers delete or replace the hub's record next, so a hub still running after stop could never be found again.
// One that ignores or outlasts SIGTERM is killed; one that outlasts SIGKILL fails the stop and keeps its record.
const stopHub = async (hub) => {
  if (!hub || hub.owner !== owner) return;
  const command = run("ps", ["-p", String(hub.pid), "-o", "command="]).stdout || "";
  if (!command.includes(hub.entryPath) || !command.includes(String(hub.port))) return;
  for (const signal of ["SIGTERM", "SIGKILL"]) {
    try {
      process.kill(hub.pid, signal);
    } catch {}
    const deadline = Date.now() + 2000;
    while (running(hub.pid) && Date.now() < deadline) await sleep(50);
    if (!running(hub.pid)) return;
  }
  throw Error("Device hub " + hub.pid + " is still running after SIGKILL.");
};
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const healthy = async (port, route) => {
  try {
    return (await fetch("http://127.0.0.1:" + port + route, { signal: AbortSignal.timeout(2000) }))
      .ok;
  } catch {
    return false;
  }
};
const port = () =>
  new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const value = server.address().port;
      server.close(() => resolve(value));
    });
  });
async function acquireLock(lock, complete = () => false) {
  const deadline = Date.now() + 600000;
  const token = process.pid + ":" + require("node:crypto").randomUUID();
  const owner = () => {
    try {
      return fs.readlinkSync(lock);
    } catch (error) {
      if (error.code === "ENOENT") return null;
      throw error;
    }
  };
  while (true) {
    try {
      // Publishing the PID and token is atomic; suspension cannot leave an incomplete owner.
      fs.symlinkSync(token, lock);
      return () => {
        if (owner() === token) fs.unlinkSync(lock);
      };
    } catch (error) {
      if (error.code !== "EEXIST") throw error;
      if (complete()) return null;
      const previous = owner();
      if (previous === null) continue;
      const pid = Number(previous.split(":")[0]);
      if (!Number.isSafeInteger(pid) || pid <= 0)
        throw Error("Invalid device lock at " + lock, { cause: error });
      try {
        process.kill(pid, 0);
      } catch (error) {
        if (error.code === "ESRCH" && owner() === previous) {
          try {
            fs.unlinkSync(lock);
          } catch (error) {
            if (error.code !== "ENOENT") throw error;
          }
          continue;
        }
      }
      if (Date.now() > deadline)
        throw Error(
          "Device operation is locked at " +
            lock +
            ". Check the other installer before removing the lock.",
          { cause: error },
        );
      await sleep(500);
    }
  }
}
async function install(name, version, entry) {
  const dir = path.join(root, "tools", name + "@" + version);
  const file = path.join(dir, "node_modules", name, entry);
  const complete = () =>
    fs.existsSync(file) &&
    fs.existsSync(path.join(dir, ".install-complete")) &&
    fs.readFileSync(path.join(dir, ".install-complete"), "utf8").trim() === version;
  if (complete()) return file;
  fs.mkdirSync(path.dirname(dir), { recursive: true });
  const lock = dir + ".lock";
  const release = await acquireLock(lock, complete);
  if (!release) return file;
  let staging;
  try {
    if (complete()) return file;
    staging = fs.mkdtempSync(path.join(path.dirname(dir), ".install-"));
    const result = run(
      "npm",
      ["install", "--prefix", staging, "--no-fund", "--no-audit", name + "@" + version],
      { timeout: 600000, maxBuffer: 8 * 1024 * 1024 },
    );
    if (result.status !== 0)
      throw Error(
        "Installing " + name + ": " + (result.error?.message || result.stderr?.slice(-2000)),
      );
    if (!fs.existsSync(path.join(staging, "node_modules", name, entry)))
      throw Error("Missing installed entry for " + name);
    fs.writeFileSync(path.join(staging, ".install-complete"), version);
    fs.rmSync(dir, { recursive: true, force: true });
    fs.renameSync(staging, dir);
    return file;
  } finally {
    if (staging) fs.rmSync(staging, { recursive: true, force: true });
    release();
  }
}
(async () => {
  const ios = process.platform === "darwin" && run("xcrun", ["simctl", "help"]).status === 0;
  // The SSH shell setup chose ANDROID_HOME, so later commands use the SDK accepted here.
  const sdk = process.env.ANDROID_HOME;
  const executable = (relative) => {
    try {
      const file = path.join(sdk, relative);
      fs.accessSync(file, fs.constants.X_OK);
      return fs.statSync(file).isFile();
    } catch {
      return false;
    }
  };
  const androidReason = !sdk
    ? "Android SDK was not found. Install it with Android Studio or set ANDROID_HOME on the SSH host."
    : !executable("platform-tools/adb")
      ? "Android SDK Platform-Tools are missing from " +
        sdk +
        ". Install them in Android Studio SDK Manager."
      : !executable("emulator/emulator")
        ? "Android Emulator is missing from " + sdk + ". Install it in Android Studio SDK Manager."
        : !executable("cmdline-tools/latest/bin/avdmanager")
          ? "Android SDK Command-line Tools (latest) are missing from " +
            sdk +
            ". Install them in Android Studio SDK Manager."
          : run(path.join(sdk, "platform-tools", "adb"), ["version"]).status !== 0
            ? "adb in " + sdk + " failed to run. Reinstall Android SDK Platform-Tools."
            : null;
  const android = androidReason === null;
  const platforms = [
    {
      platform: "ios",
      available: ios,
      ...(!ios ? { reason: "iOS needs macOS with Xcode and working xcrun simctl." } : {}),
    },
    { platform: "android", available: android, ...(!android ? { reason: androidReason } : {}) },
  ];
  if (mode === "probe") {
    const [nodeMajor, nodeMinor] = process.versions.node.split(".").map(Number);
    if (nodeMajor < 22 || (nodeMajor === 22 && nodeMinor < 12))
      throw Error("Node 22.12 or newer is required on the device host.");
    if (run("npm", ["--version"]).status !== 0)
      throw Error("npm is missing from the non-interactive SSH PATH.");
    console.log(JSON.stringify({ nodePath: process.execPath, platforms, tools: versions() }));
    return;
  }
  fs.mkdirSync(state, { recursive: true, mode: 0o700 });
  // Serialize starts and stops for this environment/host owner.
  const hostLock = path.join(state, "runtime.lock");
  const releaseHost = await acquireLock(hostLock);
  try {
    const hubFile = path.join(state, "hub.json");
    if (mode === "stop") {
      const hub = read(hubFile);
      if (hub && hub.owner === owner) {
        await stopHub(hub);
        fs.rmSync(hubFile, { force: true });
      }
      return;
    }
    if (!ios && !android) throw Error(platforms.map((p) => p.reason).join(" "));
    fs.mkdirSync(state, { recursive: true, mode: 0o700 });
    const hubEntry = await install("expo-device-hub", hubVersion, "dist/server/cli.mjs");
    // Only a Mac can list Apple simulators. Recording the filter replaces hubs started without it.
    const hubPlatform = process.platform === "darwin" ? undefined : "android";
    const cameraArgs = android
      ? ["front", "back"].flatMap((facing) => {
          const emulator = process.env.ANDROID_HOME
            ? path.join(process.env.ANDROID_HOME, "emulator", "emulator")
            : "emulator";
          const help = run(emulator, ["-help-camera-" + facing], { timeout: 5000 });
          const text = (help.stdout || "") + "\n" + (help.stderr || "");
          // The hub's imagefile camera mode is not supported by every installed SDK emulator.
          return help.status === 0 && /\bemulated\b/.test(text) && !/\bimagefile\b/.test(text)
            ? ["-camera-" + facing, "emulated"]
            : [];
        })
      : [];
    const emulatorExtraArgs = [
      // Headless -gpu auto selects software rendering even on GPU-equipped Macs.
      android && process.platform === "darwin" ? "-gpu host" : "",
      ...cameraArgs,
      process.env.EXPO_DEVICE_HUB_EMULATOR_EXTRA_ARGS,
    ]
      .filter(Boolean)
      .join(" ");
    let hub = read(hubFile);
    // A hub recorded without a token predates --require-token and is replaced.
    if (
      !hub ||
      hub.owner !== owner ||
      !hub.token ||
      hub.entryPath !== hubEntry ||
      hub.platform !== hubPlatform ||
      hub.emulatorExtraArgs !== emulatorExtraArgs ||
      !(await healthy(hub.port, "/readyz"))
    ) {
      await stopHub(hub);
      for (let attempt = 0; attempt < 5; attempt++) {
        const hubPort = await port();
        // The hub prints the session token it generates, so its log is private and read from here on.
        // It also records the token in its state folder, kept in this host's private folder.
        const logFile = path.join(state, "hub.log");
        const log = fs.openSync(logFile, "a", 0o600);
        fs.fchmodSync(log, 0o600);
        const logStart = fs.fstatSync(log).size;
        // logStart is a byte offset, so cut the log before decoding any multibyte text in it.
        const announcedToken = () =>
          /\btoken=([\w.~-]+)/.exec(
            fs.readFileSync(logFile).subarray(logStart).toString("utf8"),
          )?.[1];
        const child = spawn(
          process.execPath,
          [
            hubEntry,
            "--port",
            String(hubPort),
            "--host",
            "127.0.0.1",
            "--require-token",
            "--hide-sidebar",
            "--hide-boot-device",
            ...(hubPlatform ? ["--platform", hubPlatform] : []),
          ],
          {
            cwd: state,
            detached: true,
            stdio: ["ignore", log, log],
            env: {
              ...process.env,
              EXPO_DEVICE_HUB_STATE_DIR: state,
              EXPO_DEVICE_HUB_EMULATOR_EXTRA_ARGS: emulatorExtraArgs,
              FORCE_COLOR: "0",
              NO_COLOR: "1",
            },
          },
        );
        try {
          await new Promise((resolve, reject) => {
            child.once("spawn", resolve);
            child.once("error", reject);
          });
        } finally {
          fs.closeSync(log);
        }
        child.unref();
        hub = {
          owner,
          pid: child.pid,
          port: hubPort,
          entryPath: hubEntry,
          platform: hubPlatform,
          emulatorExtraArgs,
        };
        write(hubFile, hub);
        const deadline = Date.now() + 30000;
        let listening = false;
        while (child.exitCode === null && child.signalCode === null) {
          if ((await healthy(hub.port, "/readyz")) && (hub.token = announcedToken())) {
            write(hubFile, hub);
            listening = true;
            break;
          }
          if (Date.now() > deadline) {
            await stopHub(hub);
            throw Error("Device hub did not become ready. See " + path.join(state, "hub.log"));
          }
          await sleep(200);
        }
        if (listening) break;
        // Port reservation and binding happen in different processes. Retry an early exit with a fresh port.
        fs.rmSync(hubFile, { force: true });
        if (attempt === 4)
          throw Error(
            "Device hub exited before becoming ready. See " + path.join(state, "hub.log"),
          );
      }
    }
    await pruneTools(path.join(root, "tools"), [["expo-device-hub", hubVersion]], true).catch(() => {});
    console.log(
      JSON.stringify({
        nodePath: process.execPath,
        platforms,
        tools: versions(),
        hubPort: hub.port,
        hubToken: hub.token,
      }),
    );
  } finally {
    releaseHost();
  }
})().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
